#!/usr/bin/env python3
"""Unified Agent-first CLI for DnfAutoTest (`dat`).

Zero third-party dependencies so `dat doctor`, `dat versions`, and `dat verify`
work immediately after `git clone` even before `.venv` is installed.
"""

from __future__ import annotations

import argparse
import json
import os
import secrets
import shutil
import subprocess
import sys
from pathlib import Path
from typing import Any

try:
    import tomllib  # Python 3.11+
except ModuleNotFoundError:  # pragma: no cover
    tomllib = None  # type: ignore[assignment]

ROOT = Path(__file__).resolve().parent.parent
REPRO_KIT = ROOT / "repro-kit"
if str(REPRO_KIT) not in sys.path:
    sys.path.insert(0, str(REPRO_KIT))

VERSION_MATRIX: tuple[dict[str, Any], ...] = (
    {
        "id": "s5a3",
        "game_version": "S5A3",
        "aliases": ["dnf90"],
        "game_label": "DNF 90 (Season 5 Act 3)",
        "server_repo": "Cec1c/ServerS5A3",
        "arch": "x86",
        "client_build": "24.9.12.0-x86",
        "status": "ready",
        "driver_crate": "driver-s5a3",
        "profile_path": "profiles/dnf90/s5a3-base.example.toml",
        "notes": "Silent test host with 9 core and 8 whitebox signatures. Optional gameplay bindings depend on runtime validation.",
    },
    {
        "id": "s5a9",
        "game_version": "S5A9",
        "aliases": ["dnf95"],
        "game_label": "DNF 95 (Season 5 Act 9)",
        "server_repo": "Cec1c/ServerS5A9",
        "arch": "x86",
        "client_build": "6.3.7.24-x86",
        "status": "headless-ready",
        "driver_crate": "driver-s5a9 (M1-B in progress; test-launcher --driver s5a9 ready)",
        "profile_path": "profiles/dnf95/s5a9-base.example.toml",
        "notes": "M1-A headless-ready: 20/20 calibrated ARAD.exe .text AOBs, framework s5a9 adapter, test-launcher --driver s5a9, and ServerS5A9 loopback harness ready; M1-B live driver in progress.",
    },
    {
        "id": "s9a5",
        "game_version": "S9A5",
        "aliases": [],
        "game_label": "DNF 110 (Upstream Season 9 Act 5)",
        "server_repo": "upstream",
        "arch": "x64",
        "client_build": "50.7.14.0-x64",
        "status": "upstream-compat",
        "driver_crate": "driver-s9a5",
        "profile_path": None,
        "notes": "Preserved from upstream DogDogWoW/game-client-driver & game-automation-framework.",
    },
)


def _preferred_python() -> str:
    venv_win = ROOT / ".venv" / "Scripts" / "python.exe"
    if venv_win.is_file():
        return str(venv_win)
    venv_posix = ROOT / ".venv" / "bin" / "python"
    if venv_posix.is_file():
        return str(venv_posix)
    return sys.executable


def _run_capture(cmd: list[str], timeout: int = 30) -> tuple[int, str]:
    try:
        proc = subprocess.run(
            cmd,
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            timeout=timeout,
            encoding="utf-8",
            errors="replace",
        )
        out = (proc.stdout or proc.stderr or "").strip()
        return proc.returncode, out
    except (OSError, subprocess.SubprocessError) as exc:
        return 1, str(exc)


def _find_binary(name: str) -> Path | None:
    candidates = [
        ROOT / "driver" / "target" / "release" / name,
        ROOT / "driver" / "target" / "debug" / name,
        ROOT / "driver" / "target" / "i686-pc-windows-msvc" / "release" / name,
        ROOT / "driver" / "target" / "i686-pc-windows-msvc" / "debug" / name,
        ROOT / "driver" / "target" / "x86_64-pc-windows-msvc" / "release" / name,
        ROOT / "driver" / "target" / "x86_64-pc-windows-msvc" / "debug" / name,
    ]
    for path in candidates:
        if path.is_file():
            return path
    return None


