"""Isolated loopback headless lifecycle harness & SandboxProvider for Cec1c/ServerS5A9.

Zero third-party dependencies (Python 3.11+ stdlib only) and zero hardcoded local paths.
Pass paths via `S5A9HarnessConfig`, environment variables (`DAT_S5A9_*` / `S5A9_*`),
or a gitignored local TOML file.
"""

from __future__ import annotations

import hashlib
import http.client
import json
import os
import re
import shutil
import socket
import sqlite3
import subprocess
import tempfile
import time
import uuid
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Mapping
from urllib.parse import urlencode

try:
    import tomllib  # Python 3.11+
except ModuleNotFoundError:  # pragma: no cover
    tomllib = None  # type: ignore[assignment]

from .provider import (
    FixtureReceipt,
    LoopbackSafetyError,
    assert_loopback_host,
    assert_loopback_url,
)

ACCOUNT_RE = re.compile(r"^[A-Za-z0-9_-]{1,30}\Z")
CREATE_NO_WINDOW = getattr(subprocess, "CREATE_NO_WINDOW", 0)
DEFAULT_CHANNEL_SERVER_ID = 2


class S5A9HarnessError(RuntimeError):
    """Raised when an isolated ServerS5A9 lifecycle or query step fails."""


@dataclass(frozen=True)
class S5A9PortPlan:
    channel_port: int
    game_port: int
    gm_port: int
    gm_web_port: int
    recharge_web_port: int
    packet_http_port: int


@dataclass(frozen=True)
class S5A9ReadyInfo:
    channel_port: int
    game_port: int
    native_port: int
    gm_port: int
    gm_web_port: int
    recharge_web_port: int
    packet_http_port: int
    pid: int
    server_version: str = ""
    commit: str = ""
    save_version: int = 0
    advertised_address: str = "127.0.0.1"
    listen_address: str = "127.0.0.1"
    raw: dict[str, Any] = field(default_factory=dict)

    @classmethod
    def from_ready_json(cls, payload: Mapping[str, Any]) -> "S5A9ReadyInfo":
        return cls(
            channel_port=int(payload["ChannelPort"]),
            game_port=int(payload["GamePort"]),
            native_port=int(payload.get("NativePort", 0)),
            gm_port=int(payload.get("GmPort", 0)),
            gm_web_port=int(payload.get("GmWebPort", 0)),
            recharge_web_port=int(payload.get("RechargeWebPort", 0)),
            packet_http_port=int(payload.get("PacketHttpPort", 0)),
            pid=int(payload["Pid"]),
            server_version=str(payload.get("ServerVersion", "")),
            commit=str(payload.get("Commit", "")),
            save_version=int(payload.get("SaveVersion", 0)),
            advertised_address=str(payload.get("AdvertisedAddress", "127.0.0.1")),
            listen_address=str(payload.get("ListenAddress", "127.0.0.1")),
            raw=dict(payload),
        )


def resolve_server_dll(server_root: Path) -> Path:
    """Resolve compiled DfoServer.dll from a ServerS5A9 checkout or direct DLL path."""
    if server_root.is_file() and server_root.suffix.lower() == ".dll":
        return server_root
    candidates = (
        server_root / "Server" / "DfoServer" / "bin" / "Release" / "net10.0" / "DfoServer.dll",
        server_root / "Server" / "DfoServer" / "bin" / "Debug" / "net10.0" / "DfoServer.dll",
        server_root / "DfoServer.dll",
    )
    for cand in candidates:
        if cand.is_file():
            return cand
    return candidates[0]


def resolve_resources_dir(server_root: Path | None, server_dll: Path) -> Path:
    """Resolve ServerS5A9 Resources directory containing channel.txt."""
    if server_root is not None:
        candidate = server_root / "Server" / "DfoServer" / "Resources"
        if candidate.is_dir():
            return candidate
    for parent in server_dll.parents:
        candidate = parent / "Resources"
        if candidate.is_dir():
            return candidate
    return server_dll.parent / "Resources"


