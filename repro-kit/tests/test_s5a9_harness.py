"""Offline unit & mock-subprocess lifecycle tests for S5A9LoopbackHarness and S5A9SandboxProvider."""

from __future__ import annotations

import json
import sys
import textwrap
from pathlib import Path

import pytest

REPRO_KIT = Path(__file__).resolve().parents[1]
if str(REPRO_KIT) not in sys.path:
    sys.path.insert(0, str(REPRO_KIT))

from sandbox_sdk import (  # noqa: E402
    LoopbackSafetyError,
    S5A9HarnessConfig,
    S5A9HarnessError,
    S5A9LoopbackHarness,
    S5A9SandboxProvider,
    allocate_loopback_ports,
    build_client_launch_arg,
    build_launch_command,
)

FAKE_S5A9_STUB = textwrap.dedent(
    """\
    import json, os, socket, sqlite3, sys, threading, time
    from http.server import BaseHTTPRequestHandler, HTTPServer
    from pathlib import Path

    args = sys.argv[1:]
    opts = {}
    i = 0
    while i < len(args):
        if args[i].startswith("--"):
            key = args[i]
            if i + 1 < len(args) and not args[i + 1].startswith("--"):
                opts[key] = args[i + 1]
                i += 2
            else:
                opts[key] = "true"
                i += 1
        else:
            i += 1

    data_dir = Path(opts["--data-dir"])
    log_dir = Path(opts["--log-dir"])
    data_dir.mkdir(parents=True, exist_ok=True)
    log_dir.mkdir(parents=True, exist_ok=True)

    if "--prepare-book" in args:
        idx = args.index("--prepare-book")
        job, grow, name, _audit, account = args[idx + 1 : idx + 6]
        db = sqlite3.connect(data_dir / "game.db")
        db.execute(
            "CREATE TABLE IF NOT EXISTS characters ("
            "id INTEGER PRIMARY KEY, account TEXT, slot INTEGER, name TEXT, "
            "job INTEGER, grow_type INTEGER, level INTEGER, gold INTEGER)"
        )
        db.execute(
            "INSERT INTO characters (id, account, slot, name, job, grow_type, level, gold) "
            "VALUES (?, ?, 0, ?, ?, ?, 95, 10000000)",
            (101, account, name, int(job), int(grow)),
        )
        db.commit()
        db.close()
        print(f"prepared {account}/{name}")
        raise SystemExit(0)

    if os.environ.get("FAKE_S5A9_FAIL_EARLY") == "1":
        sys.stderr.write("simulated early startup error\\n")
        raise SystemExit(42)

    db = sqlite3.connect(data_dir / "game.db")
    db.execute(
        "CREATE TABLE IF NOT EXISTS characters ("
        "id INTEGER PRIMARY KEY, account TEXT, slot INTEGER, name TEXT, "
        "job INTEGER, grow_type INTEGER, level INTEGER, gold INTEGER)"
    )
    if db.execute("SELECT COUNT(*) FROM characters").fetchone()[0] == 0:
        db.execute(
            "INSERT INTO characters (id, account, slot, name, job, grow_type, level, gold) "
            "VALUES (101, '10000', 0, 'RecipeKeep', 0, 1, 95, 10000000)"
        )
    db.commit()
    db.close()

    gm_port = int(opts["--gm-port"])
    gm_web_port = int(opts["--gm-web-port"])
    pkt_port = int(opts["--packet-http-port"])
    ch_port = int(opts["--channel-port"])
    game_port = int(opts["--game-port"])
    recharge_port = int(opts["--recharge-web-port"])

    grants = []
    stop_event = threading.Event()

    class GmWebHandler(BaseHTTPRequestHandler):
        def log_message(self, fmt, *a):
            pass

        def _send(self, code, payload):
            raw = json.dumps(payload).encode("utf-8")
            self.send_response(code)
            self.send_header("Content-Type", "application/json; charset=utf-8")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)

        def do_GET(self):
            if self.path.startswith("/api/admin/v1/meta"):
                self._send(200, {
                    "contractVersion": "s5a9-admin-v1",
                    "gameLine": "s5a9",
                    "maxLevel": 95,
                    "storageProvider": opts.get("--storage-provider", "Sqlite"),
                    "autoRegister": True,
                    "pvfChecksum": "a" * 64,
                })
            elif self.path.startswith("/api/admin/v1/dashboard"):
                self._send(200, {"online": 0, "totalAccounts": 1, "totalCharacters": 1})
            elif self.path.startswith("/api/admin/v1/accounts"):
                self._send(200, {"items": [{"accountId": "10000", "username": "10000", "disabled": False}], "total": 1})
            elif self.path.startswith("/api/admin/v1/characters"):
                self._send(200, {
                    "items": [{"id": 101, "accountId": "10000", "slot": 0, "name": "RecipeKeep", "level": 95, "gold": 10000000}],
                    "total": 1,
                })
            else:
                self._send(404, {"error": "not_found"})

        def do_POST(self):
            if self.headers.get("X-GM-Request") != "1":
                self._send(403, {"ok": False, "error": "missing X-GM-Request"})
                return
            length = int(self.headers.get("Content-Length", "0"))
            body = json.loads(self.rfile.read(length).decode("utf-8"))
            if not body.get("confirm"):
                self._send(400, {"ok": False, "error": "missing confirm"})
                return
            if self.path == "/api/direct/item":
                grants.append(body)
                self._send(200, {
                    "ok": True,
                    "data": {
                        "target": "inventory",
                        "name": body["name"],
                        "characterId": body.get("expectedCharacterId") or 101,
                        "item": body["itemId"],
                        "count": body["count"],
                    },
                })
            elif self.path == "/api/mail/gold":
                self._send(200, {
                    "ok": True,
                    "data": {
                        "target": "mail",
                        "name": body["name"],
                        "characterId": body.get("expectedCharacterId") or 101,
                        "mail": 77,
                        "gold": body["gold"],
                    },
                })
            else:
                self._send(404, {"ok": False})

    class PktHandler(BaseHTTPRequestHandler):
        def log_message(self, fmt, *a):
            pass

        def _send(self, code, payload):
            raw = json.dumps(payload).encode("utf-8")
            self.send_response(code)
            self.send_header("Content-Type", "application/json; charset=utf-8")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)

        def do_GET(self):
            if self.path == "/health":
                self._send(200, {"status": "ok", "service": "ServerS5A9"})
            elif self.path == "/api/status":
                self._send(200, {"captureEnabled": True, "grantsObserved": len(grants)})
            elif self.path.startswith("/api/packets"):
                self._send(200, [{"direction": "S2C", "opcode": 25, "ok": True}])
            elif self.path == "/api/characters/online":
                self._send(200, [])
            else:
                self._send(404, {"error": "unknown"})

    gm_web_srv = HTTPServer(("127.0.0.1", gm_web_port), GmWebHandler)
    pkt_srv = HTTPServer(("127.0.0.1", pkt_port), PktHandler)
    gm_sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    gm_sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    gm_sock.bind(("127.0.0.1", gm_port))
    gm_sock.listen(4)
    gm_sock.settimeout(0.2)

    def gm_loop():
        while not stop_event.is_set():
            try:
                conn, _ = gm_sock.accept()
            except socket.timeout:
                continue
            except OSError:
                break
            with conn:
                cmd = conn.recv(512).decode("utf-8", errors="replace").strip()
                conn.sendall(f"OK:{cmd}\\n".encode("utf-8"))

    t1 = threading.Thread(target=gm_web_srv.serve_forever, daemon=True)
    t2 = threading.Thread(target=pkt_srv.serve_forever, daemon=True)
    t3 = threading.Thread(target=gm_loop, daemon=True)
    t1.start(); t2.start(); t3.start()

    ready_payload = {
        "ChannelPort": ch_port,
        "GamePort": game_port,
        "NativePort": 0,
        "GmPort": gm_port,
        "GmWebPort": gm_web_port,
        "RechargeWebPort": recharge_port,
        "PacketHttpPort": pkt_port,
        "AdvertisedAddress": "127.0.0.1",
        "ListenAddress": "127.0.0.1",
        "Pid": os.getpid(),
        "ServerVersion": "0.0.0-stub",
        "Commit": "stub",
        "SaveVersion": 225,
    }
    if os.environ.get("FAKE_S5A9_BAD_READY"):
        ready_payload["ListenAddress"] = "remote.invalid"
    (log_dir / "ready.json").write_text(json.dumps(ready_payload), encoding="utf-8")

    stop_file = log_dir / "stop.request"
    deadline = time.monotonic() + 30.0
    while time.monotonic() < deadline and not stop_file.is_file():
        time.sleep(0.05)

    stop_event.set()
    gm_web_srv.shutdown()
    pkt_srv.shutdown()
    gm_sock.close()
    raise SystemExit(0)
    """
)


