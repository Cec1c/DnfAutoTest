import importlib.util
from pathlib import Path
import secrets
import sys

import pytest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "repro-kit"))
from sandbox_sdk import LoopbackSafetyError, assert_loopback_url, validate_sandbox

spec = importlib.util.spec_from_file_location("doctor", ROOT / "scripts" / "doctor.py")
doctor = importlib.util.module_from_spec(spec)
spec.loader.exec_module(doctor)


@pytest.mark.parametrize("address", ["tcp://localhost", "http://[::1]/fixture", "https://127.0.0.1"])
def test_loopback(address):
    assert assert_loopback_url(address) == address


@pytest.mark.parametrize("address", [
    "http://localhost.invalid", "tcp://localhost@outside.invalid", "http://user@localhost",
    "http://localhost:", "http://localhost:0", "http://localhost:65536", "http://[::1]extra",
    "tcp://[::]", "http://[::1%zone]", "http://localhost\n", "http://localhost\\@bad.invalid",
    "http://localhost?q=anything", "file://localhost", "http://[", "", None,
])
def test_unsafe_address_is_not_echoed(address):
    with pytest.raises(LoopbackSafetyError) as error:
        assert_loopback_url(address)
    assert "@" not in str(error.value)


def test_no_override():
    with pytest.raises(LoopbackSafetyError):
        validate_sandbox({"safety": {"game_server_host": "localhost", "game_server_port": 1, "override": True}})


@pytest.mark.parametrize("changes", [
    {"game_server_host": "127.0.0." + "2"}, {"game_server_host": "0:0:0:0:0:0:0:1"},
    {"game_server_host": "localhost/path"}, {"game_server_host": "localhost@outside.invalid"},
    {"game_server_port": False}, {"game_server_port": 0}, {"game_server_port": 65536},
])
def test_no_implicit_coercion(changes):
    safety = {"game_server_host": "::1", "game_server_port": 1}
    validate_sandbox({"safety": safety})
    with pytest.raises(LoopbackSafetyError):
        validate_sandbox({"safety": {**safety, **changes}})


def test_doctor_rejects_unsafe_config_without_printing_it(tmp_path, monkeypatch, capsys):
    config = tmp_path / "sandbox.local.toml"
    monkeypatch.setattr(sys, "argv", ["doctor", "--config", str(config)])
    monkeypatch.setattr(doctor.shutil, "which", lambda _: None)
    safe = (ROOT / "config" / "sandbox.example.toml").read_text(encoding="utf-8")
    config.write_text(safe, encoding="utf-8")
    assert doctor.main() == 0
    canary = secrets.token_hex(32)
    for unsafe in (safe.replace("127.0.0.1", "not-local.invalid"),
                   safe.replace("mute_audio = true", "mute_audio = false"),
                   safe.replace("enabled = false", "enabled = true").replace("http://", f"http://{canary}@"),
                   f"[broken{canary}"):
        config.write_text(unsafe, encoding="utf-8")
        assert doctor.main() == 1
        output = capsys.readouterr()
        assert canary not in output.out + output.err
