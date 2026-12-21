//! One pending capture, installed only on the authorized test host's device.
//! The pinned driver keeps the forwarding address valid for late Present calls.
use super::{native, window_thread};
use std::{
    mem::transmute,
    ptr,
    sync::{
        atomic::{AtomicUsize, Ordering::*},
        mpsc, Mutex,
    },
    time::Duration,
};
use windows_sys::Win32::System::Memory::{VirtualProtect, PAGE_READWRITE};

type Frame = (u32, u32, Vec<u8>);
type Present = unsafe extern "system" fn(usize, usize, usize, usize, usize) -> i32;
const MAX_SLOTS: usize = 4;

struct HookEntry {
    slot: AtomicUsize,
    original: AtomicUsize,
}

impl HookEntry {
    const fn empty() -> Self {
        Self {
            slot: AtomicUsize::new(0),
            original: AtomicUsize::new(0),
        }
    }
}

static HOOKS: [HookEntry; MAX_SLOTS] = [
    HookEntry::empty(),
    HookEntry::empty(),
    HookEntry::empty(),
    HookEntry::empty(),
];
static DEVICE: AtomicUsize = AtomicUsize::new(0);
static TARGET_WINDOW: AtomicUsize = AtomicUsize::new(0);
static PENDING: Mutex<Option<mpsc::SyncSender<Result<Frame, String>>>> = Mutex::new(None);
static SERIAL: Mutex<()> = Mutex::new(());

fn find_original(dev: usize) -> usize {
    let at = unsafe { (*(dev as *const *const usize)).add(17) as usize };
    for entry in &HOOKS {
        if entry.slot.load(Acquire) == at {
            return entry.original.load(Acquire);
        }
    }
    for entry in &HOOKS {
        let orig = entry.original.load(Acquire);
        if orig != 0 {
            return orig;
        }
    }
    0
}

fn matches_target_window(window: usize, main_hwnd: usize) -> bool {
    window == 0 || (main_hwnd != 0 && window == main_hwnd)
}

unsafe fn method(obj: usize, index: usize) -> usize {
    *(*(obj as *const *const usize)).add(index)
}

struct Surface(usize);
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            let release: unsafe extern "system" fn(usize) -> u32 = transmute(method(self.0, 2));
            release(self.0);
        }
    }
}
struct Lock<'a>(&'a Surface);
impl Drop for Lock<'_> {
    fn drop(&mut self) {
        unsafe {
            let unlock: unsafe extern "system" fn(usize) -> i32 = transmute(method(self.0 .0, 14));
            unlock(self.0 .0);
        }
    }
}
#[repr(C)]
struct Locked {
    pitch: i32,
    bits: *const u8,
}

unsafe fn copy_rows(locked: &Locked, w: u32, h: u32) -> Option<Vec<u8>> {
    let stride = w as usize * 4;
    let pitch = usize::try_from(locked.pitch).ok()?;
    if locked.bits.is_null()
        || pitch < stride
        || pitch.checked_mul(h as usize)? > isize::MAX as usize
    {
        return None;
    }
    let mut pixels = Vec::with_capacity(stride * h as usize);
    for row in 0..h as usize {
        pixels.extend_from_slice(std::slice::from_raw_parts(
            locked.bits.add(row * pitch),
            stride,
        ));
    }
    Some(pixels)
}

