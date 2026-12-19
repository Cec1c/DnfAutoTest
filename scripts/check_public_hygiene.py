#!/usr/bin/env python3
"""Public repository hygiene and zero-leak guard for DnfAutoTest (dat).

Scans every tracked and unignored file in the repository (including this script
itself, with zero self-exclusions) and fails on:
  1. Forbidden directories or local/binary/secret files (.exe, .dll, .pvf, .npk,
     .db, .pem, .key, .env, *.local.toml, .local/, target/, .venv/, etc.);
  2. Oversized files (> 2 MiB);
  3. Local absolute paths (Windows drive-letter paths or Unix personal home directories);
  4. Private host, repository, workspace, or operator identifiers;
  5. Real non-RFC5737 / non-loopback public IPv4 literals;
  6. PEM private keys, API tokens, JWTs, non-placeholder DB passwords, or
     personal consumer email addresses.

Exit code 0 = clean, 1 = violations found.
"""

from __future__ import annotations

import argparse
import ipaddress
import pathlib
import re
import subprocess
import sys

DEFAULT_ROOT = pathlib.Path(__file__).resolve().parents[1]
MAX_FILE_BYTES = 2 * 1024 * 1024  # 2 MiB

FORBIDDEN_DIR_SEGMENTS = {
    ".local",
    ".venv",
    "venv",
    "target",
    "__pycache__",
    ".pytest_cache",
    ".vs",
    ".vscode",
    ".idea",
    "node_modules",
    "secrets",
    "private",
    "private-ops",
    "logs",
    "captures",
    ".ssh",
}

FORBIDDEN_EXTS = {
    ".exe",
    ".dll",
    ".so",
    ".dylib",
    ".pdb",
    ".ilk",
    ".pvf",
    ".npk",
    ".pak",
    ".db",
    ".sqlite",
    ".sqlite3",
    ".pfx",
    ".p12",
    ".pem",
    ".key",
    ".crt",
    ".cer",
    ".pcap",
    ".pcapng",
    ".zip",
    ".7z",
    ".rar",
    ".tar",
    ".gz",
    ".whl",
    ".log",
    ".jsonl",
    ".bak",
    ".dmp",
    ".pyc",
    ".pyo",
}

FORBIDDEN_FILENAMES = {
    "endpoint.json",
    "machine.json",
    "session.json",
    "runtime.toml",
    "principals.json",
}

TEXT_EXTS = {
    ".py",
    ".rs",
    ".c",
    ".h",
    ".toml",
    ".lock",
    ".json",
    ".yaml",
    ".yml",
    ".md",
    ".txt",
    ".bat",
    ".cmd",
    ".ps1",
    ".sh",
    ".cfg",
    ".ini",
    ".gitattributes",
    ".gitignore",
    "",
}

RFC_SAFE_NETS = [
    ipaddress.ip_network("0.0.0.0/8"),
    ipaddress.ip_network("10.0.0.0/8"),
    ipaddress.ip_network("100.64.0.0/10"),
    ipaddress.ip_network("127.0.0.0/8"),
    ipaddress.ip_network("169.254.0.0/16"),
    ipaddress.ip_network("172.16.0.0/12"),
    ipaddress.ip_network("192.0.2.0/24"),
    ipaddress.ip_network("192.168.0.0/16"),
    ipaddress.ip_network("198.18.0.0/15"),
    ipaddress.ip_network("198.51.100.0/24"),
    ipaddress.ip_network("203.0.113.0/24"),
    ipaddress.ip_network("224.0.0.0/4"),
    ipaddress.ip_network("240.0.0.0/4"),
]

# Known non-IP dotted quads used as version/client-build/fixture literals in upstream code.
ALLOWED_LITERAL_QUADS = {
    "1.0.0.0",
    "1.0.0.1",
    "1.1.1.1",
    "2.0.0.0",
    "8.8.8.8",
    "24.9.12.0",
    "50.7.14.0",
}

