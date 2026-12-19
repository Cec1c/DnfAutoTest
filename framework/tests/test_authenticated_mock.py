"""Authenticated Windows mock smoke. Never consult an installed game client."""
import asyncio
import json
import os
from pathlib import Path
import secrets
import shutil
import subprocess

import pytest

from game_automation_framework.adapters import DriverAdapter
from game_automation_framework.adapters._pipe import Connection, NativeError, open_pipe
from game_automation_framework.contracts import ApiFault
from game_automation_framework.game_packages.dnf import create_version

LAUNCHER = os.environ.get("GAME_AUTOMATION_TEST_LAUNCHER")
FIXTURE = os.environ.get("GAME_AUTOMATION_FIXTURE_HOST")
PIPE = r"\\.\pipe\fixture"
ENV = "DNF_AUTOTEST_PIPE_TOKEN_UNIT"


def test_token_source_fails_closed(monkeypatch):
    monkeypatch.delenv(ENV, raising=False)
    for extra in ({"auth_token_env": ENV}, {"auth_token_env": "PATH"}, {"auth_token": "invalid"}):
        with pytest.raises(ApiFault, match="credential"):
            DriverAdapter([{"pipe": PIPE, **extra}], None)
    value = secrets.token_hex(32)
    monkeypatch.setenv(ENV, value)
    driver = DriverAdapter([{"pipe": PIPE, "auth_token_env": ENV}], None)
    check_private(repr(driver.targets), value)
    with pytest.raises(ApiFault):
        DriverAdapter([{"pipe": PIPE, "auth_token_env": ENV}], None, open_stream=object())


def check_private(output, *secrets_to_hide):
    # Avoid assertion rewriting that would echo the credential on failure.
    if any(value and value in output for value in secrets_to_hide):
        pytest.fail("Private data in process or session output", pytrace=False)


async def denied(endpoint, token, method):
    reader, writer = await open_pipe(endpoint, 65536)
    client = Connection(reader, writer, lambda *_: None, 65536, auth_token=token)
    try:
        with pytest.raises(NativeError) as refusal:
            await client.call(method, {}, asyncio.get_running_loop().time() + 3)
        assert refusal.value.code == "unauthorized"
        check_private(str(refusal.value), token)
        await asyncio.wait_for(asyncio.shield(client.task), 3)
        assert client.closed
    finally:
        await client.close()


async def exercise(launcher):
    process = await asyncio.create_subprocess_exec(
        launcher, "--mock", "--host", "localhost",
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        creationflags=subprocess.CREATE_NO_WINDOW,
    )
    secret = secrets.token_hex(32)
    try:
        process.stdin.write(secret.encode("ascii") + b"\n")
        await process.stdin.drain()
        line = await asyncio.wait_for(process.stdout.readline(), 5)
        check_private(line, secret.encode())
        meta = json.loads(line)
        assert meta["mode"] == "mock" and meta["pid"] == process.pid
        assert set(meta) == {"pipe", "pid", "mode", "arch"}
        endpoint = meta["pipe"]
        assert endpoint.startswith(PIPE.removesuffix("fixture") + f"dnf-autotest-{process.pid}-")
        await verify_session(endpoint, secret)
    finally:
        process.stdin.close()
        await wait_clean(process, secret)


async def wait_clean(process, secret):
    try:
        await asyncio.wait_for(process.wait(), 5)
    except TimeoutError:
        process.kill()
        await process.wait()
        raise
    assert process.returncode == 0
    check_private(await process.stderr.read(), secret.encode())
    extra = await process.stdout.read()
    check_private(extra, secret.encode())
    assert not extra


async def verify_session(endpoint, secret):
    driver = None
    try:
        await denied(endpoint, None, "session.open")
        await denied(endpoint, secrets.token_hex(32), "session.open")
        await denied(endpoint, None, "session.resume")
        await denied(endpoint, secrets.token_hex(32), "session.resume")
        driver = DriverAdapter([{
            "pipe": endpoint, "environment_id": "local-mock", "expected_driver": "mock",
            "expected_build": "fixture-v1", "auth_token": secret,
        }], None, version_factory=create_version)
        [discovered] = await driver.list_targets()
        target = discovered["target"]
        description = await driver.describe(target)
        assert description["handshake_verified"]
        state = await driver.observe({"target": target, "fields": ["/scene"], "max_age_ms": 5000})
        # This fixture supplies scene values without a native freshness timestamp.
        scene = state["fields"]["/scene"]
        assert scene["availability"] == "stale" and scene["last_known_value"] == "character_select"
        sample = await driver.observe({"target": target, "fields": ["/scene"], "max_age_ms": None})
        assert sample["fields"]["/scene"] == {"availability": "known", "value": "character_select"}
        original_session = driver.targets[0].session["sessionId"]
        await driver.targets[0].connection.close()
        [again] = await driver.list_targets()
        assert again["target"] == target and driver.targets[0].session["sessionId"] == original_session
        check_private(repr((description, state, discovered, driver.targets)), secret)
        check_private(repr(driver.targets), driver.targets[0].session["resumeToken"])
    finally:
        if driver:
            await driver.close()


