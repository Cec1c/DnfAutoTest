use std::{
    ffi::c_void,
    ptr::null_mut,
    sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering},
};
use windows_sys::core::BOOL;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONULL},
    System::Threading::{GetCurrentProcessId, GetCurrentThreadId},
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            CallNextHookEx, EnumWindows, GetClassNameW, GetForegroundWindow, GetSystemMetrics,
            GetWindow, GetWindowThreadProcessId, SetWindowPos, SetWindowsHookExW,
            UnhookWindowsHookEx, CBTACTIVATESTRUCT, CBT_CREATEWNDW, GW_OWNER, HCBT_ACTIVATE,
            HCBT_CREATEWND, SM_CXVIRTUALSCREEN, SM_XVIRTUALSCREEN, SWP_NOACTIVATE, SWP_NOMOVE,
            SWP_NOSIZE, SWP_NOZORDER, WH_CBT, WINDOWPOS, WM_NCDESTROY, WM_WINDOWPOSCHANGING,
            WS_CHILD, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        },
    },
};

static HOOK: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static BLOCKED: AtomicU32 = AtomicU32::new(0);
static PARK_WINDOWS: AtomicBool = AtomicBool::new(false);
static KEEP_NO_ACTIVATE: AtomicBool = AtomicBool::new(false);
static KEEP_PARKED: AtomicBool = AtomicBool::new(false);

pub fn install() -> bool {
    install_for_thread(null_mut(), unsafe { GetCurrentThreadId() })
}

/// Install startup window parking on a specific UI thread of the current process.
/// When `thread_id` is another thread in this process, pass the DLL module handle.
pub fn install_for_thread(module: *mut c_void, thread_id: u32) -> bool {
    if std::env::var_os(crate::BACKGROUND_MARKER).as_deref() != Some("1".as_ref()) {
        return true;
    }
    let minimized = std::env::var_os(crate::MINIMIZED_MARKER).as_deref() == Some("1".as_ref());
    let visible_no_activate =
        std::env::var_os(crate::VISIBLE_NO_ACTIVATE_MARKER).as_deref() == Some("1".as_ref());
    let autotest = std::env::var_os("DNF_AUTOTEST_ENABLE").as_deref() == Some("1".as_ref());
    KEEP_NO_ACTIVATE.store(visible_no_activate || autotest, Ordering::Relaxed);
    KEEP_PARKED.store(autotest && !minimized && !visible_no_activate, Ordering::Relaxed);
    let ok = install_hook_for_thread(module, thread_id, !minimized && !visible_no_activate);
    if ok && !minimized && !visible_no_activate {
        park_existing_windows();
    }
    ok
}

pub fn keep_parked() -> bool {
    KEEP_PARKED.load(Ordering::Relaxed)
}

#[cfg(test)]
fn install_hook(park_windows: bool) -> bool {
    KEEP_PARKED.store(false, Ordering::Relaxed);
    install_hook_for_thread(null_mut(), unsafe { GetCurrentThreadId() }, park_windows)
}

fn install_hook_for_thread(_module: *mut c_void, thread_id: u32, park_windows: bool) -> bool {
    PARK_WINDOWS.store(park_windows, Ordering::Relaxed);
    if !HOOK.load(Ordering::Acquire).is_null() {
        return true;
    }
    unsafe {
        // For any thread in the current process, hMod must be NULL so Windows attaches directly.
        let hook = SetWindowsHookExW(WH_CBT, Some(filter), null_mut(), thread_id);
        if hook.is_null() {
            return false;
        }
        if HOOK
            .compare_exchange(null_mut(), hook, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            UnhookWindowsHookEx(hook);
        }
        true
    }
}

pub fn park_existing_windows() {
    unsafe extern "system" fn visit(window: HWND, parameter: LPARAM) -> BOOL {
        let pid = parameter as u32;
        let mut owner_pid = 0;
        if GetWindowThreadProcessId(window, &mut owner_pid) != 0
            && owner_pid == pid
            && GetWindow(window, GW_OWNER).is_null()
            && on_screen(window)
        {
            SetWindowPos(
                window,
                null_mut(),
                parking_x(),
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER,
            );
        }
        1
    }
    unsafe {
        let pid = GetCurrentProcessId();
        EnumWindows(Some(visit), pid as LPARAM);
    }
}

pub(super) fn parking_x() -> i32 {
    unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN) + 64 }
}

