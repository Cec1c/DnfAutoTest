use super::{
    capture,
    driver::{key_notice_ref, Inventory, NativeUi, RosterEntry, S5a3Driver, WhiteboxUi},
    native, sigprofile, window_thread,
};
use automation_runtime::SessionToken;
use driver_dnf::{ActionOutcome, ActionPhase, DriverError, DriverResult, Snapshot};
use host_sdk::{control::Control, DnfAutotestHostVersion};
use quiet_launch::window as startup_window;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    io::Read,
    ptr,
    sync::{mpsc, Mutex},
    thread,
    time::{Duration, Instant},
};
use tokio::sync::oneshot;
use windows_sys::core::BOOL;
use windows_sys::Win32::{
    Foundation::{SetLastError, ERROR_DLL_INIT_FAILED, ERROR_REVISION_MISMATCH, HWND, LPARAM},
    System::{
        LibraryLoader::{
            GetModuleHandleExW, GetModuleHandleW, GetProcAddress,
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN,
        },
        Threading::GetCurrentThreadId,
    },
    UI::Input::KeyboardAndMouse::IsWindowEnabled,
    UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetForegroundWindow, GetWindow, GetWindowThreadProcessId,
        IsWindowVisible, PostMessageW, GW_OWNER, WM_CLOSE,
    },
};
use zeroize::Zeroizing;

// Leave release-guard a clear marker even if the test driver DLL is renamed.
#[link_section = ".autotes"]
#[no_mangle]
pub static DnfAutotestS5a3Marker: [u8; 8] = *b"autotest";

#[repr(C)]
pub struct Version {
    magic: u32,
    size: u32,
    host_api: u32,
    component: u32,
    config: u32,
    minimum_config: u32,
    native_api: u32,
    flags: u32,
}

#[no_mangle]
pub static ClientPatchPluginVersion: Version = Version {
    magic: 0x3156_5053,
    size: std::mem::size_of::<Version>() as u32,
    host_api: 0x0001_0000,
    component: 0x0001_0000,
    config: 0,
    minimum_config: 0,
    native_api: 0,
    flags: 0,
};

struct ManagedWorker {
    stop: std::sync::Arc<Mutex<Option<oneshot::Sender<()>>>>,
    join: thread::JoinHandle<()>,
}

static WORKER: Mutex<Option<thread::JoinHandle<()>>> = Mutex::new(None);
static MANAGED: Mutex<Option<ManagedWorker>> = Mutex::new(None);

fn main_window_candidate(window: HWND, pid: u32) -> bool {
    let mut owner_pid = 0;
    unsafe {
        if GetWindowThreadProcessId(window, &mut owner_pid) == 0
            || owner_pid != pid
            || IsWindowVisible(window) == 0
            || !GetWindow(window, GW_OWNER).is_null()
        {
            return false;
        }
        let mut class = [0u16; 32];
        let length = GetClassNameW(window, class.as_mut_ptr(), class.len() as i32);
        length > 0
            && class[..length as usize]
                .iter()
                .copied()
                .eq("地下城与勇士".encode_utf16())
    }
}

pub(super) fn resolve_main_window(pid: u32) -> DriverResult<Option<HWND>> {
    struct Search {
        pid: u32,
        window: HWND,
        ambiguous: bool,
    }
    unsafe extern "system" fn visit(window: HWND, parameter: LPARAM) -> BOOL {
        let search = unsafe { &mut *(parameter as *mut Search) };
        if main_window_candidate(window, search.pid) {
            if !search.window.is_null() {
                search.ambiguous = true;
                return 0;
            }
            search.window = window;
        }
        1
    }

    let mut search = Search {
        pid,
        window: ptr::null_mut(),
        ambiguous: false,
    };
    let enumerated = unsafe { EnumWindows(Some(visit), &mut search as *mut Search as LPARAM) };
    if search.ambiguous {
        return Err(DriverError::new(
            "window_unavailable",
            "Multiple main windows for this process",
        ));
    }
    if enumerated == 0 {
        return Err(DriverError::new(
            "window_unavailable",
            "Main window enumeration failed",
        ));
    }
    if search.window.is_null() {
        return Ok(None);
    }
    if !main_window_candidate(search.window, pid) {
        return Err(DriverError::new(
            "window_unavailable",
            "Main window changed during enumeration",
        ));
    }
    Ok(Some(search.window))
}

