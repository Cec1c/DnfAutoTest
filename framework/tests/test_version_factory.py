from dataclasses import asdict
import re

import pytest

from game_automation_framework.game_packages.dnf.client_versions import create_version, version_module
from game_automation_framework.game_packages.dnf.client_versions.s9a5 import CLIENT_BUILD
from game_automation_framework.contracts import ApiFault
from game_automation_framework.runtime.registry import Registration, Registry


@pytest.fixture
def handshake_fixtures():
    return {
        "complete": {"driver": "mock", "build": "fixture-v1", "capabilities": ["ui.find", "act.set_panel_open"]},
        "partial": {"driver": "mock", "build": "fixture-v1", "capabilities": ["ui.find"]},
        "mismatch": {"driver": "mock", "build": "fixture-v2", "capabilities": ["ui.find"]},
    }


def test_factory_builds_separate_session_bindings(handshake_fixtures):
    config = {"expected_driver": "mock", "expected_build": "fixture-v1"}
    left, right = (create_version(config, handshake_fixtures[fixture]) for fixture in ("complete", "partial"))
    assert left is not right and left.reads is not right.reads
    assert set(asdict(left)["xui_scopes"]) == {"inventory"}
    read = left.reads["inventory_state"]
    assert read.normalize([{"id": "same-local-id"}]) == {"open": True, "windowRef": "same-local-id"}
    assert read.normalize([]) == {"open": False, "windowRef": None}
    assert read.normalize({}) == {"open": None, "windowRef": None}


def test_factory_rejects_mismatched_or_unknown_pair(handshake_fixtures):
    config = {"expected_driver": "mock", "expected_build": "fixture-v1"}
    with pytest.raises(ApiFault, match="build") as mismatch:
        create_version(config, handshake_fixtures["mismatch"])
    assert mismatch.value.code == "VERSION_MISMATCH"
    with pytest.raises(ApiFault) as unknown:
        version_module("unavailable-fixture-driver")
    assert unknown.value.code == "UNSUPPORTED_CAPABILITY"


def test_s9a5_factory_accepts_the_lifecycle_driver_without_gameplay_bindings():
    config = {"expected_driver": "s9a5"}
    info = {"driver": "s9a5", "build": CLIENT_BUILD,
            "capabilities": ["act.close", "state.client_window.ready"]}
    version = create_version(config, info)
    assert version.reads == {}
    assert version.xui_scopes == {}
    ready = "/details/client_window/ready"
    assert ready in version.state_fields and ready in version.sampled_fields
    assert ready not in create_version(config, {**info, "capabilities": []}).state_fields
    roster = create_version(config, {**info, "extensions": [{"name": "s9a5.character_roster"}]})
    assert roster.reads["character_roster"].native_name == "s9a5.character_roster"
    assert "/scene" not in roster.sampled_fields
    bindings = create_version(config, {**info, "extensions": [{"name": "s9a5.action_binding"}]})
    assert bindings.reads["action_binding"].native_name == "s9a5.action_binding"
    assert "/details/character_roster_ready" not in bindings.state_fields
    assert "skill_bar" not in bindings.reads
    skill_bar = create_version(config, {**info, "extensions": [{"name": "s9a5.skill_bar"}]})
    assert skill_bar.reads["skill_bar"].native_name == "s9a5.skill_bar"
    native = create_version(config, {**info, "capabilities": [
        "state.native_scene", "state.dungeon_entry", "state.cinematic", "state.logged_popups",
        "state.position", "state.map_index", "state.last_skill", "state.combat_action_state",
        "state.last_monster_death",
    ]})
    assert {"/scene", "/details/character_roster_ready"} <= native.sampled_fields
    log_fields = {
        "/details/dungeon_entry", "/details/cinematic", "/details/logged_popups", "/details/last_skill",
        "/details/last_monster_death",
    }
    assert log_fields <= native.state_fields and not log_fields & native.sampled_fields
    assert not log_fields & version.state_fields
    coordinates = {"/position", "/position/x", "/position/y"}
    assert coordinates <= native.state_fields and coordinates <= native.sampled_fields
    assert "/details/map_index" in native.state_fields
    assert "/details/combat_action_state" in native.state_fields
    with pytest.raises(ApiFault, match=re.escape(CLIENT_BUILD)):
        create_version(config, {**info, "build": "fixture-incompatible"})


def test_s9a5_warehouse_read_requires_the_matching_driver_extension():
    config = {"expected_driver": "s9a5"}
    info = {"driver": "s9a5", "build": CLIENT_BUILD,
            "capabilities": ["panel.read", "panels.read"]}
    unrelated = create_version(config, {**info, "extensions": [{"name": "fixture_other.warehouse"}]})
    assert "warehouse" not in unrelated.reads
    version = create_version(config, {**info, "extensions": [{"name": "s9a5.warehouse"}]})
    warehouse = version.reads["warehouse"]
    assert (warehouse.method, warehouse.native_name, warehouse.params) == ("extension", "s9a5.warehouse", {})


