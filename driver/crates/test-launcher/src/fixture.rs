//! The fixture is loaded by this executable only, from a locked sibling file.
//! No client paths, DLL names or hashes are accepted at runtime.
use host_sdk::{control::Control, DnfAutotestHostVersion, Init, Shutdown};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::PathBuf,
};
use windows_sys::Win32::{
    Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, FILE_SHARE_READ},
    System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
        LOAD_LIBRARY_SEARCH_SYSTEM32,
    },
};

// The PE section name field holds eight bytes.
#[link_section = ".autotes"]
#[no_mangle]
pub static ClientPatchPluginHostVersion: DnfAutotestHostVersion = host_sdk::VERSION;

fn sibling() -> Option<(File, PathBuf)> {
    // The two-stage build pins the first-party Mock DLL into the executable.
    // An ordinary launcher build has no pin and refuses this mode.
    let digest = option_env!("DNF_AUTOTEST_FIXTURE_SHA256")?;
    let path = std::env::current_exe()
        .ok()?
        .with_file_name("dnf_autotest_fixture.dll");
    for p in path.ancestors() {
        if fs::symlink_metadata(p).ok()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return None;
        }
    }
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&path)
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut hash = Sha256::new();
    io::copy(&mut file, &mut hash).ok()?;
    digest
        .eq_ignore_ascii_case(&format!("{:x}", hash.finalize()))
        .then_some((file, path))
}

fn denied() -> io::Error {
    io::Error::other("Fixture unavailable")
}

pub fn run() -> io::Result<()> {
    let (mut pipe, (_lock, path)) =
        host_sdk::authorize(|k| std::env::var(k).ok(), Control::verify, sibling)
            .ok_or_else(denied)?;
    let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    // Only the pinned fixture ABI is accepted. Keep it mapped through process
    // exit so the loader never unloads Rust thread-local destructors early.
    let (init, shutdown): (Init, Shutdown) = unsafe {
        let dll = LoadLibraryExW(
            wide.as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        if dll.is_null() {
            return Err(denied());
        }
        let start =
            GetProcAddress(dll, c"DnfAutotestDriverInit".as_ptr().cast()).ok_or_else(denied)?;
        let stop =
            GetProcAddress(dll, c"DnfAutotestDriverShutdown".as_ptr().cast()).ok_or_else(denied)?;
        (
            std::mem::transmute::<unsafe extern "system" fn() -> isize, Init>(start),
            std::mem::transmute::<unsafe extern "system" fn() -> isize, Shutdown>(stop),
        )
    };
    if unsafe { init(&ClientPatchPluginHostVersion) } != 1 {
        return Err(denied());
    }
    let eof = matches!(pipe.read(&mut [0]), Ok(0));
    if unsafe { shutdown() } != 1 || !eof {
        return Err(denied());
    }
    Ok(())
}