fn visible_on_screen_count(pid: u32) -> u32 {
    struct Count {
        pid: u32,
        visible_on_screen: u32,
    }
    unsafe extern "system" fn visit(window: HWND, parameter: LPARAM) -> BOOL {
        let state = unsafe { &mut *(parameter as *mut Count) };
        let mut owner_pid = 0;
        if GetWindowThreadProcessId(window, &mut owner_pid) != 0
            && owner_pid == state.pid
            && GetWindow(window, GW_OWNER).is_null()
            && IsWindowVisible(window) != 0
            && startup_window::on_screen(window)
        {
            state.visible_on_screen += 1;
        }
        1
    }
    let mut state = Count {
        pid,
        visible_on_screen: 0,
    };
    unsafe {
        EnumWindows(Some(visit), &mut state as *mut Count as LPARAM);
    }
    state.visible_on_screen
}

fn foreground_is_current_process(pid: u32) -> bool {
    let mut fg_pid = 0;
    unsafe {
        let fg = GetForegroundWindow();
        !fg.is_null() && GetWindowThreadProcessId(fg, &mut fg_pid) != 0 && fg_pid == pid
    }
}

fn window_ready() -> Option<bool> {
    resolve_main_window(std::process::id())
        .ok()
        .map(|window| window.is_some())
}

fn runtime_diagnostics() -> Value {
    let pid = std::process::id();
    let window = resolve_main_window(pid).ok().flatten();
    let (visible, foreground, on_screen) = match window {
        Some(hwnd) => unsafe {
            (
                IsWindowVisible(hwnd) != 0,
                GetForegroundWindow() == hwnd,
                startup_window::on_screen(hwnd),
            )
        },
        None => (false, false, false),
    };
    json!({
        "client_window": {
            "visible": visible,
            "foreground": foreground,
            "onScreen": on_screen,
            "foregroundProcess": foreground_is_current_process(pid),
            "visibleOnScreenCount": visible_on_screen_count(pid),
        },
        "audio": quiet_audio::status(),
        "startup_activations_blocked": startup_window::blocked(),
        "runtime": sigprofile::current().as_json(),
    })
}

fn capture_frame(name: Option<&str>) -> DriverResult<Value> {
    let pid = std::process::id();
    let window = resolve_main_window(pid)?.ok_or_else(|| {
        DriverError::new(
            "window_unavailable",
            "No unique main window for offscreen capture",
        )
    })?;
    capture::capture_window_png(window, name)
}

fn request_close() -> DriverResult<ActionOutcome> {
    let pid = std::process::id();
    let window = resolve_main_window(pid)?.ok_or_else(|| {
        DriverError::new(
            "window_unavailable",
            "No unique main window for this process",
        )
    })?;
    if unsafe { PostMessageW(window, WM_CLOSE, 0, 0) } == 0 {
        return Err(DriverError::new(
            "window_unavailable",
            "The main window refused WM_CLOSE",
        ));
    }
    Ok(ActionOutcome {
        status: ActionPhase::Dispatched,
        detail: json!({"message":"WM_CLOSE","target":"main_window","pid":pid}),
    })
}

fn blocked(window: HWND) -> Option<bool> {
    if unsafe { IsWindowEnabled(window) } == 0 {
        Some(true)
    } else {
        native::modal()
    }
}

fn native_snapshot() -> DriverResult<Snapshot> {
    let pid = std::process::id();
    window_thread::call(move |window| {
        let current = native::scene();
        let (scene, ready) = match current {
            native::Scene::CharacterSelect(manager) => {
                ("character_select", Some(native::roster_ready(manager)))
            }
            native::Scene::Town => ("town", None),
            other => (other.name(), None),
        };
        let modal = match blocked(window) {
            Some(false) => None,
            Some(true) => Some("s5a3_blocking_ui".into()),
            None => Some("unknown".into()),
        };
        let notice = (modal.is_some() && native::key_notice(current).is_some()).then(key_notice_ref);
        if scene == "town" && !startup_window::keep_parked() {
            startup_window::release();
        }
        Snapshot {
            scene: scene.into(),
            character: native::character(),
            modal,
            details: json!({
                "character_roster_ready": ready,
                "dungeonId":current.dungeon(),
                "key_notice_confirmation": notice,
                "client_window": {
                    "visible": unsafe { IsWindowVisible(window) != 0 },
                    "foreground": unsafe { GetForegroundWindow() == window },
                    "onScreen": unsafe { startup_window::on_screen(window) },
                    "foregroundProcess": foreground_is_current_process(pid),
                    "visibleOnScreenCount": visible_on_screen_count(pid),
                },
                "audio": quiet_audio::status(),
                "startup_activations_blocked": startup_window::blocked(),
                "runtime": sigprofile::current().as_json(),
            }),
            ..Snapshot::default()
        }
    })
}