def collect_doctor(config_path: Path | None = None) -> dict[str, Any]:
    checks: list[dict[str, Any]] = []

    def add(name: str, status: str, detail: str) -> None:
        checks.append({"name": name, "status": status, "detail": detail})

    # 1. Python runtime
    py_ver = f"{sys.version_info.major}.{sys.version_info.minor}.{sys.version_info.micro}"
    if sys.version_info >= (3, 11):
        add("python", "pass", f"Python {py_ver} (>= 3.11)")
    else:
        add("python", "fail", f"Python {py_ver} < 3.11; run scripts/setup.bat")

    # 2. Framework importability (check current interpreter or repo .venv)
    py_bin = _preferred_python()
    rc_fw, fw_out = _run_capture(
        [py_bin, "-c", "import game_automation_framework; print('ok')"], timeout=15
    )
    if rc_fw == 0 and "ok" in fw_out:
        add("framework", "pass", "game_automation_framework importable")
    else:
        add("framework", "fail", "game_automation_framework not installed (run scripts/setup.bat)")

    # 3. Agent guidance & Skill files
    for key, rel in (
        ("agents_doc", "AGENTS.md"),
        ("agent_skill", "skills/dnf-autotest/SKILL.md"),
        ("hygiene_guard", "scripts/check_public_hygiene.py"),
    ):
        p = ROOT / rel
        add(key, "pass" if p.is_file() else "fail", rel if p.is_file() else f"missing {rel}")

    # 4. Version profiles (S5A3 ready, S5A9 M1-A headless-ready) & S5A9 headless harness
    for item in VERSION_MATRIX:
        prof = item["profile_path"]
        if not prof:
            continue
        p = ROOT / prof
        if p.is_file():
            add(f"profile_{item['id']}", "pass", f"{prof} ({item['status']})")
        else:
            add(f"profile_{item['id']}", "fail", f"missing {prof}")

    s5a9_harness_file = ROOT / "repro-kit" / "sandbox_sdk" / "s5a9_harness.py"
    if s5a9_harness_file.is_file():
        add("s5a9_harness", "pass", "repro-kit/sandbox_sdk/s5a9_harness.py (ServerS5A9 loopback headless harness)")
    else:
        add("s5a9_harness", "fail", "missing repro-kit/sandbox_sdk/s5a9_harness.py")

    # 5. Sandbox loopback & quiet policy + Named Pipe security baseline
    local_cfg = ROOT / "config" / "sandbox.local.toml"
    chosen = config_path if config_path is not None else (
        local_cfg if local_cfg.is_file() else ROOT / "config" / "sandbox.example.toml"
    )
    cfg_label = "custom" if config_path is not None else chosen.name
    if not chosen.is_file():
        add("sandbox_policy", "fail", f"config file not found ({cfg_label})")
    elif tomllib is None:
        add("sandbox_policy", "fail", "Python 3.11+ tomllib required")
    else:
        from sandbox_sdk import validate_sandbox

        try:
            cfg = tomllib.loads(chosen.read_text(encoding="utf-8-sig"))
            validate_sandbox(cfg)
        except (OSError, ValueError):
            add("sandbox_policy", "fail", f"invalid sandbox or non-loopback policy ({cfg_label})")
        else:
            ipc_transport = str((cfg.get("ipc") or {}).get("transport", "named-pipe"))
            add(
                "sandbox_policy",
                "pass",
                f"{cfg_label} validated (loopback-only, quiet-mode, ipc={ipc_transport}, owner-only DACL + 256-bit stdin token)",
            )

    # 6. release-guard status
    rg_src = ROOT / "driver" / "crates" / "sigscan" / "src" / "bin" / "release-guard.rs"
    rg_bin = _find_binary("release-guard.exe" if os.name == "nt" else "release-guard")
    if rg_bin is not None:
        add("release_guard", "pass", f"built ({rg_bin.relative_to(ROOT).as_posix()})")
    elif rg_src.is_file():
        add(
            "release_guard",
            "pass",
            "source ready (build via `cargo build --locked --manifest-path driver/Cargo.toml -p sigscan --bin release-guard`)",
        )
    else:
        add("release_guard", "fail", "release-guard source missing")

    # 7. Optional Rust toolchain
    if shutil.which("rustc") and shutil.which("rustup"):
        _, ver = _run_capture(["rustc", "--version"])
        rc_t, targets_raw = _run_capture(["rustup", "target", "list", "--installed"])
        targets = set(targets_raw.splitlines()) if rc_t == 0 else set()
        add("rust_toolchain", "pass", ver)
        if os.name == "nt":
            for target in ("x86_64-pc-windows-msvc", "i686-pc-windows-msvc"):
                if target in targets:
                    add(f"rust_target_{target}", "pass", "installed")
                else:
                    add(
                        f"rust_target_{target}",
                        "warn",
                        f"missing (install via `rustup target add {target}`)",
                    )
    else:
        add("rust_toolchain", "warn", "rustc/rustup not in PATH (optional unless compiling driver/)")

    failed = [c for c in checks if c["status"] == "fail"]
    warned = [c for c in checks if c["status"] == "warn"]
    return {
        "ok": len(failed) == 0,
        "tool": "dat",
        "repo": "Cec1c/DnfAutoTest",
        "checks": checks,
        "summary": {
            "passed": sum(1 for c in checks if c["status"] == "pass"),
            "warned": len(warned),
            "failed": len(failed),
        },
    }


