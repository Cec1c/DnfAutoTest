"""Unit tests for the unified `dat` CLI and `check_public_hygiene.py` zero-leak guard."""

from __future__ import annotations

import importlib.util
import json
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]


def _load_script(name: str):
    path = ROOT / "scripts" / f"{name}.py"
    spec = importlib.util.spec_from_file_location(f"dat_script_{name}", path)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def test_dat_doctor_json_passes():
    proc = subprocess.run(
        [sys.executable, str(ROOT / "scripts" / "dat.py"), "doctor", "--json"],
        cwd=str(ROOT),
        capture_output=True,
        text=True,
        check=False,
    )
    assert proc.returncode == 0, proc.stdout + proc.stderr
    data = json.loads(proc.stdout)
    assert data["ok"] is True
    assert data["tool"] == "dat"
    assert data["repo"] == "Cec1c/DnfAutoTest"
    names = {c["name"] for c in data["checks"]}
    assert {
        "python",
        "framework",
        "agents_doc",
        "agent_skill",
        "profile_s5a3",
        "profile_s5a9",
        "s5a9_harness",
        "sandbox_policy",
        "release_guard",
    } <= names


def test_dat_versions_json_lists_s5a3_and_s5a9():
    proc = subprocess.run(
        [sys.executable, str(ROOT / "scripts" / "dat.py"), "versions", "--json"],
        cwd=str(ROOT),
        capture_output=True,
        text=True,
        check=False,
    )
    assert proc.returncode == 0, proc.stdout + proc.stderr
    data = json.loads(proc.stdout)
    assert data["ok"] is True
    by_id = {item["id"]: item for item in data["versions"]}
    assert by_id["s5a3"]["status"] == "ready"
    assert by_id["s5a3"]["profile_exists"] is True
    assert by_id["s5a9"]["status"] == "headless-ready"
    assert by_id["s5a9"]["client_build"] == "6.3.7.24-x86"
    assert by_id["s5a9"]["profile_exists"] is True


def test_dat_run_dry_run_enforces_loopback():
    ok_proc = subprocess.run(
        [
            sys.executable,
            str(ROOT / "scripts" / "dat.py"),
            "run",
            "--dry-run",
            "--host",
            "127.0.0.1",
            "--profile",
            "profiles/dnf90/s5a3-base.example.toml",
        ],
        cwd=str(ROOT),
        capture_output=True,
        text=True,
        check=False,
    )
    assert ok_proc.returncode == 0, ok_proc.stderr
    payload = json.loads(ok_proc.stdout)
    assert payload["dry_run"] is True
    assert payload["driver"] == "s5a3"
    assert payload["token_source"] == "ephemeral-256bit-stdin"

    s5a9_proc = subprocess.run(
        [
            sys.executable,
            str(ROOT / "scripts" / "dat.py"),
            "run",
            "--dry-run",
            "--driver",
            "s5a9",
            "--host",
            "127.0.0.1",
            "--profile",
            "profiles/dnf95/s5a9-base.example.toml",
            "--client-arg",
            "99?127.0.0.1?23100?tester?e10adc3949ba59abbe56e057f20f883e?1?0?0?0?0?0?2?0?0?0?0",
        ],
        cwd=str(ROOT),
        capture_output=True,
        text=True,
        check=False,
    )
    assert s5a9_proc.returncode == 0, s5a9_proc.stderr
    s5a9_payload = json.loads(s5a9_proc.stdout)
    assert s5a9_payload["driver"] == "s5a9"
    assert "--driver" in s5a9_payload["command"] and "s5a9" in s5a9_payload["command"]
    assert "tester" not in s5a9_proc.stdout and "e10adc39" not in s5a9_proc.stdout

    bad_proc = subprocess.run(
        [
            sys.executable,
            str(ROOT / "scripts" / "dat.py"),
            "run",
            "--dry-run",
            "--host",
            "203.0.113.10",
        ],
        cwd=str(ROOT),
        capture_output=True,
        text=True,
        check=False,
    )
    assert bad_proc.returncode == 2
    assert "loopback" in bad_proc.stderr.lower()


def test_s5a9_build_is_not_a_network_allowlist(tmp_path: pathlib.Path):
    guard = _load_script("check_public_hygiene")
    quad = ".".join(("6", "3", "7", "24"))
    (tmp_path / "sample.md").write_text(
        f'client_build = "{quad}-x86"\nUse `{quad}-x86`.\nhttp://{quad}:8080\nhost="{quad}"\n',
        encoding="utf-8",
    )
    _, violations = guard.scan_repository(tmp_path)
    assert [item.split(" (")[0] for item in violations] == [
        "[PUBLIC_IPV4] sample.md:3", "[PUBLIC_IPV4] sample.md:4"
    ]


def test_hygiene_guard_catches_leaks_and_passes_clean_fixture(tmp_path: pathlib.Path):
    guard = _load_script("check_public_hygiene")

    clean = tmp_path / "clean"
    clean.mkdir()
    (clean / "README.md").write_text(
        "# Clean\nUse `<DNF_CLIENT_DIR>` and loopback `127.0.0.1` or RFC5737 `192.0.2.10`.\n",
        encoding="utf-8",
    )
    scanned, violations = guard.scan_repository(clean)
    assert scanned == 1 and violations == []

    dirty = tmp_path / "dirty"
    dirty.mkdir()
    (dirty / "sample.exe").write_bytes(b"MZ")
    (dirty / "leak.md").write_text(
        "\n".join(
            [
                "path=" + "C" + ":\\" + "Us" + "ers\\alice\\secret.txt",
                "unix=" + "/Us" + "ers/alice/proj",
                "ip=" + ".".join(("45", "67", "89", "10")),
                "tok=" + "gh" + "p_" + "A" * 24,
                "mail=" + "someone" + "@" + "qq" + ".com",
                "priv=" + "Po" + "S5A3",
            ]
        )
        + "\n",
        encoding="utf-8",
    )
    _, dirty_violations = guard.scan_repository(dirty)
    joined = "\n".join(dirty_violations)
    for tag in (
        "[FORBIDDEN_FILE]",
        "[LOCAL_WIN_PATH]",
        "[LOCAL_UNIX_PATH]",
        "[PUBLIC_IPV4]",
        "[API_TOKEN]",
        "[PERSONAL_EMAIL]",
        "[PRIVATE_IDENTIFIER]",
    ):
        assert tag in joined, f"Expected {tag} in {dirty_violations}"