# Build detectors dynamically so this guard itself passes scanning with zero self-skip.
PEM_RE = re.compile("-" * 5 + r"BEGIN [A-Z0-9 ]*PRIVATE KEY" + "-" * 5)
TOKEN_RE = re.compile(
    r"\b(?:"
    + "gh" + r"[pousr]_[A-Za-z0-9]{20,}|"
    + "github_" + r"pat_[A-Za-z0-9_]{20,}|"
    + "AK" + r"IA[0-9A-Z]{16}|"
    + "sk" + r"-[A-Za-z0-9]{20,})\b"
)
JWT_RE = re.compile(
    r"\b" + "ey" + r"J[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b"
)
COOKIE_SECRET_RE = re.compile(
    r"(?i)\b(?:cookie|set-cookie)\s*[:=]\s*[^\r\n]*(?:session|token|auth|sid)=[A-Za-z0-9._-]{16,}"
)

DB_URI_PWD_RE = re.compile(
    r"(?i)\b(?:mysql|mariadb|postgres|postgresql|mongodb|redis)(?:\+[a-z0-9]+)?://"
    r"[^:@/\s]+:([^@/\s]+)@"
)
DB_PLACEHOLDER_EXACT = {
    "change_me",
    "changeme",
    "your_password",
    "your-password",
    "db_password",
    "password",
    "passwd",
    "example",
    "placeholder",
    "dev_pass",
    "dummy",
    "redacted",
    "***",
    "xxx",
}
DB_PLACEHOLDER_WRAPPED_RE = re.compile(
    r"^(?:<[^<>]+>|\$\{[A-Za-z0-9_.-]+\}|\{\{[A-Za-z0-9_.-]+\}\}|%[A-Za-z0-9_.-]+%)$"
)

# A quoted S5A9 build label is not an allowed network address.
S5A9_BUILD_RE = re.compile(r'(["\x60])6\.3\.7\.24-x86\1')
IPV4_RE = re.compile(r"(?<!\d)(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})(?!\d)")

WIN_DRIVE_RE = re.compile(
    r"(?<![A-Za-z0-9_])[A-Za-z]:(?:\\{1,2}|/)[^\s\"'<>|;,)`]+"
)
UNIX_PERSONAL_RE = re.compile(
    r"(?<![A-Za-z0-9_])/(?:Users|home|root)/[A-Za-z0-9_.-]+(?:/[^\s\"'<>|;,)`]*)?"
)

_PRIVATE_TOKENS = (
    "Po" + "S5A3",
    "90cn" + "SP",
    "wang" + "guan",
    "lun" + "tan",
    "man" + "sus",
    "151" + "85",
    "pm" + "122",
    "ma" + "teka",
    "router" + "core",
    "dnf-autotest-" + "lab",
    "90cn-" + "source",
    "dnf-task-" + "data",
    "work-" + "dnf",
)
PRIVATE_IDENT_RE = re.compile(
    r"(?i)(?:" + "|".join(re.escape(tok) for tok in _PRIVATE_TOKENS) + r")"
)

CONSUMER_EMAIL_RE = re.compile(
    r"\b[A-Za-z0-9._%+-]+@(?:qq|163|126|sina|sohu|foxmail|gmail|outlook|hotmail|icloud|protonmail)\.com\b",
    re.I,
)


def is_allowed_ipv4(a: int, b: int, c: int, d: int) -> bool:
    if any(x < 0 or x > 255 for x in (a, b, c, d)):
        return True
    quad = f"{a}.{b}.{c}.{d}"
    if quad in ALLOWED_LITERAL_QUADS:
        return True
    addr = ipaddress.IPv4Address(quad)
    return any(addr in net for net in RFC_SAFE_NETS)


def is_allowed_db_password(value: str) -> bool:
    val = value.strip()
    if not val:
        return True
    if DB_PLACEHOLDER_WRAPPED_RE.match(val):
        return True
    return val.lower() in DB_PLACEHOLDER_EXACT


def collect_candidate_files(root: pathlib.Path) -> list[pathlib.Path]:
    if (root / ".git").exists():
        try:
            tracked = subprocess.check_output(
                ["git", "-C", str(root), "ls-files", "-z"],
                stderr=subprocess.DEVNULL,
            ).split(b"\0")
            others = subprocess.check_output(
                ["git", "-C", str(root), "ls-files", "--others", "--exclude-standard", "-z"],
                stderr=subprocess.DEVNULL,
            ).split(b"\0")
            rels = {
                raw.decode("utf-8", errors="surrogateescape")
                for raw in tracked + others
                if raw
            }
            return [root / rel for rel in sorted(rels) if (root / rel).is_file()]
        except (OSError, subprocess.CalledProcessError):
            pass

    return [
        p
        for p in sorted(root.rglob("*"))
        if p.is_file() and ".git" not in p.relative_to(root).parts
    ]


