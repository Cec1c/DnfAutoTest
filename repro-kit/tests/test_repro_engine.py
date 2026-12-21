import asyncio
import hashlib
import json
from types import SimpleNamespace

import pytest
from runner.checks import check_frame, matches, validate
from runner.engine import run


class FakeProvider:
    cleaned = False
    def health(self):
        return {"ok": True, "mode": "mock"}

    def provision(self, fixture):
        return SimpleNamespace(fixture_id="unit", game_version="dnf90", accounts=fixture["accounts"])

    def query_server_truth(self, kind, args):
        return {"level": 10, "events": [{"type": "enter"}]}

    def cleanup(self, fixture_id):
        self.cleaned = True


class FakeClient:
    def __init__(self, name, cfg, output, provider):
        self.name = name
        self.pid = int(name[1:])
        self.pipe = name
        self.ports = {self.pid}
        self.closed = False

    async def start(self):
        pass

    async def snapshot(self):
        return {"scene": "town"}

    async def close(self):
        self.closed = True

    def residuals(self):
        return int(not self.closed), 0, 0


def plan(tmp_path):
    targets = ["P1", "P2"]
    quiet = dict(offscreen_park=True, mute_audio=True, block_foreground_activation=True)
    cfg = dict(safety=dict(game_server_host="127.0.0.1", game_server_port=12345), quiet=quiet, clients={})
    for name in targets:
        root = tmp_path/name
        root.mkdir()
        (root/"client.exe").touch()
        (root/"dnf_autotest_driver.dll").touch()
        cfg["clients"][name] = {"exe": str(root/"client.exe")}
    items = [dict(target=t, action="wait_state", params={"field": "/scene", "equals": "town"}) for t in targets]
    script = dict(spec_version="1.0", game_version="dnf90", targets=targets, quiet_policy=quiet,
                  evidence_policy={"min_non_black_ratio": .05}, fixture={"accounts": {"P1": "one", "P2": "two"},
                  "characters": dict.fromkeys(targets)}, steps=[dict(id="both", parallel=items, require_udp=True)],
                  assertions=[dict(source="server.db", target="P1", expect=dict(level_gte=10))])
    return script, cfg


def test_parallel_observations_and_report(tmp_path):
    spec, cfg = plan(tmp_path)
    provider = FakeProvider()
    out = tmp_path/"evidence"
    report = asyncio.run(run(spec, cfg, provider, out, FakeClient))
    assert report["ok"] and provider.cleaned and report["mode"] == "mock"
    assert json.loads((out/"result.json").read_text()) == report
    assert "both" in (out/"report.md").read_text(encoding="utf8")


@pytest.mark.parametrize("fault", ["start", "port", "pipe", "quiet", "residual", "timeout", "provider"])
def test_partial_failure_closes_both_and_redacts(tmp_path, fault):
    closed = []
    class Faulty(FakeClient):
        async def start(self):
            if fault == "start" and self.name == "P1":
                raise RuntimeError("sensitive-data")
            if fault == "port":
                self.ports = {1}
            if fault == "pipe":
                self.pipe = "same"
        async def snapshot(self):
            if fault == "quiet":
                raise ValueError("sensitive-data")
            if fault == "timeout":
                await asyncio.sleep(1)
            return await super().snapshot()
        async def close(self):
            closed.append(self.name)
            await super().close()
        def residuals(self):
            return (0, 1, 0) if fault == "residual" else super().residuals()

    spec, cfg = plan(tmp_path)
    spec["steps"][0]["timeout_ms"] = 50
    provider = FakeProvider()
    if fault == "provider":
        provider.provision = lambda _: 1 / 0
    result = asyncio.run(run(spec, cfg, provider, tmp_path/"out", Faulty))
    assert not result["ok"] and provider.cleaned and sorted(closed) == ["P1", "P2"]
    assert "sensitive-data" not in json.dumps(result)


@pytest.mark.parametrize("fault", ["host", "account", "directory", "unknown", "mute", "threshold"])
def test_preflight_refuses_invalid_plan(tmp_path, fault):
    spec, cfg = plan(tmp_path)
    if fault == "host":
        cfg["safety"]["game_server_host"] = "remote.invalid"
    if fault == "account":
        spec["fixture"]["accounts"]["P1"] = "TWO"
    if fault == "directory":
        cfg["clients"]["P1"] = cfg["clients"]["P2"]
    if fault == "unknown":
        spec["steps"][0]["parallel"][0]["action"] = "not_a_real_action"
    if fault == "mute":
        cfg["quiet"]["mute_audio"] = False
    if fault == "threshold":
        spec["evidence_policy"]["min_non_black_ratio"] = 0
    with pytest.raises(ValueError):
        validate(spec, cfg)