@pytest.mark.skipif(not LAUNCHER or os.name != "nt", reason="requires the local mock launcher")
def test_authenticated_mock():
    assert Path(LAUNCHER).is_file()
    asyncio.run(exercise(LAUNCHER))


async def fixture_round(launcher, failure=None):
    import msvcrt

    secret = secrets.token_hex(32)
    endpoint = PIPE.removesuffix("fixture") + "dnf-autotest-fixture-" + secrets.token_hex(16)
    frame = json.dumps({"endpoint": endpoint, "token": secret}).encode("ascii") + b"\n"
    if failure == "invalid-token":
        frame = frame.replace(secret.encode(), b"")
    read_fd, write_fd = os.pipe()
    process = None
    try:
        handle = msvcrt.get_osfhandle(write_fd if failure == "write-end" else read_fd)
        startup = subprocess.STARTUPINFO()
        startup.lpAttributeList = {"handle_list": [handle]}
        env = {k: os.environ[k] for k in ("SystemRoot", "WINDIR", "TEMP", "TMP") if k in os.environ}
        env.update(DNF_AUTOTEST_ENABLE="1", DNF_AUTOTEST_HOST_MODE="loopback_only",
                   DNF_AUTOTEST_CTRL_HANDLE=str(handle), GAME_DRIVER_LOG="0")
        if failure == "disabled":
            del env["DNF_AUTOTEST_ENABLE"]
        if failure == "mode":
            env["DNF_AUTOTEST_HOST_MODE"] = "unknown"
        if failure == "invalid-handle":
            env["DNF_AUTOTEST_CTRL_HANDLE"] = "0"
        host = "localhost.invalid" if failure == "nonlocal" else "127.0.0.1"
        if os.write(write_fd, frame) != len(frame):
            pytest.fail("Incomplete fixture bootstrap", pytrace=False)
        os.set_handle_inheritable(handle, True)
        try:
            process = await asyncio.create_subprocess_exec(
                launcher, "--host-fixture", "--host", host, env=env, startupinfo=startup,
                stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                creationflags=subprocess.CREATE_NO_WINDOW, close_fds=True,
            )
        finally:
            os.set_handle_inheritable(handle, False)
        if failure:
            stdout, stderr = await asyncio.wait_for(process.communicate(), 5)
            check_private(stdout + stderr, secret.encode(), endpoint.encode())
            assert process.returncode == 1 and not stdout
            return
        line = await asyncio.wait_for(process.stdout.readline(), 5)
        check_private(line, secret.encode())
        assert line
        meta = json.loads(line)
        assert meta == {"mode": "fixture", "pipe": endpoint, "pid": process.pid,
                        "arch": meta["arch"], "token_configured": True}
        assert meta["arch"] in ("x86", "x86_64")
        await verify_session(endpoint, secret)
        assert process.returncode is None
    finally:
        os.close(read_fd)
        os.close(write_fd)
        if process is not None:
            if failure and process.returncode is None:
                process.kill()
                await process.wait()
            if not failure:
                await wait_clean(process, secret)
    with pytest.raises(FileNotFoundError):
        await asyncio.wait_for(open_pipe(endpoint, 65536), 2)
    return meta["arch"]


@pytest.mark.skipif(not FIXTURE or os.name != "nt", reason="requires a pinned local fixture build")
def test_host_fixture(tmp_path):
    async def exercise_fixture():
        for failure in ("disabled", "mode", "invalid-handle", "write-end", "nonlocal", "invalid-token"):
            await fixture_round(FIXTURE, failure)
        launcher = shutil.copyfile(FIXTURE, tmp_path / "test-launcher.exe")
        await fixture_round(launcher, "missing")
        dll = tmp_path / "dnf_autotest_fixture.dll"
        shutil.copyfile(Path(FIXTURE).with_name(dll.name), dll)
        with dll.open("ab") as output:
            output.write(b"changed")
        await fixture_round(launcher, "digest")
        rounds = int(os.environ.get("GAME_AUTOMATION_FIXTURE_ROUNDS", "20"))
        assert 1 <= rounds <= 100
        for n in range(rounds):
            arch = await fixture_round(FIXTURE)
            print(f"fixture {arch} {n + 1}/{rounds} open/resume verified, EOF exit 0, pipe removed")

    asyncio.run(exercise_fixture())