def cmd_doctor(args: argparse.Namespace) -> int:
    report = collect_doctor(args.config)
    if args.json:
        print(json.dumps(report, ensure_ascii=False, indent=2))
    else:
        print("[repo] DnfAutoTest (dat)")
        for item in report["checks"]:
            tag = item["status"].upper()
            print(f"[{tag}] {item['name']}: {item['detail']}")
    return 0 if report["ok"] else 1


def collect_versions() -> dict[str, Any]:
    versions = []
    for item in VERSION_MATRIX:
        prof = item["profile_path"]
        entry = dict(item)
        entry["profile_exists"] = bool(prof and (ROOT / prof).is_file())
        versions.append(entry)
    return {
        "ok": True,
        "tool": "dat",
        "repo": "Cec1c/DnfAutoTest",
        "versions": versions,
    }


def cmd_versions(args: argparse.Namespace) -> int:
    data = collect_versions()
    if args.json:
        print(json.dumps(data, ensure_ascii=False, indent=2))
        return 0
    print("DnfAutoTest (dat) Version Matrix")
    print("-" * 72)
    for v in data["versions"]:
        aliases = ", ".join(v["aliases"]) if v["aliases"] else "-"
        prof = v["profile_path"] or "-"
        print(
            f"  {v['id']:<5} | {v['status']:<15} | {v['arch']:<3} | aliases: {aliases:<6} | server: {v['server_repo']}"
        )
        print(f"        profile: {prof} | {v['notes']}")
    return 0


