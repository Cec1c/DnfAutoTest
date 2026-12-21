//! Controlled loopback-only local client launcher.
//! Uses standard CreateProcessW with quiet-launch::Mode::Background and an explicit
//! inherited anonymous pipe handle whitelist (ZERO remote injection APIs).
use crate::{loopback, random_hex, read_token_hex};
use quiet_launch::{Mode, SpawnOptions};
use serde_json::json;
use std::{
    ffi::OsStr,
    fs,
    io::{self, IsTerminal, Read, Write},
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    ptr,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT},
    Security::SECURITY_ATTRIBUTES,
    Storage::FileSystem::{WriteFile, FILE_ATTRIBUTE_REPARSE_POINT},
    System::Pipes::{CreatePipe, WaitNamedPipeW},
};
use zeroize::Zeroizing;

pub struct ClientLaunchArgs {
    pub driver: String,
    pub host: String,
    pub client_exe: PathBuf,
    pub client_args: Vec<String>,
    pub profile: Option<PathBuf>,
    pub artifact_dir: Option<PathBuf>,
    pub timeout_ms: u64,
}

fn validate_driver(raw: &str) -> io::Result<String> {
    match raw {
        "s5a3" | "s5a9" => Ok(raw.to_owned()),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Unsupported --driver '{raw}' (expected 's5a3' or 's5a9')"),
        )),
    }
}

pub(crate) fn pipe_endpoint_for(driver: &str, nonce_hex: &str) -> String {
    format!(r"\\.\pipe\dnf-autotest-{driver}-{nonce_hex}")
}

fn arg_targets_only_loopback(arg: &str) -> bool {
    // Reject any '?' delimited client launch string whose host segment is non-loopback.
    if let Some((_, tail)) = arg.split_once('?') {
        if !tail.split_once('?').is_some_and(|(host, _)| loopback(host)) {
            return false;
        }
    } else {
        let (flag, value) = arg.split_once('=').unwrap_or(("", arg));
        let endpoint = flag.eq_ignore_ascii_case("--server") || flag.eq_ignore_ascii_case("--host");
        if endpoint || (flag.is_empty() && value.contains(['.', ':'])) {
            return loopback(value)
                || value.split_once(':').is_some_and(|(host, port)| {
                    loopback(host) && port.parse::<u16>().is_ok()
                });
        }
    }
    // Also reject any raw IPv4 literal other than 127.0.0.1 in launch arguments.
    for token in arg.split(|c: char| !(c.is_ascii_digit() || c == '.')) {
        if token.split('.').count() == 4
            && token.split('.').all(|part| !part.is_empty() && part.parse::<u8>().is_ok())
            && token != "127.0.0.1"
        {
            return false;
        }
    }
    true
}

pub fn parse_client_args(args: &[String]) -> io::Result<ClientLaunchArgs> {
    let mut driver = "s5a3".to_owned();
    let mut host = None;
    let mut client_exe = None;
    let mut client_args = Vec::new();
    let mut profile = None;
    let mut artifact_dir = None;
    let mut timeout_ms = 20_000u64;
    let mut i = 1;
    while i < args.len() {
        let flag = args[i].as_str();
        let next = args.get(i + 1).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, format!("Missing value for {flag}"))
        })?;
        match flag {
            "--driver" => driver = validate_driver(next)?,
            "--host" => host = Some(next.clone()),
            "--client-exe" => client_exe = Some(PathBuf::from(next)),
            "--client-arg" => {
                if !arg_targets_only_loopback(next) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "Client argument targets a non-loopback address",
                    ));
                }
                client_args.push(next.clone());
            }
            "--profile" => profile = Some(PathBuf::from(next)),
            "--artifact-dir" => artifact_dir = Some(PathBuf::from(next)),
            "--timeout-ms" => {
                timeout_ms = next.parse::<u64>().ok().filter(|&ms| (1_000..=120_000).contains(&ms)).ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "timeout-ms must be 1000..=120000")
                })?;
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("Unknown option: {flag}"),
                ));
            }
        }
        i += 2;
    }
    let host = host.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Missing --host"))?;
    if !loopback(&host) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Client launch requires a loopback --host",
        ));
    }
    let client_exe = client_exe
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Missing --client-exe"))?;
    Ok(ClientLaunchArgs {
        driver,
        host,
        client_exe,
        client_args,
        profile,
        artifact_dir,
        timeout_ms,
    })
}

fn ensure_plain_file(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Target path must be a regular local file",
        ));
    }
    Ok(())
}

fn ensure_plain_dir(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir() || meta.file_type().is_symlink() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Directory path must be a real local directory",
        ));
    }
    Ok(())
}

struct OwnedHandle(HANDLE);
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CloseHandle(self.0) };
        }
    }
}