def _make_stub_files(tmp_path: Path) -> tuple[Path, Path, Path]:
    stub_script = tmp_path / "fake_dfoserver.py"
    stub_script.write_text(FAKE_S5A9_STUB, encoding="utf-8")
    fake_pvf = tmp_path / "Script.pvf"
    fake_pvf.write_bytes(b"PVF-STUB")
    res_dir = tmp_path / "Resources"
    res_dir.mkdir()
    (res_dir / "channel.txt").write_text("[server]\n2\n", encoding="utf-8")
    return stub_script, fake_pvf, res_dir


def test_s5a9_config_and_client_args_enforce_loopback(tmp_path: Path):
    stub, pvf, res = _make_stub_files(tmp_path)

    with pytest.raises(LoopbackSafetyError):
        S5A9HarnessConfig(server_dll=stub, pvf_path=pvf, resources_dir=res, host="203.0.113.10").validate()
    with pytest.raises(LoopbackSafetyError):
        S5A9HarnessConfig(server_dll=stub, pvf_path=pvf, resources_dir=res, host="remote.invalid").validate()
    with pytest.raises(ValueError):
        S5A9HarnessConfig(server_dll=stub, pvf_path=pvf, resources_dir=res, storage_provider="Oracle").validate()

    with pytest.raises(LoopbackSafetyError):
        S5A9HarnessConfig(server_dll=stub, pvf_path=pvf, resources_dir=res, storage_provider="MariaDb").validate()

    env = {
        "DAT_S5A9_SERVER_DLL": str(stub),
        "DAT_S5A9_PVF_PATH": str(pvf),
        "DAT_S5A9_RESOURCES_DIR": str(res),
        "S5A9_DOTNET": sys.executable,
    }
    cfg = S5A9HarnessConfig.from_env(env)
    assert cfg.host == "127.0.0.1"
    assert cfg.storage_provider == "Sqlite"

    toml_file = tmp_path / "s5a9.toml"
    toml_file.write_text(
        f"[s5a9]\nserver_dll = {json.dumps(str(stub))}\n"
        f"pvf_path = {json.dumps(str(pvf))}\n"
        f"resources_dir = {json.dumps(str(res))}\n"
        f"dotnet_bin = {json.dumps(sys.executable)}\n",
        encoding="utf-8",
    )
    cfg_toml = S5A9HarnessConfig.from_toml(toml_file)
    assert cfg_toml.server_dll == stub and cfg_toml.pvf_path == pvf

    arg = build_client_launch_arg("Tester", "123456", "127.0.0.1", 23100)
    assert arg == "99?127.0.0.1?23100?tester?e10adc3949ba59abbe56e057f20f883e?1?0?0?0?0?0?2?0?0?0?0"
    with pytest.raises(LoopbackSafetyError):
        build_client_launch_arg("tester", "123456", "203.0.113.10", 23100)
    with pytest.raises(ValueError):
        build_client_launch_arg("bad account!", "123456", "127.0.0.1", 23100)

    ports = allocate_loopback_ports()
    all_ports = {
        ports.channel_port,
        ports.game_port,
        ports.gm_port,
        ports.gm_web_port,
        ports.recharge_web_port,
        ports.packet_http_port,
    }
    assert len(all_ports) == 6
    cmd = build_launch_command(cfg, ports, tmp_path / "d", tmp_path / "l", tmp_path / "p")
    assert "--storage-provider" in cmd and "Sqlite" in cmd
    assert "--party-relay" in cmd and "Off" in cmd
    assert "--server-ip" in cmd and "127.0.0.1" in cmd
    assert "--packet-capture" in cmd