/// Reports overlap with a monitor for a validated game HWND.
pub unsafe fn on_screen(window: HWND) -> bool {
    !MonitorFromWindow(window, MONITOR_DEFAULTTONULL).is_null()
}

unsafe extern "system" fn filter(code: i32, window: WPARAM, data: LPARAM) -> LRESULT {
    if data != 0 && !HOOK.load(Ordering::Acquire).is_null() {
        match code as u32 {
            HCBT_CREATEWND if PARK_WINDOWS.load(Ordering::Relaxed) => {
                let creation = &*(data as *const CBT_CREATEWNDW);
                if let Some(settings) = creation.lpcs.as_mut() {
                    // Keep the display surface available without putting it on a monitor.
                    if settings.style as u32 & WS_CHILD == 0 {
                        settings.x = parking_x();
                        if KEEP_PARKED.load(Ordering::Relaxed) {
                            settings.dwExStyle |= WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
                        }
                        SetWindowSubclass(window as HWND, Some(park_window_position), 0, 0);
                    }
                }
            }
            HCBT_ACTIVATE => {
                let mut foreground_pid = 0;
                GetWindowThreadProcessId(GetForegroundWindow(), &mut foreground_pid);
                let activation = &*(data as *const CBTACTIVATESTRUCT);
                if foreground_pid != std::process::id() && activation.fMouse == 0 {
                    BLOCKED.fetch_add(1, Ordering::Relaxed);
                    return 1;
                }
            }
            _ => {}
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, window, data)
}

unsafe extern "system" fn park_window_position(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _data: usize,
) -> LRESULT {
    if message == WM_NCDESTROY || HOOK.load(Ordering::Acquire).is_null() {
        RemoveWindowSubclass(window, Some(park_window_position), id);
        return DefSubclassProc(window, message, wparam, lparam);
    }
    let result = DefSubclassProc(window, message, wparam, lparam);
    if message == WM_WINDOWPOSCHANGING && lparam != 0 {
        let position = &mut *(lparam as *mut WINDOWPOS);
        if KEEP_PARKED.load(Ordering::Relaxed) {
            position.flags |= SWP_NOACTIVATE;
            if position.flags & SWP_NOMOVE == 0 || on_screen(window) {
                position.flags &= !SWP_NOMOVE;
                position.x = parking_x();
            }
        } else if position.flags & SWP_NOMOVE == 0 {
            position.x = parking_x();
        }
    }
    result
}

/// Keep suppressing unsolicited activation for a visible, user-observable session.
/// Mouse activation remains available, and startup failures can still call release.
pub fn finish_startup() {
    if !KEEP_NO_ACTIVATE.load(Ordering::Relaxed) && !KEEP_PARKED.load(Ordering::Relaxed) {
        release();
    }
}

pub fn release() {
    KEEP_PARKED.store(false, Ordering::Relaxed);
    let hook = HOOK.swap(null_mut(), Ordering::AcqRel);
    if !hook.is_null() {
        unsafe { UnhookWindowsHookEx(hook) };
    }
}

// Win32 class names can use 256 UTF-16 units. Reserve the NUL and a truncation sentinel.
pub const WINDOW_CLASS_BUFFER_LEN: usize = 256 + 2;

/// Parameterized main-window class matcher supporting both exact class names (e.g. DNF 90)
/// and isolated/multi-instance class prefixes/markers exceeding 32 UTF-16 code units (e.g. DNF 95).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClassMatcher<'a> {
    Exact(&'a str),
    PrefixOrMarker { prefix: &'a str, marker: &'a str },
}

/// Pure UTF-16 class-name comparison usable in unit tests and Win32 `GetClassNameW` buffers.
pub fn class_name_matches(actual: &[u16], matcher: ClassMatcher<'_>) -> bool {
    if actual.is_empty() {
        return false;
    }
    match matcher {
        ClassMatcher::Exact(expected) => actual.iter().copied().eq(expected.encode_utf16()),
        ClassMatcher::PrefixOrMarker { prefix, marker } => {
            let prefix_units: Vec<u16> = prefix.encode_utf16().collect();
            if !prefix_units.is_empty() && actual.starts_with(&prefix_units) {
                return true;
            }
            let marker_units: Vec<u16> = marker.encode_utf16().collect();
            !marker_units.is_empty()
                && actual
                    .windows(marker_units.len())
                    .any(|win| win == marker_units.as_slice())
        }
    }
}

/// Match only a complete Win32 class name.
pub unsafe fn matches_window_class(window: HWND, matcher: ClassMatcher<'_>) -> bool {
    if window.is_null() {
        return false;
    }
    let mut class = [0u16; WINDOW_CLASS_BUFFER_LEN];
    let length = GetClassNameW(window, class.as_mut_ptr(), class.len() as i32);
    length > 0
        && (length as usize) < class.len() - 1
        && class_name_matches(&class[..length as usize], matcher)
}

pub fn blocked() -> u32 {
    BLOCKED.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, GetWindowRect, IsWindowVisible, SetWindowPos, ShowWindow,
        SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SW_SHOWNOACTIVATE, WS_OVERLAPPEDWINDOW,
    };

    fn create_test_window() -> HWND {
        let class = [83, 84, 65, 84, 73, 67, 0]; // STATIC
        unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                WS_OVERLAPPEDWINDOW,
                10,
                10,
                100,
                100,
                null_mut(),
                null_mut(),
                null_mut(),
                std::ptr::null(),
            )
        }
    }

    #[test]
    fn background_parks_windows_while_minimized_keeps_the_position() {
        assert!(install_hook(true));
        let window = create_test_window();
        let parked = !window.is_null() && !unsafe { on_screen(window) };
        let stays_parked = parked
            && unsafe {
                SetWindowPos(
                    window,
                    null_mut(),
                    20,
                    20,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER,
                );
                !on_screen(window)
            };
        let visible = stays_parked
            && unsafe {
                ShowWindow(window, SW_SHOWNOACTIVATE);
                IsWindowVisible(window) != 0 && !on_screen(window)
            };
        if !window.is_null() {
            unsafe { DestroyWindow(window) };
        }
        release();
        assert!(parked);
        assert!(stays_parked);
        assert!(visible);

        assert!(install_hook(false));
        let window = create_test_window();
        let mut bounds = RECT::default();
        let keeps_position = !window.is_null()
            && unsafe { GetWindowRect(window, &mut bounds) } != 0
            && bounds.left == 10;
        if !window.is_null() {
            unsafe { DestroyWindow(window) };
        }
        release();
        assert!(keeps_position);
    }

    #[test]
    fn window_class_matcher_supports_exact_and_long_isolated_classes() {
        let to_utf16 = |s: &str| -> Vec<u16> { s.encode_utf16().collect() };

        // Exact matching preserves default 90 behavior.
        let exact = ClassMatcher::Exact("地下城与勇士");
        assert!(class_name_matches(&to_utf16("地下城与勇士"), exact));
        assert!(!class_name_matches(&to_utf16("地下城与勇士_extra"), exact));
        assert!(!class_name_matches(&[], exact));

        // Prefix/marker matching supports DNF 95 single- and multi-instance isolated class names (> 32 UTF-16 chars).
        let isolated = ClassMatcher::PrefixOrMarker {
            prefix: "Dungeon & Fighter 95",
            marker: "_D95_",
        };
        assert!(class_name_matches(&to_utf16("Dungeon & Fighter 95"), isolated));
        let multi = "Dungeon & Fighter 95_D95_1234567890";
        assert!(multi.encode_utf16().count() > 32);
        assert!(multi.encode_utf16().count() < WINDOW_CLASS_BUFFER_LEN);
        assert!(class_name_matches(&to_utf16(multi), isolated));
        assert!(class_name_matches(&to_utf16("CustomApp_D95_42"), isolated));
        assert!(!class_name_matches(&to_utf16("STATIC"), isolated));

        // A marker near the Win32 class-name limit must not be truncated.
        let long = to_utf16(&format!("{}_D95_1", "x".repeat(249)));
        assert!(long.len() + 1 < WINDOW_CLASS_BUFFER_LEN);
        assert!(class_name_matches(&long, isolated));

        // Verify live Win32 GetClassNameW integration.
        let hwnd = create_test_window();
        assert!(!hwnd.is_null());
        assert!(unsafe { matches_window_class(hwnd, ClassMatcher::Exact("Static")) }
            || unsafe { matches_window_class(hwnd, ClassMatcher::Exact("STATIC")) });
        assert!(!unsafe { matches_window_class(hwnd, isolated) });
        unsafe { DestroyWindow(hwnd) };
    }
}