@pytest.mark.parametrize(("extra", "dependencies", "message"), [
    ({"parameters_schema": {"type": "invalid"}}, (), "registration schema"),
    ({}, (("missing", "1.0"),), "behavior dependencies"),
    ({"completion_contract": {}}, (), "completion contract"),
    ({}, (), "completion check"),
])
def test_composition_validation_rejects_invalid_registration(extra, dependencies, message):
    registry = Registry()
    registry.add("goal", Registration({
        "name": "fixture.goal", "version": "1.0", "parameters_schema": {"type": "object"},
        "completion_contract": {"contract_id": "fixture.goal", "version": "1.0"}, **extra,
    }, lambda *_: None, allowed_behaviors=dependencies))
    with pytest.raises(ValueError, match=message):
        registry.validate()


@pytest.mark.parametrize("alias", ["s5a3", "dnf90"])
def test_s5a3_read_capabilities_are_per_target(alias):
    from game_automation_framework.game_packages.dnf.client_versions import normalize_target
    from game_automation_framework.game_packages.dnf.client_versions.s5a3 import CLIENT_BUILD as build

    config = {"expected_driver": alias, "game_version": alias}
    original = dict(config)
    assert normalize_target(config) == {"expected_driver": "s5a3", "game_version": "S5A3"}
    assert version_module(alias) is version_module("s5a3")
    info = {"driver": "s5a3", "build": build, "capabilities": ["state.client_window.ready", "state.native_scene"]}
    limited = create_version(config, {**info, "session_capabilities": ["state.client_window.ready"]})
    full = create_version(config, {**info, "extensions": [
        {"name": "s5a3.inventory_state"}, {"name": "s5a3.character_roster"}, {"name": "other.warehouse"},
    ]})
    assert limited.reads == {} and "/scene" not in limited.sampled_fields
    assert "/details/client_window/ready" in limited.sampled_fields
    assert set(full.reads) == {"inventory_state", "character_roster"}
    assert "/scene" in full.sampled_fields
    assert full.reads["inventory_state"].allowed_args == frozenset()
    whitebox = create_version(config, {**info, "extensions": [
        {"name": "s5a3.inventory_state"},
        {"name": "s5a3.character_roster"},
        {"name": "s5a3.inventory_slots"},
        {"name": "s5a3.craft_recipe_slot"},
        {"name": "s5a3.capture_frame"},
    ]})
    assert set(whitebox.reads) == {"inventory_state", "character_roster", "inventory_slots", "capture_frame"}
    assert whitebox.reads["inventory_slots"].allowed_args == frozenset({"list", "slots"})
    assert whitebox.reads["capture_frame"].allowed_args == frozenset({"name"})
    assert config == original
    for changed in ({"build": "unknown"}, {"driver": "mock"}, {"driver": "dnf90"}):
        with pytest.raises(ApiFault) as error:
            create_version(config, {**info, **changed})
        assert error.value.code == "VERSION_MISMATCH"


@pytest.mark.parametrize("alias", ["s5a9", "dnf95"])
def test_s5a9_read_capabilities_match_s5a3_contract(alias):
    from game_automation_framework.game_packages.dnf.client_versions import normalize_target
    from game_automation_framework.game_packages.dnf.client_versions.s5a9 import (
        ACTION_EXTENSIONS,
        ADAPTER_STATUS,
        CLIENT_BUILD as build,
        DEFAULT_PROFILE,
    )

    assert ADAPTER_STATUS == "headless-ready"
    assert DEFAULT_PROFILE == "profiles/dnf95/s5a9-base.example.toml"
    assert "s5a9.craft_recipe_slot" in ACTION_EXTENSIONS

    config = {"expected_driver": alias, "game_version": alias}
    original = dict(config)
    assert normalize_target(config) == {"expected_driver": "s5a9", "game_version": "S5A9"}
    assert version_module(alias) is version_module("s5a9")

    info = {
        "driver": "s5a9",
        "build": build,
        "capabilities": ["state.client_window.ready", "state.native_scene", "state.character", "state.position"],
    }
    limited = create_version(config, {**info, "session_capabilities": ["state.client_window.ready"]})
    assert limited.reads == {} and "/scene" not in limited.sampled_fields
    assert "/details/client_window/ready" in limited.sampled_fields
    assert "/details/startup_activations_blocked" in limited.sampled_fields

    full = create_version(config, {**info, "extensions": [
        {"name": "s5a9.inventory_state"},
        {"name": "s5a9.character_roster"},
        {"name": "s5a3.inventory_slots"},
        {"name": "other.warehouse"},
    ]})
    assert set(full.reads) == {"inventory_state", "character_roster"}
    assert {"/scene", "/character", "/position"} <= full.sampled_fields
    assert full.reads["inventory_state"].allowed_args == frozenset()
    assert full.reads["character_roster"].native_name == "s5a9.character_roster"

    whitebox = create_version(config, {**info, "extensions": [
        {"name": "s5a9.inventory_state"},
        {"name": "s5a9.character_roster"},
        {"name": "s5a9.inventory_slots"},
        {"name": "s5a9.craft_recipe_slot"},
        {"name": "s5a9.capture_frame"},
    ]})
    assert set(whitebox.reads) == {"inventory_state", "character_roster", "inventory_slots", "capture_frame"}
    assert whitebox.reads["inventory_slots"].allowed_args == frozenset({"list", "slots"})
    assert whitebox.reads["capture_frame"].allowed_args == frozenset({"name"})
    assert config == original

    for changed in ({"build": "unknown"}, {"build": "preview"}, {"driver": "mock"}, {"driver": "dnf95"}):
        with pytest.raises(ApiFault) as error:
            create_version(config, {**info, **changed})
        assert error.value.code == "VERSION_MISMATCH"
