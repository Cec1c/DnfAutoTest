"""Preview adapter metadata and safe guardrails for S5A9 (DNF 95)."""

from game_automation_framework.contracts import ApiFault
from game_automation_framework.ports import ClientVersion, DriverRead

ADAPTER_STATUS = "preview"
GAME_VERSION = "S5A9"
DEFAULT_PROFILE = "profiles/dnf95/s5a9-base.example.toml"


def create(config, info):
    if info.get("driver") != "s5a9" or config.get("game_version", GAME_VERSION) != GAME_VERSION:
        raise ApiFault("VERSION_MISMATCH", "Unexpected S5A9 driver identity or game version")
    profile_path = config.get("profile_path") or config.get("offset_profile")
    capabilities = set(info.get("capabilities", ()))
    capabilities.intersection_update(info.get("session_capabilities", capabilities))
    if not profile_path and not capabilities:
        raise ApiFault(
            "UNSUPPORTED_CAPABILITY",
            "S5A9 (DNF 95) adapter is in preview; configure a calibrated local profile "
            "(see profiles/dnf95/README.md) or target s5a3 (DNF 90)",
            {
                "driver": "s5a9",
                "status": ADAPTER_STATUS,
                "profile_hint": DEFAULT_PROFILE,
            },
        )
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
    reads = {}
    if "s5a9.inventory_slots" in available:
        reads["inventory_slots"] = DriverRead(
            "extension", "s5a9.inventory_slots", allowed_args=frozenset({"list", "slots"})
        )
    if "s5a9.capture_frame" in available:
        reads["capture_frame"] = DriverRead(
            "extension", "s5a9.capture_frame", allowed_args=frozenset({"name"})
        )
    return ClientVersion(reads=reads, state_fields=fields, sampled_fields=fields)