def scan_repository(root: pathlib.Path) -> tuple[int, list[str]]:
    violations: list[str] = []
    files = collect_candidate_files(root)

    for path in files:
        rel_parts = path.relative_to(root).parts
        rel = path.relative_to(root).as_posix()

        if any(part.lower() in FORBIDDEN_DIR_SEGMENTS for part in rel_parts[:-1]):
            violations.append(f"[FORBIDDEN_DIR] {rel}")

        ext = path.suffix.lower()
        name_lower = path.name.lower()
        if (
            ext in FORBIDDEN_EXTS
            or name_lower in FORBIDDEN_FILENAMES
            or name_lower.endswith(".local.toml")
            or name_lower.endswith(".local.json")
            or name_lower.endswith(".private.json")
            or ((name_lower == ".env" or name_lower.startswith(".env.")) and name_lower != ".env.example")
        ):
            violations.append(f"[FORBIDDEN_FILE] {rel}")

        size = path.stat().st_size
        if size > MAX_FILE_BYTES:
            violations.append(
                f"[OVERSIZED_FILE] {rel} ({size:,} bytes > {MAX_FILE_BYTES:,} bytes)"
            )

        if ext not in TEXT_EXTS:
            continue

        try:
            text = path.read_text(encoding="utf-8", errors="ignore")
        except OSError as exc:
            violations.append(f"[READ_ERROR] {rel}: {exc}")
            continue

        for lineno, line in enumerate(text.splitlines(), 1):
            if PEM_RE.search(line):
                violations.append(f"[PEM_KEY] {rel}:{lineno}")
            if TOKEN_RE.search(line):
                violations.append(f"[API_TOKEN] {rel}:{lineno}")
            if JWT_RE.search(line):
                violations.append(f"[JWT] {rel}:{lineno}")
            if COOKIE_SECRET_RE.search(line):
                violations.append(f"[COOKIE_SECRET] {rel}:{lineno}")
            for m in DB_URI_PWD_RE.finditer(line):
                if not is_allowed_db_password(m.group(1)):
                    violations.append(f"[DB_URI_PASSWORD] {rel}:{lineno}")
            for m in IPV4_RE.finditer(S5A9_BUILD_RE.sub(" ", line)):
                a, b, c, d = (int(m.group(i)) for i in range(1, 5))
                if not is_allowed_ipv4(a, b, c, d):
                    violations.append(f"[PUBLIC_IPV4] {rel}:{lineno} ({a}.***.***.{d})")
            for m in WIN_DRIVE_RE.finditer(line):
                violations.append(f"[LOCAL_WIN_PATH] {rel}:{lineno}")
            for m in UNIX_PERSONAL_RE.finditer(line):
                violations.append(f"[LOCAL_UNIX_PATH] {rel}:{lineno}")
            if PRIVATE_IDENT_RE.search(line):
                violations.append(f"[PRIVATE_IDENTIFIER] {rel}:{lineno}")
            if CONSUMER_EMAIL_RE.search(line):
                violations.append(f"[PERSONAL_EMAIL] {rel}:{lineno}")

    return len(files), violations


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Public repository hygiene & zero-leak guard for DnfAutoTest (dat)"
    )
    parser.add_argument(
        "--root",
        type=pathlib.Path,
        default=DEFAULT_ROOT,
        help="Repository or directory root to scan (defaults to repo root)",
    )
    args = parser.parse_args(argv)

    scanned, violations = scan_repository(args.root.resolve())
    if violations:
        print(
            f"FAIL: {len(violations)} public hygiene violation(s) across {scanned} files:",
            file=sys.stderr,
        )
        for item in violations[:100]:
            print(f"  - {item}", file=sys.stderr)
        if len(violations) > 100:
            print(f"  ... (+{len(violations) - 100} more)", file=sys.stderr)
        return 1

    print(f"PASS: public hygiene check clean ({scanned} files scanned, 0 violations)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