fn read_inventory() -> DriverResult<Option<Inventory>> {
    window_thread::call(|_| match native::scene() {
        native::Scene::Town => native::inventory(),
        _ => None,
    })
}

fn set_inventory(open: bool) -> DriverResult<ActionOutcome> {
    let invoked = window_thread::call(move |window| {
        if !matches!(native::scene(), native::Scene::Town) || blocked(window) != Some(false) {
            return None;
        }
        let before = native::inventory()?.is_open();
        if before != open {
            native::change_inventory(open)?;
        }
        Some(before != open)
    })?
    .ok_or_else(|| {
        DriverError::new(
            "stale_context",
            "S5A3 inventory scene, window or modal is ambiguous",
        )
    })?;

    let deadline = Instant::now() + Duration::from_millis(350);
    while Instant::now() < deadline {
        if read_inventory()
            .ok()
            .flatten()
            .is_some_and(|state| state.is_open() == open)
        {
            return Ok(ActionOutcome {
                status: ActionPhase::Observed,
                detail: json!({"panel":"inventory","open":open,"dispatched":invoked}),
            });
        }
        thread::sleep(Duration::from_millis(15));
    }
    Ok(ActionOutcome {
        status: ActionPhase::Dispatched,
        detail: json!({"panel":"inventory","requestedOpen":open,"dispatched":invoked}),
    })
}

fn read_roster() -> DriverResult<Vec<RosterEntry>> {
    window_thread::call(|_| match native::scene() {
        native::Scene::CharacterSelect(manager) => native::roster(manager),
        _ => None,
    })?
    .ok_or_else(|| DriverError::new("not_loaded", "S5A3 character roster is unavailable"))
}

fn select_character(name: String) -> DriverResult<ActionOutcome> {
    window_thread::call(move |window| {
        if unsafe { IsWindowEnabled(window) } == 0 {
            return None;
        }
        native::select_character(&name)?;
        Some(ActionOutcome {
            status: ActionPhase::Dispatched,
            detail: json!({"requestedCharacter":name}),
        })
    })?
    .ok_or_else(|| {
        DriverError::new(
            "stale_context",
            "S5A3 character could not be selected in the current roster",
        )
    })
}

fn confirm_notice() -> DriverResult<ActionOutcome> {
    window_thread::call(|window| {
        let current = native::scene();
        if unsafe { IsWindowEnabled(window) } == 0 {
            return None;
        }
        native::confirm_key_notice(current)?;
        let kind = match current {
            native::Scene::PvpLobby(None) => "pvp_dojo",
            native::Scene::CharacterSelect(_) => "character_select_notice",
            _ => "key_binding",
        };
        Some(ActionOutcome {
            status: ActionPhase::Dispatched,
            detail: json!({"notice":kind}),
        })
    })?
    .ok_or_else(|| {
        DriverError::new(
            "stale_context",
            "The S5A3 notice confirmation is no longer available",
        )
    })
}

fn read_inventory_slots(list: i32, slots: Vec<u32>) -> DriverResult<Vec<(u32, u32)>> {
    window_thread::call(move |_| native::inventory_slots(list, &slots))?.ok_or_else(|| {
        DriverError::new(
            "stale_context",
            "S5A3 whitebox inventory slots require town scene and verified bindings",
        )
    })
}

fn craft_recipe_slot(slot: u32, expected_item_id: u32, count: u16) -> DriverResult<Value> {
    window_thread::call(move |window| {
        if unsafe { IsWindowEnabled(window) } == 0 || blocked(window) != Some(false) {
            return None;
        }
        native::craft_recipe_slot(slot, expected_item_id, count)?;
        Some(json!({
            "dispatched": true,
            "opcode": 25,
            "slot": slot,
            "itemId": expected_item_id,
            "count": count,
        }))
    })?
    .ok_or_else(|| {
        DriverError::new(
            "stale_context",
            "S5A3 recipe craft refused: require town scene, unblocked UI, matching slot item, and active network buffer",
        )
    })
}