fn write_all_handle(handle: HANDLE, mut data: &[u8]) -> io::Result<()> {
    while !data.is_empty() {
        let mut written = 0u32;
        let ok = unsafe {
            WriteFile(
                handle,
                data.as_ptr(),
                data.len().min(u32::MAX as usize) as u32,
                &mut written,
                ptr::null_mut(),
            )
        };
        if ok == 0 || written == 0 {
            return Err(io::Error::last_os_error());
        }
        data = &data[written as usize..];
    }
    Ok(())
}

fn pipe_ready(endpoint: &str) -> bool {
    let wide: Vec<u16> = OsStr::new(endpoint).encode_wide().chain([0]).collect();
    unsafe { WaitNamedPipeW(wide.as_ptr(), 50) != 0 }
}

pub fn run(args: &[String]) -> io::Result<()> {
    let cfg = parse_client_args(args)?;
    let _ = &cfg.host;
    if io::stdin().is_terminal() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Private stdin required",
        ));
    }
    ensure_plain_file(&cfg.client_exe)?;
    let cwd = cfg
        .client_exe
        .parent()
        .and_then(Path::to_str)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Invalid client path"))?;
    if let Some(profile) = &cfg.profile {
        ensure_plain_file(profile)?;
    }
    if let Some(dir) = &cfg.artifact_dir {
        ensure_plain_dir(dir)?;
    }

    let token_hex = read_token_hex(&mut io::stdin().lock())?;
    let endpoint = pipe_endpoint_for(&cfg.driver, &random_hex::<16>()?);
    let frame = Zeroizing::new(format!(
        "{{\"endpoint\":\"{}\",\"token\":\"{}\"}}\n",
        endpoint.replace('\\', "\\\\"),
        token_hex.as_str()
    ));
    drop(token_hex);

    let mut read_raw: HANDLE = ptr::null_mut();
    let mut write_raw: HANDLE = ptr::null_mut();
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: ptr::null_mut(),
        bInheritHandle: 0,
    };
    if unsafe { CreatePipe(&mut read_raw, &mut write_raw, &sa, 4096) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let read_handle = OwnedHandle(read_raw);
    let mut write_handle = Some(OwnedHandle(write_raw));
    if unsafe { SetHandleInformation(read_handle.0, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0
    {
        return Err(io::Error::last_os_error());
    }
    write_all_handle(write_handle.as_ref().unwrap().0, frame.as_bytes())?;
    drop(frame);

    let mut extra_env = vec![
        ("DNF_AUTOTEST_ENABLE".to_owned(), "1".to_owned()),
        ("DNF_AUTOTEST_DRIVER".to_owned(), cfg.driver.clone()),
        ("DNF_AUTOTEST_HOST_MODE".to_owned(), "loopback_only".to_owned()),
        (
            "DNF_AUTOTEST_CTRL_HANDLE".to_owned(),
            (read_handle.0 as usize).to_string(),
        ),
        ("GAME_DRIVER_LOG".to_owned(), "0".to_owned()),
    ];
    if let Some(profile) = &cfg.profile {
        extra_env.push((
            "DNF_AUTOTEST_PROFILE".to_owned(),
            profile.to_string_lossy().into_owned(),
        ));
    }
    if let Some(dir) = &cfg.artifact_dir {
        extra_env.push((
            "DNF_AUTOTEST_ARTIFACT_DIR".to_owned(),
            dir.to_string_lossy().into_owned(),
        ));
    }
    let exe_str = cfg.client_exe.to_string_lossy().into_owned();
    let inherit = [read_handle.0];
    let launch = quiet_launch::spawn_with_options(
        &exe_str,
        &cfg.client_args,
        Some(cwd),
        &SpawnOptions {
            mode: Mode::Background,
            extra_env: &extra_env,
            inherit_handles: &inherit,
        },
    )?;
    // Parent no longer needs the read end once the child has inherited it.
    drop(read_handle);

    let deadline = Instant::now() + Duration::from_millis(cfg.timeout_ms);
    let mut ready = false;
    while Instant::now() < deadline {
        if let Some(code) = launch.early_exit()? {
            drop(write_handle);
            return Err(io::Error::other(format!(
                "Client exited before driver pipe became ready (code {code})"
            )));
        }
        if pipe_ready(&endpoint) {
            ready = true;
            break;
        }
        thread::sleep(Duration::from_millis(40));
    }
    if !ready {
        drop(write_handle);
        let _ = launch.wait_timeout(1500);
        let _ = launch.terminate();
        let _ = launch.wait_timeout(2000);
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "Timed out waiting for client driver pipe",
        ));
    }

    let meta = json!({
        "mode": "client",
        "driver": cfg.driver,
        "pipe": endpoint,
        "pid": launch.pid(),
        "arch": "x86",
        "token_configured": true,
    });
    {
        let mut out = io::stdout().lock();
        writeln!(out, "{meta}")?;
        out.flush()?;
    }

    let (stdin_tx, stdin_rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = io::stdin().read(&mut [0u8]);
        let _ = stdin_tx.send(());
    });

    loop {
        if stdin_rx.try_recv().is_ok() {
            // Closing the control write end signals driver-s5a3 to shut down & post WM_CLOSE.
            drop(write_handle.take());
            if launch.wait_timeout(5000)?.is_none() {
                let _ = launch.terminate();
                let _ = launch.wait_timeout(3000);
            }
            return Ok(());
        }
        if launch.wait_timeout(50)?.is_some() {
            drop(write_handle.take());
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_args_enforce_loopback_only() {
        let ok = parse_client_args(&[
            "--launch-client".into(),
            "--host".into(),
            "127.0.0.1".into(),
            "--client-exe".into(),
            "client.exe".into(),
            "--client-arg".into(),
            "99?127.0.0.1?7001?0?00000000000000000000000000000000?01".into(),
        ]);
        assert!(ok.is_ok());

        let remote_ip = ["10", "0", "0", "9"].join(".");
        assert!(!arg_targets_only_loopback(&format!("99?{remote_ip}?7001?0?abc")));
        assert!(!arg_targets_only_loopback(&format!("--server={remote_ip}")));
        assert!(!arg_targets_only_loopback("99?remote.invalid?7001?0?abc"));
        assert!(arg_targets_only_loopback("99?127.0.0.1?7001?0?abc"));
        assert!(arg_targets_only_loopback("99?localhost?7001?0?abc"));
        assert!(arg_targets_only_loopback("--server=localhost"));
        assert!(!arg_targets_only_loopback("99?remote.invalid"));
        assert!(!arg_targets_only_loopback("--server=remote.invalid"));
        assert!(!arg_targets_only_loopback("--host=2001:db8::1"));
        assert!(!arg_targets_only_loopback("remote.invalid"));
        assert!(arg_targets_only_loopback("127.0.0.1:7001"));
        assert!(arg_targets_only_loopback("::1"));
        assert!(!arg_targets_only_loopback("::1:80"));
        assert!(arg_targets_only_loopback("--config=local.toml"));

        let bad_host = parse_client_args(&[
            "--launch-client".into(),
            "--host".into(),
            "remote.invalid".into(),
            "--client-exe".into(),
            "client.exe".into(),
        ]);
        assert!(bad_host.is_err());

        let bad_arg = parse_client_args(&[
            "--launch-client".into(),
            "--host".into(),
            "127.0.0.1".into(),
            "--client-exe".into(),
            "client.exe".into(),
            "--client-arg".into(),
            format!("99?{remote_ip}?7001?0?abc"),
        ]);
        assert!(bad_arg.is_err());
    }

    #[test]
    fn driver_flag_parameterizes_pipe_and_validates_s5a9_loopback_args() {
        let default_cfg = parse_client_args(&[
            "--launch-client".into(),
            "--host".into(),
            "127.0.0.1".into(),
            "--client-exe".into(),
            "client.exe".into(),
        ])
        .unwrap();
        assert_eq!(default_cfg.driver, "s5a3");
        assert_eq!(
            pipe_endpoint_for(&default_cfg.driver, "0123456789abcdef0123456789abcdef"),
            r"\\.\pipe\dnf-autotest-s5a3-0123456789abcdef0123456789abcdef"
        );

        let s5a9_arg =
            "99?127.0.0.1?23100?tester?e10adc3949ba59abbe56e057f20f883e?1?0?0?0?0?0?2?0?0?0?0";
        let s5a9_cfg = parse_client_args(&[
            "--launch-client".into(),
            "--driver".into(),
            "s5a9".into(),
            "--host".into(),
            "127.0.0.1".into(),
            "--client-exe".into(),
            "ARAD.exe".into(),
            "--client-arg".into(),
            s5a9_arg.into(),
        ])
        .unwrap();
        assert_eq!(s5a9_cfg.driver, "s5a9");
        assert_eq!(s5a9_cfg.client_args, vec![s5a9_arg.to_owned()]);
        assert_eq!(
            pipe_endpoint_for(&s5a9_cfg.driver, "fedcba9876543210fedcba9876543210"),
            r"\\.\pipe\dnf-autotest-s5a9-fedcba9876543210fedcba9876543210"
        );

        let remote_ip = ["198", "51", "100", "9"].join(".");
        let bad_s5a9_arg = format!(
            "99?{remote_ip}?23100?tester?e10adc3949ba59abbe56e057f20f883e?1?0?0?0?0?0?2?0?0?0?0"
        );
        assert!(parse_client_args(&[
            "--launch-client".into(),
            "--driver".into(),
            "s5a9".into(),
            "--host".into(),
            "127.0.0.1".into(),
            "--client-exe".into(),
            "ARAD.exe".into(),
            "--client-arg".into(),
            bad_s5a9_arg,
        ])
        .is_err());

        assert!(parse_client_args(&[
            "--launch-client".into(),
            "--driver".into(),
            "unknown".into(),
            "--host".into(),
            "127.0.0.1".into(),
            "--client-exe".into(),
            "ARAD.exe".into(),
        ])
        .is_err());
    }
}