def test_absence_and_zero_differ():
    assert matches({"active": [{"id": 5, "progress": 0}]}, {"active_contains": [{"id": 5, "progress": 0}]})
    assert not matches({"active": [{"id": 5}]}, {"active_contains": [{"id": 5, "progress": 0}]})
    assert matches({"learned": {}}, {"learned_absent": [31]})
    assert not matches({}, {"learned_absent": [31]})
    assert not matches({"n": False}, {"n": 0})
    assert not matches({"n": None}, {"n_gt": 0})
    assert matches({"events": [{"op": 7}]}, {"events_present": [{"op": 7}]})


def test_bad_frame_is_never_evidence(tmp_path):
    payload = b"\x89PNG\r\n\x1a\n"
    (tmp_path/"image.png").write_bytes(payload)
    data = dict(file="image.png", bytes=len(payload), sha256=hashlib.sha256(payload).hexdigest(),
                captureSource="d3d9_backbuffer", blankFrame=False, nonBlackRatio=.8)
    for bad in ({"file": "../image.png"}, {"captureSource": "print_window_fallback"},
                {"blankFrame": True}, {"nonBlackRatio": .03}, {"sha256": ""}):
        with pytest.raises(ValueError):
            check_frame(tmp_path, {**data, **bad}, .05)


def test_loading_retries_observations_only(tmp_path):
    class Busy(Exception):
        code = "dispatch_timeout"

    class LoadingClient(FakeClient):
        reads = 0
        writes = 0

        async def extension(self, name, params):
            if name == "s5a3.character_state":
                type(self).reads += 1
                if type(self).reads == 1:
                    raise Busy()
                return {"scene": "town"}
            type(self).writes += 1
            raise Busy()

    spec, cfg = plan(tmp_path)
    spec["steps"][0]["parallel"][0]["params"]["stable_ms"] = 1
    spec["steps"].append(dict(id="send", action="extension", target="P1",
                              params=dict(name="s5a3.send_packet", args=dict(opcode=7, hex=""))))
    result = asyncio.run(run(spec, cfg, FakeProvider(), tmp_path/"out", LoadingClient))
    assert not result["ok"] and result["steps"][-1] == {"step": "send", "status": "dispatch_timeout"}
    assert LoadingClient.reads >= 3 and LoadingClient.writes == 1


def test_confirm_notice_clicks_once_and_clears_modal(tmp_path):
    class NoticeClient(FakeClient):
        clicks = []

        async def snapshot(self):
            if self.name == "P2" and not type(self).clicks:
                return {
                    "scene": "pvp_lobby",
                    "modal": "s5a3_blocking_ui",
                    "details": {"key_notice_confirmation": "s5a3:confirm_key_notice:2"},
                }
            return {"scene": "pvp_lobby", "modal": None, "details": {}}

        async def act(self, params):
            type(self).clicks.append((self.name, params))

    spec, cfg = plan(tmp_path)
    spec["steps"] = [dict(id="dismiss", target="P2", action="act",
                          params={"kind": "confirm_notice"}, expect={"scene": "pvp_lobby"})]
    result = asyncio.run(run(spec, cfg, FakeProvider(), tmp_path/"out", NoticeClient))
    assert result["ok"]
    assert NoticeClient.clicks == [("P2", {"kind": "click", "node": "s5a3:confirm_key_notice:2"})]


def test_select_character_accepts_expected_pvp_lobby_scene(tmp_path):
    class PvpRelogClient(FakeClient):
        def __init__(self, *args, **kwargs):
            super().__init__(*args, **kwargs)
            self.muted = True
            self.selected = False

        async def snapshot(self, require_audio=True):
            if not self.selected:
                return {"scene": "character_select", "modal": None, "details": {"character_roster_ready": True}}
            return {"scene": "pvp_lobby", "character": "Hero", "modal": None, "details": {}}

        async def extension(self, name, params):
            assert name == "s5a3.character_roster"
            return {"characters": [{"name": "Hero"}]}

        async def act(self, params):
            assert params == {"kind": "select_character", "name": "Hero"}
            self.selected = True

    spec, cfg = plan(tmp_path)
    spec["targets"] = ["P1"]
    spec["fixture"] = {"accounts": {"P1": "one"}, "characters": {"P1": {"name": "Hero"}}}
    spec["steps"] = [dict(id="reenter_pvp", target="P1", action="act",
                          params={"kind": "select_character", "name": "Hero"},
                          expect={"scene": "pvp_lobby", "character": "Hero"})]
    result = asyncio.run(run(spec, cfg, FakeProvider(), tmp_path/"out", PvpRelogClient))
    assert result["ok"]