def test_s5a9_sandbox_provider_full_offline_lifecycle_and_zero_residue(tmp_path: Path):
    stub, pvf, res = _make_stub_files(tmp_path)
    cfg = S5A9HarnessConfig(
        server_dll=stub,
        pvf_path=pvf,
        resources_dir=res,
        dotnet_bin=sys.executable,
        ready_timeout_sec=10.0,
        stop_timeout_sec=10.0,
    )
    provider = S5A9SandboxProvider(cfg)

    receipt = provider.provision(
        {
            "reset_account": "10000",
            "character": {"slot": "P1", "name": "RecipeKeep", "job": 0, "grow_type": 1},
            "inventory": [{"item_id": 10304473, "count": 1}],
        }
    )
    work_dir = provider.harness.work_dir
    assert work_dir is not None and work_dir.is_dir()
    assert receipt.game_version == "dnf95"
    assert receipt.characters["P1"]["id"] == 101
    assert receipt.initial_truth["health"]["ok"] is True
    assert len(receipt.initial_truth["grants"]) == 1

    health = provider.health()
    assert health["ok"] is True
    assert health["pvf_checksum"] == "a" * 64

    assert provider.harness.send_gm_command("status") == "OK:status"
    gold_reply = provider.harness.mail_gold("10000", "RecipeKeep", 5000, expected_character_id=101)
    assert gold_reply["ok"] is True and gold_reply["data"]["gold"] == 5000

    assert provider.query_server_truth("packet_health", {})["data"]["status"] == "ok"
    assert provider.query_server_truth("packet_recent", {})["data"][0]["opcode"] == 25
    assert provider.query_server_truth("online_characters", {})["data"] == []
    db_rows = provider.query_server_truth("db_character", {"name": "RecipeKeep"})["rows"]
    assert len(db_rows) == 1 and db_rows[0]["name"] == "RecipeKeep" and db_rows[0]["level"] == 95

    provider.cleanup(receipt.fixture_id)
    assert not provider.harness.is_running()
    assert not work_dir.exists()


