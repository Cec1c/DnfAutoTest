"""Read-only bindings and M1-A headless-ready contract for S5A9 (DNF 95 x86)."""

from game_automation_framework.contracts import ApiFault
from game_automation_framework.ports import ClientVersion, DriverRead

ADAPTER_STATUS = "headless-ready"
CLIENT_BUILD = "6.3.7.24-x86"
GAME_VERSION = "S5A9"
DEFAULT_PROFILE = "profiles/dnf95/s5a9-base.example.toml"
ACTION_EXTENSIONS = frozenset({"s5a9.craft_recipe_slot"})


def create(config, info):
    if (info.get("driver") != "s5a9" or info.get("build") != CLIENT_BUILD
            or config.get("game_version", GAME_VERSION) != GAME_VERSION):
        raise ApiFault("VERSION_MISMATCH", "Unexpected S5A9 driver identity or build")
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
        name: DriverRead("extension", f"s5a9.{name}", allowed_args=frozenset())
        for name in ("inventory_state", "character_roster") if f"s5a9.{name}" in available
    }
    if "s5a9.inventory_slots" in available:
        reads["inventory_slots"] = DriverRead(
            "extension", "s5a9.inventory_slots", allowed_args=frozenset({"list", "slots"})
        )
    if "s5a9.capture_frame" in available:
        reads["capture_frame"] = DriverRead(
            "extension", "s5a9.capture_frame", allowed_args=frozenset({"name"})
        )
    return ClientVersion(reads=reads, state_fields=fields, sampled_fields=fields)