fn dispatch_gameplay(req: super::gameplay::Request) -> DriverResult<Value> {
    window_thread::call(move |window| {
        let enabled = unsafe { IsWindowEnabled(window) } != 0;
        let allowed = match &req {
            super::gameplay::Request::Cast(..) | super::gameplay::Request::Channel(_) => {
                enabled && blocked(window) == Some(false)
            }
            super::gameplay::Request::Packet(op, _) => {
                enabled
                    && (blocked(window) == Some(false)
                        || native::packet_allowed_under_expected_ui(*op))
            }
            _ => true,
        };
        if !allowed {
            return None;
        }
        native::execute(req)
    })?
    .ok_or_else(|| {
        DriverError::new(
            "stale_context",
            "Gameplay probe unavailable or host, binding, scene or skill precondition failed",
        )
    })
}

fn build_driver() -> S5a3Driver {
    let report = sigprofile::current();
    let native_ui = (report.is_ready()
        && native::inventory_binding_matches()
        && native::roster_binding_matches())
    .then_some(NativeUi {
        snapshot: native_snapshot,
        inventory: read_inventory,
        set_inventory,
        roster: read_roster,
        select_character,
        confirm_notice,
    });
    let whitebox_ui =
        (native_ui.is_some() && native::whitebox_binding_matches()).then_some(WhiteboxUi {
            inventory_slots: read_inventory_slots,
            craft_recipe_slot,
        });
    let capture = std::env::var_os("DNF_AUTOTEST_ARTIFACT_DIR")
        .is_some()
        .then_some(capture_frame as fn(Option<&str>) -> DriverResult<Value>);
    let mut driver = S5a3Driver::new(request_close, window_ready, native_ui)
        .with_whitebox(whitebox_ui)
        .with_runtime(runtime_diagnostics, capture);
    if report.is_ready() {
        driver.gameplay = Some(super::gameplay::Bindings {
            names: native::available(),
            dispatch: dispatch_gameplay,
        });
    }
    driver
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BootstrapFrame<'a> {
    endpoint: String,
    token: &'a str,
}

fn receive_bootstrap(mut input: impl Read) -> Option<(String, SessionToken)> {
    let mut bytes = Zeroizing::new([0u8; 256]);
    for n in 0..bytes.len() {
        input.read_exact(&mut bytes[n..=n]).ok()?;
        if bytes[n] == b'\n' {
            let frame: BootstrapFrame = serde_json::from_slice(&bytes[..n]).ok()?;
            let id = frame
                .endpoint
                .strip_prefix(r"\\.\pipe\dnf-autotest-s5a3-")?;
            if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            return Some((
                frame.endpoint,
                SessionToken::parse(frame.token.as_bytes()).ok()?,
            ));
        }
    }
    None
}

fn pin_current_module() -> Option<*mut std::ffi::c_void> {
    let mut module = ptr::null_mut();
    let ok = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_PIN | GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
            (DnfAutotestDriverInit as *const ()).cast(),
            &mut module,
        )
    };
    (ok != 0 && !module.is_null()).then_some(module)
}

fn resolve_ui_thread_id() -> u32 {
    std::env::var("DNF_AUTOTEST_MAIN_TID")
        .ok()
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|&tid| tid != 0)
        .unwrap_or_else(|| unsafe { GetCurrentThreadId() })
}

