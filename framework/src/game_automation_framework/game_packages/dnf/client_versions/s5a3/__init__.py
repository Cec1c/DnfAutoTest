"""Read-only bindings for the public S5A3 driver contract."""

from game_automation_framework.contracts import ApiFault
from game_automation_framework.ports import ClientVersion, DriverRead

CLIENT_BUILD = "24.9.12.0-x86"


def create(config, info):
    if (info.get("driver") != "s5a3" or info.get("build") != CLIENT_BUILD
            or config.get("game_version", "S5A3") != "S5A3"):
        raise ApiFault("VERSION_MISMATCH", "Unexpected S5A3 driver identity or build")
    capabilities = set(info.get("capabilities", ()))
    capabilities.intersection_update(info.get("session_capabilities", capabilities))
    fields = set()
    if "state.client_window.ready" in capabilities:
        fields.update((
            "/details/client_window/ready",
            "/details/client_window/visible",
            "/details/client_window/foreground",
            "/details/client_window/onScreen",
            "/details/client_window/foregroundProcess",
            "/details/client_window/visibleOnScreenCount",
            "/details/audio",
            "/details/runtime",
            "/details/startup_activations_blocked",
        ))
    for capability, path in (
        ("state.native_scene", "/scene"),
        ("state.character", "/character"),
        ("state.position", "/position"),
    ):
        if capability in capabilities:
            fields.add(path)
    fields = frozenset(fields)
    available = {ext.get("name") for ext in info.get("extensions", ()) if isinstance(ext, dict)}
    reads = {
        name: DriverRead("extension", f"s5a3.{name}", allowed_args=frozenset())
        for name in ("inventory_state", "character_roster") if f"s5a3.{name}" in available
    }
    for name, args in (("character_state", ()), ("skill_state", ("skillIds",)), ("quest_state", ("questIds",))):
        if f"s5a3.{name}" in available:
            reads[name] = DriverRead("extension", f"s5a3.{name}", allowed_args=frozenset(args))
    if "s5a3.inventory_slots" in available:
        reads["inventory_slots"] = DriverRead(
            "extension", "s5a3.inventory_slots", allowed_args=frozenset({"list", "slots"})
        )
    if "s5a3.capture_frame" in available:
        reads["capture_frame"] = DriverRead(
            "extension", "s5a3.capture_frame", allowed_args=frozenset({"name"})
        )
    return ClientVersion(reads=reads, state_fields=fields, sampled_fields=fields)