def cmd_verify(args: argparse.Namespace) -> int:
    py_bin = _preferred_python()
    steps: list[dict[str, Any]] = []
    overall_ok = True

    def run_step(name: str, cmd: list[str], env_extra: dict[str, str] | None = None) -> bool:
        nonlocal overall_ok
        env = os.environ.copy()
        env["PYTHONUTF8"] = "1"
        if env_extra:
            env.update(env_extra)
        if not args.json:
            print(f"==> [{name}] {' '.join(cmd)}")
        proc = subprocess.run(
            cmd,
            cwd=str(ROOT),
            env=env,
            capture_output=args.json,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        ok = proc.returncode == 0
        if not ok:
            overall_ok = False
        record: dict[str, Any] = {
            "name": name,
            "ok": ok,
            "returncode": proc.returncode,
        }
        if args.json:
            tail = (proc.stdout or "") + ("\n" + proc.stderr if proc.stderr else "")
            record["output_tail"] = tail.strip().splitlines()[-15:]
        steps.append(record)
        return ok

    # 1. Public zero-leak hygiene guard
    run_step("public_hygiene", [py_bin, "scripts/check_public_hygiene.py"])

    # 2. Sub-repo hygiene & architecture checks
    run_step("framework_hygiene", [py_bin, "framework/scripts/check_repository.py"])
    run_step(
        "framework_architecture",
        [py_bin, "framework/scripts/check_repository.py", "--architecture"],
    )
    run_step("driver_hygiene", [py_bin, "driver/scripts/check_repository.py"])
    run_step(
        "driver_architecture",
        [py_bin, "driver/scripts/check_repository.py", "--architecture"],
    )

    # 3. Offline Python unit & contract tests (framework + repro-kit + dat/hygiene tests)
    pytest_targets = ["framework/tests", "repro-kit/tests"]
    if (ROOT / "scripts" / "test_dat_and_hygiene.py").is_file():
        pytest_targets.append("scripts/test_dat_and_hygiene.py")
    run_step("pytest", [py_bin, "-m", "pytest", "-q", *pytest_targets])

    # 4. Rust + release-guard verification
    if args.with_rust:
        if not shutil.which("cargo"):
            steps.append(
                {
                    "name": "rust_workspace",
                    "ok": False,
                    "returncode": 1,
                    "output_tail": ["cargo not found in PATH"],
                }
            )
            overall_ok = False
        else:
            run_step(
                "rust_sigscan_release_guard",
                [
                    "cargo",
                    "test",
                    "--locked",
                    "--manifest-path",
                    "driver/Cargo.toml",
                    "-p",
                    "sigscan",
                ],
            )
            run_step(
                "rust_workspace",
                [
                    "cargo",
                    "test",
                    "--locked",
                    "--manifest-path",
                    "driver/Cargo.toml",
                    "--workspace",
                ],
            )
    else:
        steps.append(
            {
                "name": "rust_and_release_guard",
                "ok": True,
                "status": "skipped",
                "detail": "Pass --with-rust to run cargo workspace & release-guard tests",
            }
        )

    if args.json:
        print(
            json.dumps(
                {"ok": overall_ok, "tool": "dat", "steps": steps},
                ensure_ascii=False,
                indent=2,
            )
        )
    else:
        print("==> dat verify:", "PASS" if overall_ok else "FAIL")
    return 0 if overall_ok else 1


def cmd_mcp(args: argparse.Namespace) -> int:
    py_bin = _preferred_python()
    cmd = [py_bin, "-m", "game_automation_framework.entrypoints.mcp"]
    if args.endpoint_file is not None:
        cmd.extend(["--endpoint-file", str(args.endpoint_file)])
    skill_dir = args.skill_dir if args.skill_dir is not None else (ROOT / "skills" / "dnf-autotest")
    if skill_dir.is_dir():
        cmd.extend(["--skill-dir", str(skill_dir)])
    return subprocess.call(cmd, cwd=str(ROOT))


def cmd_run(args: argparse.Namespace) -> int:
    from sandbox_sdk.provider import LoopbackSafetyError, assert_loopback_host

    if args.mock:
        if os.name == "nt":
            return subprocess.call(["cmd", "/c", str(ROOT / "scripts" / "mock_smoke.bat")], cwd=str(ROOT))
        print("dat run --mock requires Windows named-pipe host", file=sys.stderr)
        return 2

    try:
        assert_loopback_host(args.host)
    except LoopbackSafetyError as exc:
        print(f"dat run blocked: {exc} (only localhost / 127.0.0.1 / ::1 allowed)", file=sys.stderr)
        return 2

    launcher = args.launcher or _find_binary("test-launcher.exe" if os.name == "nt" else "test-launcher")
    if launcher is None and not args.dry_run:
        print(
            "dat run: test-launcher binary not found. Build it first:\n"
            "  cargo build --locked --release --target i686-pc-windows-msvc "
            "--manifest-path driver/Cargo.toml -p driver-s5a3 -p test-launcher",
            file=sys.stderr,
        )
        return 2

    launcher_cmd = [str(launcher) if launcher else "<test-launcher>", "--launch-client", "--host", args.host]
    if args.driver:
        launcher_cmd.extend(["--driver", args.driver])
    if args.client_exe:
        launcher_cmd.extend(["--client-exe", str(args.client_exe)])
    if args.profile:
        launcher_cmd.extend(["--profile", str(args.profile)])
    if args.artifact_dir:
        launcher_cmd.extend(["--artifact-dir", str(args.artifact_dir)])
    for carg in args.client_arg:
        launcher_cmd.extend(["--client-arg", carg])
    if args.extra:
        extra = args.extra[1:] if args.extra and args.extra[0] == "--" else args.extra
        launcher_cmd.extend(extra)

    if args.dry_run:
        payload = {
            "ok": True,
            "dry_run": True,
            "driver": args.driver,
            "host": args.host,
            "token_source": "ephemeral-256bit-stdin",
            # Native client arguments can contain account names and login digests.
            "command": [
                "<redacted>" if i and launcher_cmd[i - 1] == "--client-arg" else arg
                for i, arg in enumerate(launcher_cmd)
            ],
        }
        print(json.dumps(payload, ensure_ascii=False, indent=2))
        return 0

    if not args.client_exe:
        print("dat run: --client-exe is required (or pass --mock / --dry-run)", file=sys.stderr)
        return 2

    token = secrets.token_hex(32)
    proc = subprocess.Popen(
        launcher_cmd,
        cwd=str(ROOT),
        stdin=subprocess.PIPE,
        text=True,
    )
    assert proc.stdin is not None
    proc.stdin.write(token + "\n")
    proc.stdin.flush()
    try:
        return proc.wait()
    except KeyboardInterrupt:
        proc.stdin.close()
        return proc.wait()


def cmd_repro(args: argparse.Namespace) -> int:
    sys.path.insert(0, str(ROOT / "framework" / "src"))
    try:
        from runner.engine import command
        return command(args)
    except ModuleNotFoundError as exc:
        print("Repro dependency missing:", exc.name, file=sys.stderr)
    except Exception as exc:
        print("Invalid repro configuration or run failure:", type(exc).__name__, file=sys.stderr)
    return 2


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="dat",
        description="DnfAutoTest (dat) - Agent-first DNF local automation CLI",
    )
    sub = parser.add_subparsers(dest="command", required=True)

    p_doc = sub.add_parser("doctor", help="Check toolchain, profiles, security policy, and release-guard")
    p_doc.add_argument("--json", action="store_true", help="Output structured JSON for AI agents")
    p_doc.add_argument("--config", type=Path, default=None, help="Optional sandbox TOML file to validate")
    p_doc.set_defaults(func=cmd_doctor)

    p_ver = sub.add_parser("versions", help="Show supported DNF version compatibility matrix")
    p_ver.add_argument("--json", action="store_true", help="Output structured JSON for AI agents")
    p_ver.set_defaults(func=cmd_versions)

    p_verify = sub.add_parser("verify", help="Run hygiene guard, offline tests, and optional Rust/release-guard suite")
    p_verify.add_argument("--with-rust", action="store_true", help="Also run cargo workspace & release-guard tests")
    p_verify.add_argument("--json", action="store_true", help="Output structured JSON summary")
    p_verify.set_defaults(func=cmd_verify)

    p_mcp = sub.add_parser("mcp", help="Start the DnfAutoTest MCP server with repo defaults")
    p_mcp.add_argument("--endpoint-file", type=Path, default=None, help="Optional runtime endpoint description file")
    p_mcp.add_argument("--skill-dir", type=Path, default=None, help="Override skill directory (defaults to skills/dnf-autotest)")
    p_mcp.set_defaults(func=cmd_mcp)

    p_run = sub.add_parser("run", help="Launch silent isolated client or mock smoke via loopback-checked wrapper")
    p_run.add_argument("--mock", action="store_true", help="Run the zero-client authenticated mock smoke suite")
    p_run.add_argument("--dry-run", action="store_true", help="Validate loopback policy and print sanitized launch plan")
    p_run.add_argument("--launcher", type=Path, default=None, help="Path to test-launcher executable")
    p_run.add_argument("--driver", choices=("s5a3", "s5a9"), default="s5a3", help="Target driver profile (default: s5a3)")
    p_run.add_argument("--host", default="127.0.0.1", help="Loopback host (default: 127.0.0.1)")
    p_run.add_argument("--client-exe", type=Path, default=None, help="Isolated test client executable")
    p_run.add_argument("--profile", type=Path, default=None, help="Offset/AOB signature profile TOML")
    p_run.add_argument("--artifact-dir", type=Path, default=None, help="Optional capture/artifact output directory")
    p_run.add_argument("--client-arg", action="append", default=[], help="Repeatable client launch argument")
    p_run.add_argument("extra", nargs=argparse.REMAINDER, help="Extra arguments forwarded to test-launcher")
    p_run.set_defaults(func=cmd_run)

    repro = sub.add_parser("repro", help="Run an isolated local YAML scenario")
    repro.add_argument("spec", type=Path)
    repro.add_argument("--sandbox-config", type=Path, required=True)
    repro.add_argument("--provider", help="Trusted local module:Class supplied by the operator")
    repro.add_argument("--output", type=Path)
    repro.add_argument("--server", type=Path)
    repro.add_argument("--pvf", type=Path)
    repro.add_argument("--check", action="store_true", help="Validate only, without loading a provider")
    repro.set_defaults(func=cmd_repro)
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    return int(args.func(args))


if __name__ == "__main__":
    raise SystemExit(main())
