"""Local-only multi-client execution. Retry observations, never replay writes."""
import asyncio
import importlib
import json
import tomllib
from pathlib import Path

from .client import Client
from .checks import READS, check_frame, matches, validate


async def together(*coroutines):
    # Join every sibling before closing the controls, even on partial launch.
    results = await asyncio.gather(*coroutines, return_exceptions=True)
    for result in results:
        if isinstance(result, BaseException):
            raise result
    return results


async def read_during_load(read):
    # The client UI thread can be occupied loading a map. The step deadline
    # bounds retries. Never run a dispatch or capture through this helper.
    while True:
        try:
            return await read()
        except Exception as exc:
            if getattr(exc, "code", None) != "dispatch_timeout":
                raise
            await asyncio.sleep(.2)


async def observe(read, expected):
    while True:
        value = await read()
        if matches(value, expected):
            return value
        await asyncio.sleep(.15)


async def server(provider, kind, target, params, expected):
    async def query():
        return await asyncio.to_thread(provider.query_server_truth, kind, {**params, "target": target})
    return await observe(query, expected)


async def enter(client, params, expect):
    while True:
        state = await client.snapshot(False)
        if state["scene"] == "character_select" and state["details"].get("character_roster_ready"):
            roster = await client.extension("s5a3.character_roster", {})
            if params["name"] not in [item["name"] for item in roster["characters"]]:
                raise ValueError("missing test character")
            break
        await asyncio.sleep(.25)
    await client.act(params)
    target_scene = expect.get("scene", "town")
    while True:
        state = await client.snapshot(False)
        if state["scene"] == target_scene and state.get("character") == params["name"]:
            notice = state["details"].get("key_notice_confirmation")
            if notice:
                await client.act({"kind": "click", "node": notice})
            elif not state.get("modal") and client.muted and matches(state, expect):
                return
        await asyncio.sleep(.25)


async def confirm_notice(client, expect):
    clicked = False
    while True:
        state = await read_during_load(client.snapshot)
        notice = state.get("details", {}).get("key_notice_confirmation")
        if notice and not clicked:
            await client.act({"kind": "click", "node": notice})
            clicked = True
        elif not state.get("modal") and matches({"modal": None, **state}, expect):
            return
        await asyncio.sleep(.15)