@dataclass(frozen=True)
class S5A9HarnessConfig:
    """Loopback-only launch configuration for an isolated ServerS5A9 test instance."""

    server_dll: Path
    pvf_path: Path
    resources_dir: Path
    dotnet_bin: str = "dotnet"
    host: str = "127.0.0.1"
    storage_provider: str = "Sqlite"
    work_root: Path | None = None
    auto_register: bool = True
    file_logs: bool = True
    packet_capture: bool = True
    party_relay: bool = False
    pc_room: bool = False
    ready_timeout_sec: float = 45.0
    stop_timeout_sec: float = 15.0
    keep_artifacts_on_error: bool = True

    def validate(self) -> None:
        assert_loopback_host(self.host)
        if self.host.lower() not in {"127.0.0.1", "localhost"}:
            raise LoopbackSafetyError("ServerS5A9 requires an IPv4 loopback host (127.0.0.1)")
        # A MariaDb connection inherited by the server can point outside the sandbox.
        if self.storage_provider != "Sqlite":
            raise LoopbackSafetyError("The isolated S5A9 harness requires Sqlite")
        if self.ready_timeout_sec <= 0 or self.stop_timeout_sec <= 0:
            raise ValueError("Timeouts must be positive")
        if not self.dotnet_bin.strip():
            raise ValueError("dotnet_bin must not be empty")

    @classmethod
    def from_server_root(
        cls,
        server_root: str | Path,
        pvf_path: str | Path,
        *,
        resources_dir: str | Path | None = None,
        **kwargs: Any,
    ) -> "S5A9HarnessConfig":
        root = Path(server_root)
        dll = resolve_server_dll(root)
        res = Path(resources_dir) if resources_dir is not None else resolve_resources_dir(root, dll)
        cfg = cls(server_dll=dll, pvf_path=Path(pvf_path), resources_dir=res, **kwargs)
        cfg.validate()
        return cfg

    @classmethod
    def from_env(cls, env: Mapping[str, str] | None = None) -> "S5A9HarnessConfig":
        source = os.environ if env is None else env
        dll_raw = source.get("DAT_S5A9_SERVER_DLL", "").strip()
        root_raw = (
            source.get("DAT_S5A9_SERVER_ROOT", "").strip()
            or source.get("S5A9_SERVER_ROOT", "").strip()
        )
        pvf_raw = (
            source.get("DAT_S5A9_PVF_PATH", "").strip()
            or source.get("S5A9_PVF_PATH", "").strip()
        )
        if not pvf_raw:
            raise ValueError("Missing DAT_S5A9_PVF_PATH (or S5A9_PVF_PATH)")
        if dll_raw:
            dll = Path(dll_raw)
            root_path = Path(root_raw) if root_raw else None
        elif root_raw:
            root_path = Path(root_raw)
            dll = resolve_server_dll(root_path)
        else:
            raise ValueError("Missing DAT_S5A9_SERVER_ROOT (or DAT_S5A9_SERVER_DLL)")
        res_raw = source.get("DAT_S5A9_RESOURCES_DIR", "").strip()
        res = Path(res_raw) if res_raw else resolve_resources_dir(root_path, dll)
        work_raw = source.get("DAT_S5A9_WORK_ROOT", "").strip()
        cfg = cls(
            server_dll=dll,
            pvf_path=Path(pvf_raw),
            resources_dir=res,
            dotnet_bin=source.get("S5A9_DOTNET", "").strip() or "dotnet",
            host=source.get("DAT_S5A9_HOST", "").strip() or "127.0.0.1",
            storage_provider=source.get("DAT_S5A9_STORAGE_PROVIDER", "").strip() or "Sqlite",
            work_root=Path(work_raw) if work_raw else None,
        )
        cfg.validate()
        return cfg

    @classmethod
    def from_toml(cls, path: str | Path) -> "S5A9HarnessConfig":
        if tomllib is None:  # pragma: no cover
            raise RuntimeError("Python 3.11+ tomllib is required")
        data = tomllib.loads(Path(path).read_text(encoding="utf-8-sig"))
        section = data.get("s5a9", data)
        if not isinstance(section, dict):
            raise ValueError("Expected [s5a9] table in configuration")
        if "server_dll" in section:
            dll = Path(section["server_dll"])
            root_path = Path(section["server_root"]) if "server_root" in section else None
        elif "server_root" in section:
            root_path = Path(section["server_root"])
            dll = resolve_server_dll(root_path)
        else:
            raise ValueError("Configuration must define server_root or server_dll")
        if "pvf_path" not in section:
            raise ValueError("Configuration must define pvf_path")
        res = (
            Path(section["resources_dir"])
            if "resources_dir" in section
            else resolve_resources_dir(root_path, dll)
        )
        cfg = cls(
            server_dll=dll,
            pvf_path=Path(section["pvf_path"]),
            resources_dir=res,
            dotnet_bin=str(section.get("dotnet_bin", "dotnet")),
            host=str(section.get("host", "127.0.0.1")),
            storage_provider=str(section.get("storage_provider", "Sqlite")),
            work_root=Path(section["work_root"]) if section.get("work_root") else None,
            auto_register=bool(section.get("auto_register", True)),
            file_logs=bool(section.get("file_logs", True)),
            packet_capture=bool(section.get("packet_capture", True)),
            party_relay=bool(section.get("party_relay", False)),
            pc_room=bool(section.get("pc_room", False)),
            ready_timeout_sec=float(section.get("ready_timeout_sec", 45.0)),
            stop_timeout_sec=float(section.get("stop_timeout_sec", 15.0)),
        )
        cfg.validate()
        return cfg