// Only called by Present, on the rendering thread. No file IO or PNG work.
unsafe fn read_frame(dev: usize) -> Result<Frame, String> {
    let back: unsafe extern "system" fn(usize, u32, u32, u32, *mut usize) -> i32 =
        transmute(method(dev, 18));
    let create: unsafe extern "system" fn(
        usize,
        u32,
        u32,
        u32,
        u32,
        *mut usize,
        *mut usize,
    ) -> i32 = transmute(method(dev, 36));
    let copy: unsafe extern "system" fn(usize, usize, usize) -> i32 = transmute(method(dev, 32));
    let mut src = 0;
    let hr = back(dev, 0, 0, 0, &mut src);
    if hr < 0 || src == 0 {
        return Err(format!("backbuffer:{hr:#x}"));
    }
    let src = Surface(src);
    let desc: unsafe extern "system" fn(usize, *mut u32) -> i32 = transmute(method(src.0, 12));
    let mut fields = [0u32; 8];
    let hr = desc(src.0, fields.as_mut_ptr());
    if hr < 0 {
        return Err(format!("desc:{hr:#x}"));
    }
    let (fmt, ms, w, h) = (fields[0], fields[4], fields[6], fields[7]);
    if !matches!(fmt, 21 | 22) || !(1..=4096).contains(&w) || !(1..=4096).contains(&h) {
        return Err(format!("format:{fmt}:ms:{ms}:{w}x{h}"));
    }
    let mut dst = 0;
    let hr = create(dev, w, h, fmt, 2, &mut dst, ptr::null_mut());
    if hr < 0 || dst == 0 {
        return Err(format!("create:{hr:#x}:fmt:{fmt}:{w}x{h}"));
    }
    let dst = Surface(dst);
    let hr = copy(dev, src.0, dst.0);
    if hr < 0 {
        return Err(format!("copy:{hr:#x}:fmt:{fmt}:ms:{ms}:{w}x{h}"));
    }
    let lock: unsafe extern "system" fn(usize, *mut Locked, usize, u32) -> i32 =
        transmute(method(dst.0, 13));
    let mut locked = Locked {
        pitch: 0,
        bits: ptr::null(),
    };
    let hr = lock(dst.0, &mut locked, 0, 0x10);
    if hr < 0 {
        return Err(format!("lock:{hr:#x}"));
    }
    let _guard = Lock(&dst);
    copy_rows(&locked, w, h)
        .map(|px| (w, h, px))
        .ok_or_else(|| "copy_rows".into())
}

unsafe extern "system" fn present(
    dev: usize,
    src: usize,
    dst: usize,
    window: usize,
    dirty: usize,
) -> i32 {
    let orig_addr = find_original(dev);
    if DEVICE.load(Acquire) == dev && matches_target_window(window, TARGET_WINDOW.load(Acquire)) {
        let request = PENDING.lock().ok().and_then(|mut p| {
            if matches_target_window(window, TARGET_WINDOW.load(Acquire))
                && DEVICE.compare_exchange(dev, 0, AcqRel, Acquire).is_ok()
            {
                TARGET_WINDOW.store(0, Release);
                p.take()
            } else {
                None
            }
        });
        if let Some(tx) = request {
            let res = std::panic::catch_unwind(|| read_frame(dev))
                .unwrap_or_else(|_| Err("panic".into()));
            let _ = tx.try_send(res);
        }
    }
    if orig_addr == 0 {
        return -2147467259i32; // E_FAIL
    }
    let original: Present = transmute(orig_addr);
    original(dev, src, dst, window, dirty)
}

// Compare/exchange so shutdown never overwrites another component's slot.
unsafe fn swap(slot: usize, expected: usize, value: usize) -> bool {
    let mut old = 0;
    if VirtualProtect(slot as _, 4, PAGE_READWRITE, &mut old) == 0 {
        return false;
    }
    let changed = (&*(slot as *const AtomicUsize))
        .compare_exchange(expected, value, AcqRel, Acquire)
        .is_ok();
    let mut unused = 0;
    VirtualProtect(slot as _, 4, old, &mut unused);
    changed
}

fn install_hook_at(at: usize, hook: usize) -> Result<(), String> {
    if at == 0 || at % std::mem::align_of::<usize>() != 0 {
        return Err("install:align".into());
    }
    let current = unsafe { (&*(at as *const AtomicUsize)).load(Acquire) };
    if current == 0 {
        return Err("install:null".into());
    }
    for entry in &HOOKS {
        if entry.slot.load(Acquire) == at {
            let orig = entry.original.load(Acquire);
            if current == hook {
                return Ok(());
            }
            if current == orig {
                return if unsafe { swap(at, current, hook) } {
                    Ok(())
                } else {
                    Err("install:reswap".into())
                };
            }
            return Err("install:conflict".into());
        }
    }
    if current == hook {
        return Err("install:already_hook".into());
    }
    for entry in &HOOKS {
        if entry.slot.load(Acquire) == 0 {
            entry.original.store(current, Release);
            entry.slot.store(at, Release);
            if unsafe { swap(at, current, hook) } {
                return Ok(());
            }
            entry.slot.store(0, Release);
            entry.original.store(0, Release);
            return Err("install:swap".into());
        }
    }
    Err("install:table_full".into())
}

fn install(dev: usize) -> Result<(), String> {
    let at = unsafe { (*(dev as *const *const usize)).add(17) as usize };
    install_hook_at(at, present as *const () as usize)
}