async def perform(part, client, provider, report, threshold):
    args = part["params"]
    expected = part.get("expect", {})
    action = part["action"]
    if action == "act":
        if args["kind"] == "confirm_notice":
            return await confirm_notice(client, expected)
        return await enter(client, args, expected)
    if action == "wait_state":
        if args["field"] != "/scene":
            raise ValueError("scene required")
        condition = {"scene": args["equals"], **expected}
        if not args.get("stable_ms"):
            return await observe(lambda: read_during_load(client.snapshot), condition)
        history = []
        report["reads"].append({"target": client.name, "name": "wait_state", "transitions": history})
        loop = asyncio.get_running_loop()
        start = loop.time()
        stable = None
        while True:
            snap = await read_during_load(client.snapshot)
            probe = await read_during_load(lambda: client.extension("s5a3.character_state", {}))
            state = (snap["scene"], bool(snap.get("modal")), probe.get("pvpState"))
            if not history or history[-1][1:] != list(state):
                history.append([round((loop.time() - start) * 1000), *state])
            if matches({"modal": None, **snap}, condition) and probe.get("scene") == snap["scene"]:
                stable = stable or loop.time()
                if (loop.time() - stable) * 1000 >= args["stable_ms"]:
                    return
            else:
                stable = None
            await asyncio.sleep(.15)
    if action == "server":
        return await server(provider, args["source"], client.name, args, expected)
    if action == "bind_slots":
        for pair in args["bindings"]:
            payload = await asyncio.to_thread(provider.slot_move, client.name, pair)
            if payload is not None:
                sent = await client.extension("s5a3.send_packet", {"opcode": 28, "hex": payload})
                if sent.get("dispatched") is not True:
                    raise RuntimeError("slot dispatch")
            await server(provider, "server.db_slots", client.name, {}, {"quickSlots": [{"slot": pair["slot"], "skillId": pair["skill_id"]}]})
        return

    name = args["name"]
    params = args.get("args", {})
    if name in READS:
        data = await read_during_load(lambda: client.extension(name, params))
        if name=="s5a3.character_state" and "commandBinding" in data:
            report["reads"].append({"target":client.name,"name":name,"value":{"commandBinding":data["commandBinding"]}})
        if not matches(data,expected):
            data=await observe(lambda:read_during_load(lambda:client.extension(name,params)),expected)
        # Record only public probe fields. Never serialize raw session state or actor names.
        fields = ("commandBinding", "useSkillCount", "lastExecutedSkillId", "scene", "pvpState", "townId", "areaId", "channelType", "isPvpChannel", "dungeonId", "nativeUseSkillReady",
                  "currentAction", "skillTreeIndex", "skillTreeExpanded", "progressAvailable", "active", "cleared",
                  "learned", "cooldowns", "quickSlots",
                  "characters", "isPvpPrivate", "pvpPrivateConvertCur", "pvpPrivateConvertMax",
                  "ui34dVisible", "ui2d6Visible", "ui3beVisible", "ui3bfVisible", "ui174Visible")
        report["reads"].append({"target": client.name, "name": name,
                                "value": {k: data[k] for k in fields if k in data}})
        return
    if name == "s5a3.use_skill":
        await observe(lambda:client.extension("s5a3.character_state",{}),{"currentAction":0})
    result = await client.extension(name, params)
    if name == "s5a3.send_packet" and not matches(result, {"dispatched": True, "opcode": params["opcode"]}):
        raise RuntimeError("dispatch failed")
    if name == "s5a3.change_channel":
        report["reads"].append({"target":client.name,"name":name,"value":{
            k:result[k] for k in ("dispatched","channel_id","reason","entries","channelType") if k in result}})
        if result.get("dispatched") is not True:
            raise RuntimeError("channel unavailable")
        selected = False
        history = []
        report["reads"][-1]["transitions"] = history
        begin = asyncio.get_running_loop().time()
        diagnostic = False
        while True:
            snap = await client.snapshot()
            state = (snap["scene"], bool(snap["details"].get("character_roster_ready")), bool(snap.get("modal")))
            if not history or state != history[-1]:
                history.append(state)
            if not diagnostic and asyncio.get_running_loop().time()-begin>6:
                diagnostic=True
                frame=await client.extension("s5a3.capture_frame",{"name":"channel"})
                if (frame.get("blankFrame") is False and frame.get("captureSource")=="d3d9_backbuffer"
                        and frame.get("nonBlackRatio",0)>=threshold):
                    file=check_frame(client.artifacts,frame,threshold)
                    report["frames"].append({"file":f"{client.name}/{file}","sha256":frame["sha256"],"nonBlackRatio":frame["nonBlackRatio"]})
            if snap["scene"] == "character_select" and snap["details"].get("character_roster_ready") and not selected:
                await client.act({"kind":"select_character","name":client.character})
                selected = True
            if snap["scene"] == part["destination"]:
                break
            await asyncio.sleep(.2)
    if name == "s5a3.use_skill":
        if not matches(result, {"dispatched": True, "skillId": params["skillId"], "transport": "native_skill_command"}):
            raise RuntimeError("cast refused")
        before = result.get("actionBefore")
        if before != 0:
            raise RuntimeError("not idle")
        async def sample():
            return await client.extension("s5a3.character_state", {})
        observed = result.get("actionState")
        while observed in (None, 0):
            observed = (await sample()).get("currentAction")
            if observed in (None, 0):
                await asyncio.sleep(.005)
        sample_until = asyncio.get_running_loop().time() + part.get("frame_delay_ms", 100) / 1000
        telemetry = {"skillId": params["skillId"], "before": before, "action": observed,
                     "samples": 0, "peakCooldown": result.get("cooldownRemainingMs")}
        report["reads"].append({"name": name, "target": client.name, "value": telemetry})
        while True:
            state = await sample()
            telemetry["samples"] += 1
            for key in ("currentAction", "lastExecutedSkillId", "useSkillCount"):
                if key in state:
                    telemetry[key] = state[key]
            skills = await client.extension("s5a3.skill_state", {"skillIds": [params["skillId"]]})
            for row in skills["cooldowns"]:
                if row["skillId"] == params["skillId"] and row.get("remainingMs") is not None:
                    telemetry["peakCooldown"] = max(telemetry["peakCooldown"] or 0, row["remainingMs"])
            if asyncio.get_running_loop().time() >= sample_until:
                break
            await asyncio.sleep(.003)
    if name == "s5a3.capture_frame":
        report["reads"].append({"target": client.name, "name": name, "value": {
            k: result[k] for k in ("file", "width", "height", "captureSource", "nonBlackRatio", "blankFrame", "fallbackReason") if k in result}})
        file = check_frame(client.artifacts, result, threshold)
        report["frames"].append({"file": f"{client.name}/{file}", "sha256": result["sha256"],
                                 "nonBlackRatio": result["nonBlackRatio"]})
    if not matches(result, expected):
        raise ValueError("response assertion")