def allocate_loopback_ports(host: str = "127.0.0.1") -> S5A9PortPlan:
    """Reserve 6 distinct ephemeral TCP ports on loopback simultaneously."""
    assert_loopback_host(host)
    bind_ip = "127.0.0.1" if host.lower() == "localhost" else host
    sockets: list[socket.socket] = []
    try:
        for _ in range(6):
            sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
            sock.bind((bind_ip, 0))
            sock.listen(1)
            sockets.append(sock)
        ports = [int(sock.getsockname()[1]) for sock in sockets]
    finally:
        for sock in sockets:
            try:
                sock.close()
            except OSError:
                pass
    return S5A9PortPlan(
        channel_port=ports[0],
        game_port=ports[1],
        gm_port=ports[2],
        gm_web_port=ports[3],
        recharge_web_port=ports[4],
        packet_http_port=ports[5],
    )


def build_client_launch_arg(
    account: str,
    password: str,
    host: str,
    channel_port: int,
    *,
    channel_server_id: int = DEFAULT_CHANNEL_SERVER_ID,
) -> str:
    """Build ARAD.exe native launch argument string with strict loopback enforcement."""
    assert_loopback_host(host)
    norm_host = "127.0.0.1" if host.lower() == "localhost" else host
    if not ACCOUNT_RE.match(account):
        raise ValueError("Account must be 1..30 ASCII letters, digits, '_' or '-'")
    if not (1 <= len(password) <= 64):
        raise ValueError("Password length must be 1..64")
    if not (1024 <= channel_port <= 65535):
        raise ValueError("channel_port must be 1024..65535")
    if not (1 <= channel_server_id <= 255):
        raise ValueError("channel_server_id must be 1..255")
    digest = hashlib.md5(password.encode("utf-8")).hexdigest().lower()
    return f"99?{norm_host}?{channel_port}?{account.lower()}?{digest}?1?0?0?0?0?0?{channel_server_id}?0?0?0?0"


def build_launch_command(
    config: S5A9HarnessConfig,
    ports: S5A9PortPlan,
    data_dir: Path,
    log_dir: Path,
    packet_dir: Path,
) -> list[str]:
    """Construct the exact loopback-only `dotnet DfoServer.dll` invocation."""
    config.validate()
    listen_ip = "127.0.0.1" if config.host.lower() == "localhost" else config.host
    cmd = [
        config.dotnet_bin,
        str(config.server_dll),
        "--server-ip",
        listen_ip,
        "--listen-ip",
        listen_ip,
        "--channel-port",
        str(ports.channel_port),
        "--game-port",
        str(ports.game_port),
        "--native-port",
        "0",
        "--channel-entry-port-base",
        "0",
        "--gm-port",
        str(ports.gm_port),
        "--gm-web-port",
        str(ports.gm_web_port),
        "--recharge-web-port",
        str(ports.recharge_web_port),
        "--packet-http-port",
        str(ports.packet_http_port),
        "--party-relay",
        "On" if config.party_relay else "Off",
        "--storage-provider",
        config.storage_provider,
        "--data-dir",
        str(data_dir),
        "--log-dir",
        str(log_dir),
        "--file-logs",
        "On" if config.file_logs else "Off",
        "--pvf-path",
        str(config.pvf_path),
        "--resources-dir",
        str(config.resources_dir),
        "--auto-register",
        "On" if config.auto_register else "Off",
        "--pc-room",
        "On" if config.pc_room else "Off",
    ]
    if config.packet_capture:
        cmd.extend(["--packet-capture", str(packet_dir)])
    return cmd


