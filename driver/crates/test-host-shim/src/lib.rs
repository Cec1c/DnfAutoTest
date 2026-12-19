//! Dedicated fixture DLL. No automatic startup, input, network or game APIs.
#![cfg(windows)]
use automation_runtime::SessionToken;
use host_sdk::{control::Control, DnfAutotestHostVersion};
use serde::Deserialize;
use std::{
    io::{self, Read, Write},
    sync::{mpsc, Mutex},
    thread,
};
use tokio::sync::oneshot;
use zeroize::Zeroizing;

// Leave the release guard a marker even if the fixture DLL is renamed.
#[link_section = ".autotes"]
#[no_mangle]
pub static DnfAutotestFixtureMarker: [u8; 8] = *b"autotest";

struct Worker {
    stop: oneshot::Sender<()>,
    join: thread::JoinHandle<io::Result<()>>,
}

static ACTIVE: Mutex<Option<Worker>> = Mutex::new(None);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Frame<'a> {
    endpoint: String,
    token: &'a str,
}

fn receive(mut input: impl Read) -> Option<(String, SessionToken)> {
    // Do not buffer beyond LF: only the host may consume the EOF signal.
    let mut bytes = Zeroizing::new([0u8; 256]);
    for n in 0..bytes.len() {
        input.read_exact(&mut bytes[n..=n]).ok()?;
        if bytes[n] == b'\n' {
            let frame: Frame = serde_json::from_slice(&bytes[..n]).ok()?;
            let id = frame
                .endpoint
                .strip_prefix(r"\\.\pipe\dnf-autotest-fixture-")?;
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

fn start() -> Option<Worker> {
    // The executable has already verified and locked this DLL before loading.
    let pipe = host_sdk::authorized_control(|k| std::env::var(k).ok(), Control::verify)?;
    let (endpoint, token) = receive(pipe)?;
    let (stop, done) = oneshot::channel();
    let (ready, bound) = mpsc::sync_channel(1);
    let join = thread::Builder::new()
        .spawn(move || {
            let driver = driver_dnf::DnfAdapter(driver_mock::MockDriver::default());
            let shutdown = async {
                // serve_until first polls this future after a successful bind.
                let meta = serde_json::json!({
                    "mode": "fixture", "arch": std::env::consts::ARCH,
                    "pipe": endpoint, "pid": std::process::id(), "token_configured": true,
                });
                let published = {
                    let mut output = io::stdout().lock();
                    writeln!(output, "{meta}")
                        .and_then(|_| output.flush())
                        .is_ok()
                };
                if published && ready.send(()).is_ok() {
                    let _ = done.await;
                }
            };
            automation_runtime::serve_until(&endpoint, driver, Some(token), shutdown)
        })
        .ok()?;
    if bound.recv().is_err() {
        let _ = join.join();
        return None;
    }
    Some(Worker { stop, join })
}

/// # Safety
/// The test executable supplies a readable, aligned version record for this call.
#[no_mangle]
pub unsafe extern "C" fn DnfAutotestDriverInit(version: *const DnfAutotestHostVersion) -> i32 {
    if !unsafe { version.as_ref() }.is_some_and(|v| v.compatible()) {
        return 0;
    }
    let Ok(mut slot) = ACTIVE.lock() else {
        return 0;
    };
    if slot.is_some() {
        return 0;
    }
    *slot = start();
    i32::from(slot.is_some())
}

#[no_mangle]
pub extern "C" fn DnfAutotestDriverShutdown() -> i32 {
    let Ok(mut slot) = ACTIVE.lock() else {
        return 0;
    };
    let Some(worker) = slot.take() else { return 0 };
    let _ = worker.stop.send(());
    i32::from(matches!(worker.join.join(), Ok(Ok(()))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_private_frame() {
        let endpoint = format!(r"\\.\pipe\dnf-autotest-fixture-{}", "b".repeat(32));
        let key = "a".repeat(64);
        let frame = |path: &str, value: &str| {
            format!("{}\n", serde_json::json!({"endpoint":path, "token":value}))
        };
        let valid = frame(&endpoint, &key);
        assert!(receive(valid.as_bytes()).is_some());
        for bad in [
            frame(&endpoint, ""),
            frame(&endpoint, &"z".repeat(64)),
            frame("other", &key),
            frame(&format!("{endpoint}/"), &key),
            frame(&endpoint.replace("fixture", "other"), &key),
            valid.trim_end().to_string(),
            format!("{}{valid}", " ".repeat(256)),
            valid.replace('}', ",\"other\":true}"),
            valid.replace('}', ",\"token\":null}"),
        ] {
            assert!(receive(bad.as_bytes()).is_none());
        }
    }

    #[test]
    fn inactive_without_a_version() {
        assert_eq!(unsafe { DnfAutotestDriverInit(std::ptr::null()) }, 0);
        assert_eq!(DnfAutotestDriverShutdown(), 0);
    }
}