def test_s5a9_spawn_failure_releases_handles_and_only_removes_owned_dir(tmp_path: Path):
    stub, pvf, res = _make_stub_files(tmp_path)
    root = tmp_path / "caller"
    root.mkdir()
    marker = root / "keep.txt"
    marker.write_text("keep", encoding="utf-8")
    for work_root in (None, root):
        harness = S5A9LoopbackHarness(S5A9HarnessConfig(
            server_dll=stub, pvf_path=pvf, resources_dir=res,
            dotnet_bin=str(tmp_path / "absent.exe"), work_root=work_root,
            keep_artifacts_on_error=False,
        ))
        with pytest.raises(FileNotFoundError):
            harness.start()
        try:
            assert harness._stdout_handle is None and harness._stderr_handle is None
            assert harness.work_dir == work_root
        finally:
            harness.stop()
        assert marker.read_text(encoding="utf-8") == "keep"


def test_s5a9_harness_rejects_nonlocal_ready_and_stops(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    stub, pvf, res = _make_stub_files(tmp_path)
    monkeypatch.setenv("FAKE_S5A9_BAD_READY", "1")
    harness = S5A9LoopbackHarness(S5A9HarnessConfig(
        server_dll=stub, pvf_path=pvf, resources_dir=res,
        dotnet_bin=sys.executable, keep_artifacts_on_error=False,
    ))
    with pytest.raises(LoopbackSafetyError):
        harness.start()
    assert not harness.is_running() and harness.work_dir is None


def test_s5a9_harness_reports_early_process_exit(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    stub, pvf, res = _make_stub_files(tmp_path)
    monkeypatch.setenv("FAKE_S5A9_FAIL_EARLY", "1")
    cfg = S5A9HarnessConfig(
        server_dll=stub,
        pvf_path=pvf,
        resources_dir=res,
        dotnet_bin=sys.executable,
        ready_timeout_sec=5.0,
        keep_artifacts_on_error=False,
    )
    harness = S5A9LoopbackHarness(cfg)
    with pytest.raises(S5A9HarnessError, match="exited before ready.json"):
        harness.start()
    assert not harness.is_running()