class S5A9LoopbackHarness:
    """Manages an isolated ServerS5A9 loopback process from start to graceful cleanup."""

    def __init__(self, config: S5A9HarnessConfig) -> None:
        config.validate()
        self.config = config
        self._temp_dir: Path | None = None
        self.work_dir: Path | None = None
        self.data_dir: Path | None = None
        self.log_dir: Path | None = None
        self.packet_dir: Path | None = None
        self.ports: S5A9PortPlan | None = None
        self.ready: S5A9ReadyInfo | None = None
        self._proc: subprocess.Popen[str] | None = None
        self._stdout_handle: Any = None
        self._stderr_handle: Any = None

    def __enter__(self) -> "S5A9LoopbackHarness":
        self.start()
        return self

    def __exit__(self, exc_type: Any, exc: Any, tb: Any) -> None:
        keep = exc_type is not None and self.config.keep_artifacts_on_error
        self.stop(cleanup_dir=not keep)

    def _ensure_dirs(self) -> tuple[Path, Path, Path]:
        if self.work_dir is None:
            if self.config.work_root is not None:
                self.work_dir = self.config.work_root
                self.work_dir.mkdir(parents=True, exist_ok=True)
            else:
                self._temp_dir = Path(tempfile.mkdtemp(prefix="dat-s5a9-"))
                self.work_dir = self._temp_dir
        self.data_dir = self.work_dir / "data"
        self.log_dir = self.work_dir / "logs"
        self.packet_dir = self.work_dir / "packets"
        for directory in (self.data_dir, self.log_dir, self.packet_dir):
            directory.mkdir(parents=True, exist_ok=True)
        return self.data_dir, self.log_dir, self.packet_dir

    def _preflight_files(self) -> None:
        if not self.config.server_dll.is_file():
            raise S5A9HarnessError(
                f"ServerS5A9 assembly not found: {self.config.server_dll.name}"
            )
        if not self.config.pvf_path.is_file():
            raise S5A9HarnessError("Configured 95 Script.pvf file does not exist")
        if not self.config.resources_dir.is_dir():
            raise S5A9HarnessError("Configured ServerS5A9 Resources directory does not exist")

    def prepare_book_character(
        self,
        job: int,
        grow_type: int,
        name: str,
        *,
        account: str = "10000",
        timeout_sec: float = 60.0,
    ) -> dict[str, Any]:
        """Run offline `--prepare-book` against the isolated data directory before start()."""
        if self._proc is not None and self._proc.poll() is None:
            raise S5A9HarnessError("prepare_book_character must be called before start()")
        if not (0 <= job <= 15):
            raise ValueError("job must be 0..15")
        if not (1 <= grow_type <= 5):
            raise ValueError("grow_type (branch) must be 1..5 for --prepare-book")
        self._preflight_files()
        data_dir, log_dir, _ = self._ensure_dirs()
        # ServerS5A9 OfflineBookPreparation requires the audit directory NOT to pre-exist.
        audit_dir = log_dir / f"prepare-book-audit-{uuid.uuid4().hex[:8]}"
        cmd = [
            self.config.dotnet_bin,
            str(self.config.server_dll),
            "--storage-provider",
            self.config.storage_provider,
            "--data-dir",
            str(data_dir),
            "--log-dir",
            str(log_dir),
            "--pvf-path",
            str(self.config.pvf_path),
            "--resources-dir",
            str(self.config.resources_dir),
            "--prepare-book",
            str(job),
            str(grow_type),
            name,
            str(audit_dir),
            account,
        ]
        proc = subprocess.run(
            cmd,
            cwd=str(self.config.server_dll.parent),
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout_sec,
            creationflags=CREATE_NO_WINDOW if os.name == "nt" else 0,
            check=False,
        )
        if proc.returncode != 0:
            tail = (proc.stderr or proc.stdout or "").strip()[-400:]
            raise S5A9HarnessError(f"--prepare-book exited with {proc.returncode}: {tail}")
        return {
            "ok": True,
            "account": account,
            "name": name,
            "job": job,
            "grow_type": grow_type,
            "returncode": proc.returncode,
            "stdout_tail": (proc.stdout or "").strip().splitlines()[-5:],
        }

    def start(self) -> S5A9ReadyInfo:
        """Start an isolated loopback ServerS5A9 instance and wait for ready.json."""
        if self._proc is not None and self._proc.poll() is None:
            assert self.ready is not None
            return self.ready
        self._preflight_files()
        data_dir, log_dir, packet_dir = self._ensure_dirs()
        prior_stop = log_dir / "stop.request"
        if prior_stop.exists():
            prior_stop.unlink()
        prior_ready = log_dir / "ready.json"
        if prior_ready.exists():
            prior_ready.unlink()

        self.ports = allocate_loopback_ports(self.config.host)
        cmd = build_launch_command(self.config, self.ports, data_dir, log_dir, packet_dir)
        stdout_path = log_dir / "process.stdout.log"
        stderr_path = log_dir / "process.stderr.log"
        try:
            self._stdout_handle = stdout_path.open("w", encoding="utf-8")
            self._stderr_handle = stderr_path.open("w", encoding="utf-8")
            self._proc = subprocess.Popen(
                cmd,
                cwd=str(self.config.server_dll.parent),
                stdout=self._stdout_handle,
                stderr=self._stderr_handle,
                text=True,
                creationflags=CREATE_NO_WINDOW if os.name == "nt" else 0,
            )
            self.ready = self._wait_for_ready(prior_ready)
        except Exception:
            self.stop(cleanup_dir=not self.config.keep_artifacts_on_error)
            raise
        return self.ready

    def _wait_for_ready(self, ready_file: Path) -> S5A9ReadyInfo:
        assert self._proc is not None
        deadline = time.monotonic() + self.config.ready_timeout_sec
        while time.monotonic() < deadline:
            exit_code = self._proc.poll()
            if exit_code is not None:
                err_tail = self._read_log_tail("process.stderr.log") or self._read_log_tail(
                    "process.stdout.log"
                )
                raise S5A9HarnessError(
                    f"ServerS5A9 exited before ready.json (code={exit_code}): {err_tail}"
                )
            if ready_file.is_file():
                try:
                    raw = ready_file.read_text(encoding="utf-8-sig")
                    if raw.strip():
                        parsed = json.loads(raw)
                        if isinstance(parsed, dict) and "Pid" in parsed and "ChannelPort" in parsed:
                            ready = S5A9ReadyInfo.from_ready_json(parsed)
                            assert_loopback_host(ready.listen_address)
                            assert_loopback_host(ready.advertised_address)
                            return ready
                except (OSError, json.JSONDecodeError):
                    # File.WriteAllText write window; retry on next poll tick.
                    pass
            time.sleep(0.1)
        raise S5A9HarnessError(
            f"Timed out waiting {self.config.ready_timeout_sec:.1f}s for ServerS5A9 ready.json"
        )

    def _read_log_tail(self, filename: str, max_chars: int = 500) -> str:
        if self.log_dir is None:
            return ""
        target = self.log_dir / filename
        if not target.is_file():
            return ""
        try:
            return target.read_text(encoding="utf-8", errors="replace").strip()[-max_chars:]
        except OSError:
            return ""

    def is_running(self) -> bool:
        return self._proc is not None and self._proc.poll() is None

    def _require_ready(self) -> S5A9ReadyInfo:
        if self.ready is None or not self.is_running():
            raise S5A9HarnessError("ServerS5A9 instance is not running")
        return self.ready

    def _loopback_ip(self) -> str:
        return "127.0.0.1" if self.config.host.lower() == "localhost" else self.config.host

    def http_request_json(
        self,
        port: int,
        method: str,
        path: str,
        *,
        body: dict[str, Any] | None = None,
        headers: dict[str, str] | None = None,
        timeout: float = 10.0,
    ) -> tuple[int, Any]:
        """Issue a strictly loopback-validated HTTP JSON request."""
        if port <= 0 or port > 65535:
            raise S5A9HarnessError(f"HTTP listener disabled or invalid port: {port}")
        ip = self._loopback_ip()
        assert_loopback_url(f"http://{ip}:{port}")
        req_headers = {"Host": f"{ip}:{port}", "Accept": "application/json"}
        payload_bytes: bytes | None = None
        if body is not None:
            payload_bytes = json.dumps(body, separators=(",", ":")).encode("utf-8")
            req_headers["Content-Type"] = "application/json; charset=utf-8"
            req_headers["X-GM-Request"] = "1"
        if headers:
            req_headers.update(headers)
        conn = http.client.HTTPConnection(ip, port, timeout=timeout)
        try:
            conn.request(method, path, body=payload_bytes, headers=req_headers)
            resp = conn.getresponse()
            raw = resp.read().decode("utf-8", errors="replace")
            try:
                parsed: Any = json.loads(raw) if raw.strip() else None
            except json.JSONDecodeError:
                parsed = {"raw": raw}
            return resp.status, parsed
        finally:
            conn.close()

    def admin_meta(self) -> dict[str, Any]:
        ready = self._require_ready()
        status, data = self.http_request_json(ready.gm_web_port, "GET", "/api/admin/v1/meta")
        if status != 200 or not isinstance(data, dict):
            raise S5A9HarnessError(f"GET /api/admin/v1/meta failed (status={status})")
        return data

    def admin_dashboard(self) -> dict[str, Any]:
        ready = self._require_ready()
        status, data = self.http_request_json(ready.gm_web_port, "GET", "/api/admin/v1/dashboard")
        if status != 200 or not isinstance(data, dict):
            raise S5A9HarnessError(f"GET /api/admin/v1/dashboard failed (status={status})")
        return data

    def admin_accounts(self, query: str = "", page: int = 1, page_size: int = 20) -> dict[str, Any]:
        ready = self._require_ready()
        qs = urlencode({"q": query, "page": page, "pageSize": page_size})
        status, data = self.http_request_json(ready.gm_web_port, "GET", f"/api/admin/v1/accounts?{qs}")
        if status != 200 or not isinstance(data, dict):
            raise S5A9HarnessError(f"GET /api/admin/v1/accounts failed (status={status})")
        return data

    def admin_characters(
        self,
        *,
        query: str = "",
        account_id: str | None = None,
        page: int = 1,
        page_size: int = 20,
    ) -> dict[str, Any]:
        ready = self._require_ready()
        params: dict[str, Any] = {"q": query, "page": page, "pageSize": page_size}
        if account_id is not None:
            params["accountId"] = account_id
        qs = urlencode(params)
        status, data = self.http_request_json(
            ready.gm_web_port, "GET", f"/api/admin/v1/characters?{qs}"
        )
        if status != 200 or not isinstance(data, dict):
            raise S5A9HarnessError(f"GET /api/admin/v1/characters failed (status={status})")
        return data

    def direct_grant_item(
        self,
        account: str,
        name: str,
        item_id: int,
        count: int = 1,
        *,
        upgrade: int = 0,
        refine: int = 0,
        amp: str | None = None,
        ability: int | None = None,
        quality: int | None = None,
        return_first: bool = False,
        expected_character_id: int | None = None,
        idempotency_key: str | None = None,
    ) -> dict[str, Any]:
        ready = self._require_ready()
        body: dict[str, Any] = {
            "account": account,
            "name": name,
            "itemId": item_id,
            "count": count,
            "upgrade": upgrade,
            "refine": refine,
            "returnFirst": return_first,
            "confirm": True,
        }
        if amp is not None:
            body["amp"] = amp
        if ability is not None:
            body["ability"] = ability
        if quality is not None:
            body["quality"] = quality
        if expected_character_id is not None:
            body["expectedCharacterId"] = expected_character_id
        key = idempotency_key or f"dat-grant-{uuid.uuid4().hex}"
        status, data = self.http_request_json(
            ready.gm_web_port,
            "POST",
            "/api/direct/item",
            body=body,
            headers={"Idempotency-Key": key},
        )
        if status != 200 or not isinstance(data, dict) or not data.get("ok"):
            raise S5A9HarnessError(f"POST /api/direct/item failed (status={status}): {data}")
        return data

    def mail_gold(
        self,
        account: str,
        name: str,
        gold: int,
        *,
        text: str = "dat-fixture",
        expected_character_id: int | None = None,
        idempotency_key: str | None = None,
    ) -> dict[str, Any]:
        ready = self._require_ready()
        body: dict[str, Any] = {
            "account": account,
            "name": name,
            "gold": gold,
            "text": text,
            "confirm": True,
        }
        if expected_character_id is not None:
            body["expectedCharacterId"] = expected_character_id
        key = idempotency_key or f"dat-mail-gold-{uuid.uuid4().hex}"
        status, data = self.http_request_json(
            ready.gm_web_port,
            "POST",
            "/api/mail/gold",
            body=body,
            headers={"Idempotency-Key": key},
        )
        if status != 200 or not isinstance(data, dict) or not data.get("ok"):
            raise S5A9HarnessError(f"POST /api/mail/gold failed (status={status}): {data}")
        return data

    def packet_health(self) -> dict[str, Any]:
        ready = self._require_ready()
        status, data = self.http_request_json(ready.packet_http_port, "GET", "/health")
        if status != 200 or not isinstance(data, dict):
            raise S5A9HarnessError(f"GET /health failed (status={status})")
        return data

    def packet_status(self) -> dict[str, Any]:
        ready = self._require_ready()
        status, data = self.http_request_json(ready.packet_http_port, "GET", "/api/status")
        if status != 200 or not isinstance(data, dict):
            raise S5A9HarnessError(f"GET /api/status failed (status={status})")
        return data

    def packet_recent(self, connection_id: int | None = None) -> Any:
        ready = self._require_ready()
        path = "/api/packets"
        if connection_id is not None:
            path = f"{path}?{urlencode({'connectionId': connection_id})}"
        status, data = self.http_request_json(ready.packet_http_port, "GET", path)
        if status != 200:
            raise S5A9HarnessError(f"GET {path} failed (status={status})")
        return data

    def online_characters(self) -> list[dict[str, Any]]:
        ready = self._require_ready()
        status, data = self.http_request_json(ready.packet_http_port, "GET", "/api/characters/online")
        if status != 200 or not isinstance(data, list):
            raise S5A9HarnessError(f"GET /api/characters/online failed (status={status})")
        return data

    def send_gm_command(self, command: str, *, timeout: float = 5.0) -> str:
        """Send a single-line local development GM command over --gm-port (loopback only)."""
        ready = self._require_ready()
        if ready.gm_port <= 0:
            raise S5A9HarnessError("Development GM port is disabled")
        encoded = (command.strip() + "\n").encode("utf-8")
        if len(encoded) > 512 or b"\r" in encoded[:-1] or b"\n" in encoded[:-1]:
            raise ValueError("GM command must be a single line <= 512 UTF-8 bytes")
        ip = self._loopback_ip()
        assert_loopback_host(ip)
        with socket.create_connection((ip, ready.gm_port), timeout=timeout) as sock:
            sock.settimeout(timeout)
            sock.sendall(encoded)
            chunks = []
            while True:
                buf = sock.recv(4096)
                if not buf:
                    break
                chunks.append(buf)
                if b"\n" in buf:
                    break
        return b"".join(chunks).decode("utf-8", errors="replace").strip()

    def query_sqlite_readonly(
        self, sql: str, params: tuple[Any, ...] = ()
    ) -> list[dict[str, Any]]:
        """Execute a read-only SQLite query against the isolated run's game.db."""
        if self.config.storage_provider != "Sqlite":
            raise S5A9HarnessError("query_sqlite_readonly requires storage_provider='Sqlite'")
        if self.data_dir is None:
            raise S5A9HarnessError("Harness data directory has not been initialized")
        db_path = self.data_dir / "game.db"
        if not db_path.is_file():
            raise S5A9HarnessError("Isolated game.db does not exist yet")
        uri = db_path.resolve().as_uri() + "?mode=ro"
        conn = sqlite3.connect(uri, uri=True, timeout=5.0)
        conn.row_factory = sqlite3.Row
        try:
            rows = conn.execute(sql, params).fetchall()
            return [dict(row) for row in rows]
        finally:
            conn.close()

    def stop(self, *, cleanup_dir: bool = True) -> dict[str, Any]:
        """Gracefully stop ServerS5A9 via stop.request, verify exit, and clean temp files."""
        graceful = False
        returncode: int | None = None
        if self._proc is not None:
            if self._proc.poll() is None and self.log_dir is not None:
                try:
                    (self.log_dir / "stop.request").write_text("stop\n", encoding="utf-8")
                except OSError:
                    pass
                try:
                    returncode = self._proc.wait(timeout=self.config.stop_timeout_sec)
                    graceful = True
                except subprocess.TimeoutExpired:
                    self._proc.terminate()
                    try:
                        returncode = self._proc.wait(timeout=5.0)
                    except subprocess.TimeoutExpired:
                        self._proc.kill()
                        returncode = self._proc.wait(timeout=5.0)
            else:
                returncode = self._proc.poll()
                graceful = returncode == 0
            self._proc = None

        for handle_name in ("_stdout_handle", "_stderr_handle"):
            handle = getattr(self, handle_name)
            if handle is not None:
                try:
                    handle.close()
                except OSError:
                    pass
                setattr(self, handle_name, None)

        cleaned = False
        if cleanup_dir and self._temp_dir is not None and self.work_dir == self._temp_dir:
            shutil.rmtree(self._temp_dir, ignore_errors=True)
            cleaned = not self._temp_dir.exists()
            if cleaned:
                self._temp_dir = None
                self.work_dir = None
                self.data_dir = None
                self.log_dir = None
                self.packet_dir = None

        self.ready = None
        return {
            "ok": returncode in (None, 0),
            "graceful": graceful,
            "returncode": returncode,
            "cleaned": cleaned,
        }


