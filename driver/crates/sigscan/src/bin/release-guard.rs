//! Check a frozen, unpacked staging tree against a separately trusted manifest.
use serde::Deserialize;
use sha2::{Digest, Sha256};
use sigscan::Image;
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read, Seek},
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    file: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    path: String,
    bytes: u64,
    sha256: String,
}

fn allowed(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    !lower.contains("autotest")
        && !lower.contains("dpsmeter.orig")
        && !lower.contains("atlasworkers101.orig")
        && !lower.contains("test-launcher")
        && !lower.contains("test-host-shim")
        && path.split('/').all(|part| {
            !part.is_empty()
                && !part.ends_with(['.', ' '])
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._- ".contains(&b))
        })
}

fn plain(path: &Path) -> Option<fs::Metadata> {
    let info = fs::symlink_metadata(path).ok()?;
    if info.is_symlink() {
        return None;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if info.file_attributes() & 0x400 != 0 {
            return None;
        }
    }
    Some(info)
}

fn check_file(path: &Path, record: &Entry) -> Option<()> {
    let mut f = File::open(path).ok()?;
    if f.metadata().ok()?.len() != record.bytes {
        return None;
    }
    let mut head = [0; 2];
    let mz = f.read_exact(&mut head).is_ok() && &head == b"MZ";
    f.rewind().ok()?;
    let mut hash = Sha256::new();
    let name = record.path.to_ascii_lowercase();
    let dll = name.ends_with(".dll");
    if mz || dll || name.ends_with(".exe") {
        const MAX_PE: u64 = 256 * 1024 * 1024;
        if record.bytes > MAX_PE || !(dll || name.ends_with(".exe")) {
            return None;
        }
        let mut bytes = Vec::new();
        f.take(MAX_PE + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 != record.bytes {
            return None;
        }
        let image = Image::parse(&bytes)?;
        if image.dll != dll || image.has_test_marker() {
            return None;
        }
        hash.update(&bytes);
    } else if io::copy(&mut f, &mut hash).ok()? != record.bytes {
        return None;
    }
    record
        .sha256
        .eq_ignore_ascii_case(&format!("{:x}", hash.finalize()))
        .then_some(())
}

fn check(root: &Path, manifest: &Path) -> Option<usize> {
    let root = std::path::absolute(root).ok()?;
    for p in root.ancestors() {
        plain(p)?;
    }
    if !root.is_dir()
        || !plain(manifest)?.is_file()
        || manifest
            .canonicalize()
            .ok()?
            .starts_with(root.canonicalize().ok()?)
    {
        return None;
    }
    let mut rules = String::new();
    File::open(manifest)
        .ok()?
        .take(1024 * 1024 + 1)
        .read_to_string(&mut rules)
        .ok()?;
    if rules.len() > 1024 * 1024 {
        return None;
    }
    let list: Manifest = toml::from_str(&rules).ok()?;
    let count = list.file.len();
    if count == 0 {
        return None;
    }
    let mut pending = BTreeMap::new();
    for entry in list.file {
        if !allowed(&entry.path)
            || pending
                .insert(entry.path.to_ascii_lowercase(), entry)
                .is_some()
        {
            return None;
        }
    }
    let mut dirs = vec![root.clone()];
    while let Some(dir) = dirs.pop() {
        for item in fs::read_dir(dir).ok()? {
            let path = item.ok()?.path();
            let key = path
                .strip_prefix(&root)
                .ok()?
                .to_str()?
                .replace(std::path::MAIN_SEPARATOR, "/");
            if !allowed(&key) {
                return None;
            }
            let meta = plain(&path)?;
            if meta.is_dir() {
                dirs.push(path);
            } else if meta.is_file() {
                let entry = pending.remove(&key.to_ascii_lowercase())?;
                if entry.path != key {
                    return None;
                }
                check_file(&path, &entry)?;
            } else {
                return None;
            }
        }
    }
    pending.is_empty().then_some(count)
}

fn main() -> ExitCode {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    if let [root, manifest] = args.as_slice() {
        if let Some(n) = check(root, manifest) {
            println!("Approved {n} files");
            return ExitCode::SUCCESS;
        }
    }
    eprintln!("Release denied. Check the unpacked directory and the trusted TOML manifest.");
    ExitCode::FAILURE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forbidden_paths_even_if_approved() {
        for path in [
            "a/AutOtEst.ini",
            "AUTOTEST/ok.exe",
            "dpsMETER.Original.dll",
            "AtlasWorkers101.orig.dll",
            "test-launcher.exe",
            "a/../b",
            "/b",
            "x//b",
            "x.dll:extra",
            "a\\file",
            "x.",
        ] {
            assert!(!allowed(path));
        }
        assert!(allowed("bin/approved.dll"));
    }
}
