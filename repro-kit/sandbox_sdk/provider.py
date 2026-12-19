"""Abstract SandboxProvider protocol and loopback safety guard.

Each team member plugs in their own isolated local 90 or 95 test server by
implementing `SandboxProvider` in an ignored local module (never committed to
this shared repository).
"""

from __future__ import annotations

from dataclasses import dataclass, field
from typing import Any, Protocol
from urllib.parse import urlsplit


class LoopbackSafetyError(ValueError):
    """The supplied sandbox configuration is unsafe."""


def assert_loopback_host(host: str) -> str:
    if isinstance(host, str) and host.lower() in {"localhost", "127.0.0.1", "::1"}:
        return host
    raise LoopbackSafetyError("A literal loopback host is required")


def assert_loopback_url(url: str) -> str:
    """Reject ambiguous authorities, credentials and non-local targets without echoing input."""
    if (not isinstance(url, str)
            or any(ord(c) <= 32 or ord(c) == 127 for c in url) or "\\" in url):
        raise LoopbackSafetyError("Invalid local endpoint")
    try:
        parsed = urlsplit(url)
        port = parsed.port
        host = parsed.hostname
    except ValueError:
        raise LoopbackSafetyError("Invalid local endpoint") from None
    if (parsed.scheme not in {"http", "https", "tcp"} or not host
            or parsed.username is not None or port == 0 or parsed.query or parsed.fragment):
        raise LoopbackSafetyError("Invalid local endpoint")
    assert_loopback_host(host)
    authority = f"[{host}]" if ":" in host else host
    if port is not None:
        authority += f":{port}"
    if parsed.netloc.lower() != authority:
        raise LoopbackSafetyError("Ambiguous local endpoint")
    return url


def validate_sandbox(config: dict) -> None:
    safety = config.get("safety")
    bridge = config.get("sandbox_bridge", {})
    if not isinstance(safety, dict) or not isinstance(bridge, dict):
        raise LoopbackSafetyError("Expected sandbox safety settings")
    if set(safety) - {"game_server_host", "game_server_port"}:
        raise LoopbackSafetyError("Unsupported safety option")
    assert_loopback_host(safety.get("game_server_host"))
    port = safety.get("game_server_port")
    if type(port) is not int or not 1 <= port <= 65535:
        raise LoopbackSafetyError("Invalid game server port")
    if type(bridge.get("enabled", False)) is not bool:
        raise LoopbackSafetyError("Invalid bridge setting")
    if bridge.get("enabled"):
        address = assert_loopback_url(bridge.get("base_url"))
        if urlsplit(address).scheme not in {"http", "https"}:
            raise LoopbackSafetyError("Invalid bridge transport")
    quiet = config.get("quiet", {})
    if not isinstance(quiet, dict) or any(quiet.get(key, True) is not True for key in (
        "offscreen_park", "mute_audio", "block_foreground_activation"
    )):
        raise LoopbackSafetyError("Unsafe foreground settings")


@dataclass(frozen=True)
class FixtureReceipt:
    """Authoritative server-side snapshot produced after test fixture setup."""

    fixture_id: str
    game_version: str
    accounts: dict[str, str] = field(default_factory=dict)
    characters: dict[str, dict[str, Any]] = field(default_factory=dict)
    initial_truth: dict[str, Any] = field(default_factory=dict)


class SandboxProvider(Protocol):
    """Minimal contract connecting local 90/95 test servers to repro specs."""

    def health(self) -> dict[str, Any]:
        """Verify the isolated test server and test-fixture API are reachable."""

    def provision(self, fixture_spec: dict[str, Any]) -> FixtureReceipt:
        """Create/reset isolated test accounts, items, locations, and dummies."""

    def query_server_truth(
        self, query_kind: str, params: dict[str, Any]
    ) -> dict[str, Any]:
        """Read authoritative server/DB state (e.g., inventory slots, extra flags)."""

    def cleanup(self, fixture_id: str) -> None:
        """Reset or remove temporary fixture data after a regression run."""


class MockSandboxProvider:
    """Zero-dependency in-memory provider for offline dry runs and unit tests."""

    def __init__(self, game_version: str = "dnf90") -> None:
        self.game_version = game_version
        self._fixtures: dict[str, FixtureReceipt] = {}

    def health(self) -> dict[str, Any]:
        return {"ok": True, "mode": "mock", "game_version": self.game_version}

    def provision(self, fixture_spec: dict[str, Any]) -> FixtureReceipt:
        fixture_id = f"mock-{len(self._fixtures) + 1}"
        receipt = FixtureReceipt(
            fixture_id=fixture_id,
            game_version=self.game_version,
            accounts={"P1": "test_repro_mock_01"},
            characters={"P1": {"name": "MockTester", "level": 90}},
            initial_truth={"spec": fixture_spec},
        )
        self._fixtures[fixture_id] = receipt
        return receipt

    def query_server_truth(
        self, query_kind: str, params: dict[str, Any]
    ) -> dict[str, Any]:
        return {"ok": True, "mode": "mock", "query_kind": query_kind, "params": params}

    def cleanup(self, fixture_id: str) -> None:
        self._fixtures.pop(fixture_id, None)