class S5A9SandboxProvider:
    """`SandboxProvider` implementation backed by `S5A9LoopbackHarness`."""

    def __init__(self, config: S5A9HarnessConfig) -> None:
        self.harness = S5A9LoopbackHarness(config)
        self._fixtures: dict[str, FixtureReceipt] = {}

    def health(self) -> dict[str, Any]:
        if not self.harness.is_running():
            self.harness.start()
        meta = self.harness.admin_meta()
        pkt_health = self.harness.packet_health()
        ready = self.harness.ready
        ok = (
            meta.get("contractVersion") == "s5a9-admin-v1"
            and meta.get("gameLine") == "s5a9"
            and meta.get("maxLevel") == 95
            and bool(meta.get("pvfChecksum"))
            and pkt_health.get("status") == "ok"
        )
        return {
            "ok": ok,
            "mode": "s5a9-loopback",
            "game_version": "dnf95",
            "pid": ready.pid if ready else None,
            "channel_port": ready.channel_port if ready else None,
            "gm_web_port": ready.gm_web_port if ready else None,
            "packet_http_port": ready.packet_http_port if ready else None,
            "pvf_checksum": meta.get("pvfChecksum", ""),
            "storage_provider": meta.get("storageProvider", ""),
        }

    def provision(self, fixture_spec: dict[str, Any]) -> FixtureReceipt:
        fixture_id = f"s5a9-{uuid.uuid4().hex[:12]}"
        account = str(fixture_spec.get("reset_account", "10000"))
        char_spec = fixture_spec.get("character") or {}
        slot_key = str(char_spec.get("slot", "P1"))
        char_name = str(char_spec.get("name", "DatS5A9Hero"))
        job = int(char_spec.get("job", 0))
        grow_type = int(char_spec.get("grow_type", 1))

        prep_receipt: dict[str, Any] | None = None
        if not self.harness.is_running():
            if char_spec:
                prep_receipt = self.harness.prepare_book_character(
                    job, grow_type, char_name, account=account
                )
            self.harness.start()

        chars = self.harness.admin_characters(account_id=account, query=char_name)
        matched = [row for row in chars.get("items", []) if row.get("name") == char_name]
        char_id = int(matched[0]["id"]) if matched else None

        grants: list[dict[str, Any]] = []
        for item in fixture_spec.get("inventory", []):
            grants.append(
                self.harness.direct_grant_item(
                    account,
                    char_name,
                    int(item["item_id"]),
                    int(item.get("count", 1)),
                    upgrade=int(item.get("reinforce", item.get("upgrade", 0))),
                    refine=int(item.get("refine", 0)),
                    expected_character_id=char_id,
                )
            )

        receipt = FixtureReceipt(
            fixture_id=fixture_id,
            game_version="dnf95",
            accounts={slot_key: account},
            characters={
                slot_key: {
                    "id": char_id,
                    "name": char_name,
                    "job": job,
                    "grow_type": grow_type,
                }
            },
            initial_truth={
                "prepare_book": prep_receipt,
                "grants": grants,
                "health": self.health(),
            },
        )
        self._fixtures[fixture_id] = receipt
        return receipt

    def query_server_truth(
        self, query_kind: str, params: dict[str, Any]
    ) -> dict[str, Any]:
        if query_kind == "admin_meta":
            return {"ok": True, "data": self.harness.admin_meta()}
        if query_kind == "admin_dashboard":
            return {"ok": True, "data": self.harness.admin_dashboard()}
        if query_kind == "admin_accounts":
            return {
                "ok": True,
                "data": self.harness.admin_accounts(query=str(params.get("q", ""))),
            }
        if query_kind == "admin_characters":
            return {
                "ok": True,
                "data": self.harness.admin_characters(
                    query=str(params.get("q", "")),
                    account_id=params.get("account_id"),
                ),
            }
        if query_kind == "packet_health":
            return {"ok": True, "data": self.harness.packet_health()}
        if query_kind == "packet_status":
            return {"ok": True, "data": self.harness.packet_status()}
        if query_kind == "packet_recent":
            conn_id = params.get("connection_id")
            return {
                "ok": True,
                "data": self.harness.packet_recent(
                    int(conn_id) if conn_id is not None else None
                ),
            }
        if query_kind == "online_characters":
            return {"ok": True, "data": self.harness.online_characters()}
        if query_kind == "db_character":
            name = str(params["name"])
            rows = self.harness.query_sqlite_readonly(
                "SELECT id, account, slot, name, job, grow_type, level, gold FROM characters WHERE name = ?",
                (name,),
            )
            return {"ok": True, "rows": rows}
        raise ValueError(f"Unsupported S5A9 server truth query_kind: {query_kind}")

    def cleanup(self, fixture_id: str) -> None:
        self._fixtures.pop(fixture_id, None)
        self.harness.stop(cleanup_dir=True)
