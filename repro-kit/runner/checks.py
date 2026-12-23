"""Closed set of assertions. Missing values and unrecognised checks fail."""
import hashlib
import math
import re
from pathlib import Path

from sandbox_sdk.provider import validate_sandbox

READS = {"s5a3.character_roster", "s5a3.character_state", "s5a3.quest_state", "s5a3.skill_state"}
ACTIONS = READS | {"s5a3.change_channel", "s5a3.send_packet", "s5a3.use_skill", "s5a3.capture_frame"}


def matches(value, expected):
    if isinstance(expected, list):
        return isinstance(value, list) and all(any(matches(v, e) for v in value) for e in expected)
    if not isinstance(expected, dict):
        return type(value) is type(expected) and value == expected
    if not isinstance(value, dict):
        return False
    for key, wanted in expected.items():
        suffix = next((s for s in ("_gte", "_gt", "_contains", "_absent", "_present") if key.endswith(s)), "")
        name = key.removesuffix(suffix)
        if name not in value:
            return False
        actual = value[name]
        if suffix in ("_gte", "_gt"):
            if not all(type(x) in (int, float) and math.isfinite(x) for x in (actual, wanted)):
                return False
            if not (actual >= wanted if suffix == "_gte" else actual > wanted):
                return False
        elif suffix == "_absent":
            if not isinstance(actual, dict) or any(str(k) in actual for k in wanted):
                return False
        elif not matches(actual, wanted):
            return False
    return True


def check_frame(root, data, threshold):
    name = data["file"]
    if not re.fullmatch(r"[a-zA-Z0-9_-]+\.png", name):
        raise ValueError("frame path")
    path = root / name
    if path.resolve().parent != root.resolve() or path.is_symlink():
        raise ValueError("frame location")
    payload = path.read_bytes()
    if (not payload.startswith(b"\x89PNG\r\n\x1a\n") or len(payload) != data["bytes"]
            or hashlib.sha256(payload).hexdigest() != data["sha256"]
            or data["captureSource"] != "d3d9_backbuffer" or data["blankFrame"] is not False
            or type(data["nonBlackRatio"]) not in (int, float)
            or not threshold <= data["nonBlackRatio"] <= 1):
        raise ValueError("frame evidence")
    return name


def validate(spec, config):
    validate_sandbox(config)
    targets = spec["targets"]
    if (spec["spec_version"] != "1.0" or spec["game_version"] != "dnf90"
            or not isinstance(targets, list) or not targets or len(set(targets)) != len(targets)
            or not all(re.fullmatch(r"[A-Za-z][A-Za-z0-9_-]{0,20}", t) for t in targets)):
        raise ValueError("targets")
    for key in ("offscreen_park", "mute_audio", "block_foreground_activation"):
        if spec["quiet_policy"].get(key) is not True or config.get("quiet", {}).get(key) is not True:
            raise ValueError("quiet policy")
    ratio = spec["evidence_policy"]["min_non_black_ratio"]
    if type(ratio) not in (float, int) or not .01 <= ratio <= 1:
        raise ValueError("frame threshold")
    dirs = set()
    accounts = set()
    for target in targets:
        exe = Path(config["clients"][target]["exe"]).resolve(strict=True)
        if not exe.is_file() or not (exe.parent/"dnf_autotest_driver.dll").is_file():
            raise ValueError("test client")
        dirs.add(exe.parent)
        accounts.add(spec["fixture"]["accounts"][target].casefold())
    if len(dirs) != len(targets) or len(accounts) != len(targets):
        raise ValueError("shared client identity")
    if set(spec["fixture"]["accounts"]) != set(targets) or set(spec["fixture"]["characters"]) != set(targets):
        raise ValueError("fixtures")
    seen = set()
    if not spec["steps"]:
        raise ValueError("empty script")
    for step in spec["steps"]:
        if not re.fullmatch("[A-Za-z][A-Za-z0-9_-]{0,80}", step["id"]) or step["id"] in seen:
            raise ValueError("step id")
        seen.add(step["id"])
        if not 1 <= step.get("timeout_ms", 10000) <= 180000:
            raise ValueError("step timeout")
        parts = step.get("parallel", [step])
        if not parts or len({part["target"] for part in parts}) != len(parts):
            raise ValueError("parallel target")
        for part in parts:
            action = part["action"]
            params = part["params"]
            if part["target"] not in targets or action not in ("act", "extension", "wait_state", "server", "bind_slots"):
                raise ValueError("step")
            if "frame_delay_ms" in part:
                delay = part["frame_delay_ms"]
                if (action != "extension" or params.get("name") != "s5a3.use_skill"
                        or type(delay) is not int or not 0 <= delay <= 3000):
                    raise ValueError("frame delay")
            if action == "wait_state" and "stable_ms" in params:
                duration = params["stable_ms"]
                if type(duration) is not int or not 0 < duration < step.get("timeout_ms", 10000):
                    raise ValueError("stable interval")
            if action == "extension" and params["name"] not in ACTIONS:
                raise ValueError("unknown extension")
            if action == "act" and params["kind"] not in ("select_character", "confirm_notice"):
                raise ValueError("unknown action")
            if action in ("server", "wait_state") and not (part.get("expect") or "equals" in params):
                raise ValueError("missing assertion")
    for check in spec["assertions"]:
        if not check["expect"] or (check["source"] != "harness.teardown" and
                (not check["source"].startswith("server.") or check["target"] not in targets)):
            raise ValueError("source")