async def quiet(clients, report, require_udp):
    await together(*(read_during_load(c.snapshot) for c in clients))
    ports = [c.ports for c in clients]
    if require_udp and len(clients) > 1:
        if not all(ports) or len(set.union(*ports)) != sum(map(len, ports)):
            raise RuntimeError("distinct UDP ports required")
    report["quietChecks"] += 1
    report["portCounts"] = [len(p) for p in ports]


def save(output, report):
    output.mkdir(parents=True, exist_ok=True)
    (output/"result.json").write_text(json.dumps(report, indent=2), encoding="utf8")
    status = "PASS" if report["ok"] else "FAIL"
    lines = [f"# DAT · {status}", "", f"Mode: {report['mode']} · Quiet samples: {report['quietChecks']}",
             "", "| Step | Outcome |", "| --- | --- |"]
    lines += [f"| {row['step']} | {row['status']} |" for row in report["steps"]]
    lines += ["", *[f"- [{f['file']}]({f['file']}) · {f['nonBlackRatio']:.2%}" for f in report["frames"]]]
    lines += ["", "Cleanup", "", *[f"- {k} = {v}" for k, v in report["teardown"].items()]]
    (output/"report.md").write_text("\n".join(lines)+"\n", encoding="utf8")


async def run(spec, config, provider, output, factory=Client):
    validate(spec, config)
    clients = {name: factory(name, config, output, provider) for name in spec["targets"]}
    all_clients = list(clients.values())
    for c in all_clients:
        c.character = (spec["fixture"]["characters"][c.name] or {}).get("name")
    report = {"ok": False, "steps": [], "frames": [], "reads": [], "teardown": {}, "quietChecks": 0, "mode": "unknown"}
    receipt = None
    phase = "provision"
    threshold = spec["evidence_policy"]["min_non_black_ratio"]
    try:
        status = await asyncio.to_thread(provider.health)
        if status.get("ok") is not True:
            raise RuntimeError("sandbox not ready")
        report["mode"] = "mock" if status.get("mode") == "mock" else "local"
        receipt = await asyncio.to_thread(provider.provision, spec["fixture"])
        if receipt.game_version != spec["game_version"] or receipt.accounts != spec["fixture"]["accounts"]:
            raise ValueError("fixture receipt")
        phase = "launch"
        await together(*(c.start() for c in all_clients))
        for field in ("pipe", "pid"):
            identities = {getattr(c, field) for c in all_clients}
            if None in identities or len(identities) != len(clients):
                raise RuntimeError("duplicate host")
        for step in spec["steps"]:
            phase = step["id"]
            async with asyncio.timeout(step.get("timeout_ms", 10000)/1000):
                await together(*(perform(part, clients[part["target"]], provider, report, threshold)
                                 for part in step.get("parallel", [step])))
                await quiet(all_clients, report, step.get("require_udp", False))
            report["steps"].append({"step": phase, "status": "PASS"})
        if len(clients) > 1:
            phase = "udp"
            await quiet(all_clients, report, True)
        for i, check in enumerate(spec["assertions"]):
            if check["source"] != "harness.teardown":
                phase = f"server-{i+1}"
                async with asyncio.timeout(10):
                    await server(provider, check["source"], check["target"], {}, check["expect"])
                report["steps"].append({"step": phase, "status": "PASS"})
        report["ok"] = True
    except Exception as exc:
        code = getattr(exc, "code", None)
        known = {"invalid_params", "window_unavailable", "stale_context", "dispatch_timeout", "unsupported", "not_loaded", "capture_failed"}
        reason = code if isinstance(code, str) and code in known else type(exc).__name__
        if isinstance(exc, OSError):
            report["osError"] = exc.errno
            report["connectionLost"] = str(exc) == "driver stream disconnected"
        if phase != "provision":
            report["hostStatus"] = {c.name: c.host_status() for c in all_clients if hasattr(c, "host_status")}
            if any(v["closed"] for v in report["hostStatus"].values()):
                await asyncio.sleep(1)
                report["afterDisconnect"] = {c.name: c.host_status() for c in all_clients if hasattr(c, "host_status")}
        report["steps"].append({"step": phase, "status": reason})
    finally:
        errors = []
        close = await asyncio.gather(*(c.close() for c in all_clients), return_exceptions=True)
        if any(isinstance(r, BaseException) for r in close):
            errors.append("client")
        try:
            await asyncio.to_thread(provider.cleanup, receipt.fixture_id if receipt else "")
        except Exception:
            errors.append("provider")
        try:
            counts = [c.residuals() for c in all_clients]
            keys = ("orphan_pids", "orphan_pipes", "foreground_violations")
            report["teardown"] = dict(zip(keys, map(sum, zip(*counts))))
            if any(report["teardown"].values()) or any(not matches(report["teardown"], a["expect"])
                    for a in spec["assertions"] if a["source"] == "harness.teardown"):
                errors.append("residuals")
        except Exception:
            errors.append("unverified")
        if errors:
            report["ok"] = False
            report["steps"].append({"step": "teardown", "status": ",".join(errors)})
        report["clients"] = {}
        for c in all_clients:
            runtime = getattr(c, "runtime", {})
            report["clients"][c.name] = {
                "muted": getattr(c, "muted", None), "samples": getattr(c, "samples", 0),
                "runtime": {k: runtime[k] for k in ("matchedSignatures", "whiteboxSignatures",
                            "gameplaySignatures", "gameplayTotal", "exeSha256") if k in runtime}}
        save(output, report)
    return report


def command(args):
    import yaml
    spec = yaml.safe_load(args.spec.read_text(encoding="utf-8-sig"))
    config = tomllib.loads(args.sandbox_config.read_text(encoding="utf-8-sig"))
    for key in ("server", "pvf"):
        if path := getattr(args, key, None):
            config[key] = str(path.resolve(strict=True))
    validate(spec, config)
    if args.check:
        print(f"Validated {len(spec['steps'])} steps, no client launched")
        return 0
    if not args.provider or not args.output:
        raise ValueError("explicit local provider and output required")
    module, name = args.provider.split(":")
    provider = getattr(importlib.import_module(module), name)(config)
    report = asyncio.run(run(spec, config, provider, args.output.resolve()))
    print("DAT repro", report["mode"], "PASS" if report["ok"] else "FAIL")
    return 0 if report["ok"] else 1