fn restore_all(hook: usize) -> bool {
    let mut ok = true;
    for entry in &HOOKS {
        let at = entry.slot.load(Acquire);
        if at == 0 {
            continue;
        }
        let orig = entry.original.load(Acquire);
        let current = unsafe { (&*(at as *const AtomicUsize)).load(Acquire) };
        if current == hook && !unsafe { swap(at, hook, orig) } {
            ok = false;
        }
    }
    ok
}

pub fn shutdown() -> bool {
    let Ok(_guard) = SERIAL.lock() else {
        return false;
    };
    DEVICE.store(0, Release);
    TARGET_WINDOW.store(0, Release);
    restore_all(present as *const () as usize)
}

pub fn capture() -> Result<Frame, String> {
    let _guard = SERIAL.lock().map_err(|_| "serial".to_string())?;
    let (dev, main_hwnd) = window_thread::call(|window| {
        let Some(dev) = native::device() else {
            return Err("device".to_string());
        };
        install(dev)?;
        Ok((dev, window as usize))
    })
    .map_err(|_| "window_thread".to_string())??;
    if main_hwnd == 0 {
        return Err("main_hwnd".into());
    }
    let (tx, rx) = mpsc::sync_channel(1);
    *PENDING.lock().map_err(|_| "pending".to_string())? = Some(tx);
    TARGET_WINDOW.store(main_hwnd, Release);
    DEVICE.store(dev, Release);
    let result = rx
        .recv_timeout(Duration::from_millis(1500))
        .map_err(|_| "timeout".to_string())
        .and_then(|inner| inner);
    DEVICE.store(0, Release);
    TARGET_WINDOW.store(0, Release);
    if let Ok(mut pending) = PENDING.lock() {
        pending.take();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ignores_padding_and_rejects_short_pitch() {
        let src = [1, 2, 3, 4, 0, 0, 5, 6, 7, 8, 0, 0];
        let mut data = Locked {
            bits: src.as_ptr(),
            pitch: 6,
        };
        assert_eq!(
            unsafe { copy_rows(&data, 1, 2) }.unwrap(),
            [1, 2, 3, 4, 5, 6, 7, 8]
        );
        data.pitch = 3;
        assert!(unsafe { copy_rows(&data, 1, 2) }.is_none());
    }

    #[test]
    fn present_window_filter_accepts_default_and_main_window_only() {
        assert!(matches_target_window(0, 0x1020));
        assert!(matches_target_window(0x1020, 0x1020));
        assert!(!matches_target_window(0x2040, 0x1020));
        assert!(!matches_target_window(0x1020, 0));
    }

    #[test]
    fn multi_vtable_install_reinstall_and_restore() {
        let _guard = SERIAL.lock().unwrap();
        let mut vt1 = [0usize; 20];
        let mut vt2 = [0usize; 20];
        let orig1 = 0x1111_0000usize;
        let orig2 = 0x2222_0000usize;
        let fake_hook = 0x3333_0000usize;
        vt1[17] = orig1;
        vt2[17] = orig2;
        let dev1 = vt1.as_ptr();
        let dev2 = vt2.as_ptr();
        let slot1 = unsafe { vt1.as_ptr().add(17) as usize };
        let slot2 = unsafe { vt2.as_ptr().add(17) as usize };

        assert!(install_hook_at(slot1, fake_hook).is_ok());
        assert_eq!(vt1[17], fake_hook);
        assert_eq!(find_original(&dev1 as *const _ as usize), orig1);

        // Device Reset switches to a second COM vtable with a distinct Present implementation.
        assert!(install_hook_at(slot2, fake_hook).is_ok());
        assert_eq!(vt2[17], fake_hook);
        assert_eq!(find_original(&dev2 as *const _ as usize), orig2);

        // Device Reset restores slot1 back to orig1 in-place; reinstall must succeed cleanly.
        vt1[17] = orig1;
        assert!(install_hook_at(slot1, fake_hook).is_ok());
        assert_eq!(vt1[17], fake_hook);

        // Shutdown restores both slots cleanly.
        assert!(restore_all(fake_hook));
        assert_eq!(vt1[17], orig1);
        assert_eq!(vt2[17], orig2);

        for entry in &HOOKS {
            entry.slot.store(0, Release);
            entry.original.store(0, Release);
        }
    }
}
