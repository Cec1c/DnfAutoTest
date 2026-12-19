//! Standalone local mock and controlled loopback client launcher.
#[cfg(windows)]
mod client;
#[cfg(windows)]
mod fixture;
use automation_runtime::SessionToken;
use serde_json::json;
use std::io::{self, BufRead, Read, Write};

pub(crate) fn loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost") || matches!(host, "127.0.0.1" | "::1")
}

pub(crate) fn random_hex<const N: usize>() -> io::Result<String> {
    let mut random = [0u8; N];
    getrandom::fill(&mut random).map_err(|_| io::Error::other("OS randomness unavailable"))?;
    Ok(random.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(windows)]
pub(crate) fn read_token_hex(input: &mut impl BufRead) -> io::Result<zeroize::Zeroizing<String>> {
    let mut line = zeroize::Zeroizing::new(Vec::with_capacity(66));
    input.take(66).read_until(b'\n', &mut line)?;
    if line.len() != 65 || line.pop() != Some(b'\n') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid session frame",
        ));
    }
    let _ = SessionToken::parse(&line)?;
    let text = String::from_utf8(line.to_vec())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "Invalid session token"))?;
    Ok(zeroize::Zeroizing::new(text))
}

fn read_token(input: &mut impl BufRead) -> io::Result<SessionToken> {
    let mut line = zeroize::Zeroizing::new(Vec::with_capacity(66));
    input.take(66).read_until(b'\n', &mut line)?;
    if line.len() != 65 || line.pop() != Some(b'\n') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid session frame",
        ));
    }
    SessionToken::parse(&line)
}

fn run() -> io::Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    #[cfg(windows)]
    if args.first().map(String::as_str) == Some("--launch-client") {
        return client::run(&args);
    }
    if args.len() != 3
        || args[1] != "--host"
        || !loopback(&args[2])
        || !matches!(args[0].as_str(), "--mock" | "--check" | "--host-fixture")
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Expected a local mode and --host with a loopback address",
        ));
    }
    #[cfg(windows)]
    if args[0] == "--host-fixture" {
        return fixture::run();
    }
    let arch = std::env::consts::ARCH;
    if args[0] == "--check" {
        println!("{}", json!({"mode":"check","arch":arch,"loopback":true}));
        return Ok(());
    }

    // The owner supplies a fresh secret on an inherited anonymous pipe. Closing
    // the control stream shuts down the server even if the owner has failed.
    if io::IsTerminal::is_terminal(&io::stdin()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Private stdin required",
        ));
    }
    let secret = read_token(&mut io::stdin().lock())?;
    let endpoint = format!(
        r"\\.\pipe\dnf-autotest-{}-{}",
        std::process::id(),
        random_hex::<16>()?
    );
    let (stop, done) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _ = io::stdin().read(&mut [0u8]);
        let _ = stop.send(());
    });
    let driver = driver_dnf::DnfAdapter(driver_mock::MockDriver::default());
    // The shutdown future is first polled only after the listener is bound.
    let shutdown = async {
        let metadata = json!({"mode":"mock","pipe":endpoint,"pid":std::process::id(),"arch":arch});
        let mut out = io::stdout().lock();
        if writeln!(out, "{metadata}")
            .and_then(|_| out.flush())
            .is_err()
        {
            return;
        }
        drop(out);
        let _ = done.await;
    };
    automation_runtime::serve_until(&endpoint, driver, Some(secret), shutdown)
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Local mock unavailable: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_loopback_literals_only() {
        for host in ["localhost", "LOCALHOST", "127.0.0.1", "::1"] {
            assert!(loopback(host));
        }
        for host in [
            "",
            "localhost.invalid",
            "localhost@",
            "::",
            "127.1",
            "localhost/",
        ] {
            assert!(!loopback(host));
        }
    }

    #[test]
    fn fresh_secret_and_strict_framing() {
        let secret = random_hex::<32>().unwrap();
        assert_eq!(secret.len(), 64);
        assert!(secret.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(secret != random_hex::<32>().unwrap());
        assert!(read_token(&mut format!("{secret}\n").as_bytes()).is_ok());
        assert!(read_token(&mut secret.as_bytes()).is_err());
        assert!(read_token(&mut format!("{secret}0\n").as_bytes()).is_err());
        assert!(read_token(&mut &b"\n"[..]).is_err());
    }
}