/// # Safety
/// The explicit local test host passes a readable, aligned version record.
#[no_mangle]
pub unsafe extern "C" fn DnfAutotestDriverInit(version: *const DnfAutotestHostVersion) -> i32 {
    if !unsafe { version.as_ref() }.is_some_and(|v| v.compatible()) {
        unsafe { SetLastError(ERROR_REVISION_MISMATCH) };
        return 0;
    }
    let Ok(mut slot) = MANAGED.lock() else {
        unsafe { SetLastError(ERROR_DLL_INIT_FAILED) };
        return 0;
    };
    if slot.is_some() {
        return 1;
    }
    let Some(mut pipe) = host_sdk::authorized_control(|k| std::env::var(k).ok(), Control::verify)
    else {
        unsafe { SetLastError(ERROR_DLL_INIT_FAILED) };
        return 0;
    };
    let Some(module) = pin_current_module() else {
        return 0;
    };
    let ui_tid = resolve_ui_thread_id();
    // Install offscreen window parking & audio muting before any game frame or audio stream.
    let _ = startup_window::install_for_thread(module, ui_tid);
    quiet_audio::start();

    let Some((endpoint, token)) = receive_bootstrap(&mut pipe) else {
        unsafe { SetLastError(ERROR_DLL_INIT_FAILED) };
        return 0;
    };
    // Run sigscan once before binding so capabilities accurately report native bindings.
    let _ = sigprofile::current();

    let (stop, done) = oneshot::channel();
    let (ready, bound) = mpsc::sync_channel(1);
    let stop_shared = std::sync::Arc::new(Mutex::new(Some(stop)));
    let stop_for_eof = std::sync::Arc::clone(&stop_shared);
    let join = match thread::Builder::new()
        .name("dnf-autotest-s5a3".into())
        .spawn(move || {
            let driver = driver_dnf::DnfAdapter(build_driver());
            let shutdown = async {
                if ready.send(()).is_ok() {
                    let _ = done.await;
                }
            };
            if let Err(error) =
                automation_runtime::serve_until(&endpoint, driver, Some(token), shutdown)
            {
                eprintln!("S5A3 autotest endpoint stopped: {error}");
            }
        }) {
        Ok(handle) => handle,
        Err(_) => {
            unsafe { SetLastError(ERROR_DLL_INIT_FAILED) };
            return 0;
        }
    };
    if bound.recv().is_err() {
        let _ = join.join();
        unsafe { SetLastError(ERROR_DLL_INIT_FAILED) };
        return 0;
    }
    // Watch inherited control pipe EOF in the background so launcher closure stops cleanly.
    let _ = thread::Builder::new()
        .name("dnf-autotest-eof".into())
        .spawn(move || {
            let _ = pipe.read(&mut [0u8]);
            if let Ok(mut guard) = stop_for_eof.lock() {
                if let Some(tx) = guard.take() {
                    let _ = tx.send(());
                }
            }
            let _ = super::backbuffer::shutdown();
            let _ = request_close();
        });
    *slot = Some(ManagedWorker {
        stop: stop_shared,
        join,
    });
    1
}

#[no_mangle]
pub extern "C" fn DnfAutotestDriverShutdown() -> i32 {
    let Ok(mut slot) = MANAGED.lock() else {
        return 0;
    };
    let Some(worker) = slot.take() else {
        return 0;
    };
    if let Ok(mut guard) = worker.stop.lock() {
        if let Some(tx) = guard.take() {
            let _ = tx.send(());
        }
    }
    let joined = worker.join.join().is_ok();
    let restored = super::backbuffer::shutdown();
    startup_window::release();
    i32::from(joined && restored)
}

#[no_mangle]
pub extern "C" fn ClientPatchPluginInit() -> i32 {
    let Ok(mut worker) = WORKER.lock() else {
        unsafe { SetLastError(ERROR_DLL_INIT_FAILED) };
        return 0;
    };
    if worker.as_ref().is_some_and(|worker| !worker.is_finished()) {
        return 1;
    }
    let host = unsafe { GetModuleHandleW(ptr::null()) };
    let Some(version) =
        (unsafe { GetProcAddress(host, c"ClientPatchPluginHostVersion".as_ptr().cast()) })
    else {
        unsafe { SetLastError(ERROR_REVISION_MISMATCH) };
        return 0;
    };
    let version = unsafe { &*(version as *const Version) };
    if version.magic != ClientPatchPluginVersion.magic
        || version.size < ClientPatchPluginVersion.size
        || version.host_api >> 16 != ClientPatchPluginVersion.host_api >> 16
        || version.host_api < ClientPatchPluginVersion.host_api
    {
        unsafe { SetLastError(ERROR_REVISION_MISMATCH) };
        return 0;
    }
    if pin_current_module().is_none() {
        return 0;
    }
    if !startup_window::install() {
        return 0;
    }
    quiet_audio::start();
    let _ = sigprofile::current();
    let endpoint = format!(r"\\.\pipe\game-driver-{}", std::process::id());
    match thread::Builder::new()
        .name("game-driver-s5a3".into())
        .spawn(move || {
            if let Err(error) =
                automation_runtime::serve(&endpoint, driver_dnf::DnfAdapter(build_driver()))
            {
                eprintln!("S5A3 driver endpoint stopped: {error}");
            }
        }) {
        Ok(handle) => {
            *worker = Some(handle);
            1
        }
        Err(_) => {
            startup_window::release();
            unsafe { SetLastError(ERROR_DLL_INIT_FAILED) };
            0
        }
    }
}
