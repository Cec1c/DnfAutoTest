use driver_dnf::{
    Action, ActionCapability, ActionEvidence, ActionOutcome, ApiVersion, DnfDriver, DriverError,
    DriverIdentity, DriverInfo, DriverResult, Extension, Panel, Snapshot, StateSampleTimes,
    UiContent, UiNode, DRIVER_API_VERSION,
};
use serde_json::{json, Value};
use std::time::Instant;

const INVENTORY_STATE: &str = "s5a3.inventory_state";
const CHARACTER_ROSTER: &str = "s5a3.character_roster";
const CAPTURE_FRAME: &str = "s5a3.capture_frame";
const INVENTORY_SLOTS: &str = "s5a3.inventory_slots";
const CRAFT_RECIPE_SLOT: &str = "s5a3.craft_recipe_slot";
const NATIVE_UI_UNAVAILABLE: &str = "The S5A3 host has no verified native inventory binding";
const WHITEBOX_UNAVAILABLE: &str =
    "The S5A3 host has no verified whitebox inventory/recipe binding";

#[derive(Clone, Copy)]
pub(super) enum Inventory {
    Closed,
    Open(usize),
}

impl Inventory {
    pub(super) fn is_open(self) -> bool {
        matches!(self, Self::Open(_))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RosterEntry {
    pub name: String,
    pub job: Option<u32>,
    pub grow_type: Option<u32>,
    pub level: Option<u32>,
    pub is_pvp_private: Option<bool>,
}

pub(super) struct NativeUi {
    pub snapshot: fn() -> DriverResult<Snapshot>,
    pub inventory: fn() -> DriverResult<Option<Inventory>>,
    pub set_inventory: fn(bool) -> DriverResult<ActionOutcome>,
    pub roster: fn() -> DriverResult<Vec<RosterEntry>>,
    pub select_character: fn(String) -> DriverResult<ActionOutcome>,
    pub confirm_notice: fn() -> DriverResult<ActionOutcome>,
}

#[cfg_attr(not(all(windows, target_arch = "x86")), allow(dead_code))]
pub(super) struct WhiteboxUi {
    pub inventory_slots: fn(i32, Vec<u32>) -> DriverResult<Vec<(u32, u32)>>,
    pub craft_recipe_slot: fn(u32, u32, u16) -> DriverResult<Value>,
}

pub struct S5a3Driver {
    pub(super) gameplay: Option<super::gameplay::Bindings>,
    close: fn() -> DriverResult<ActionOutcome>,
    window_ready: fn() -> Option<bool>,
    native: Option<NativeUi>,
    whitebox: Option<WhiteboxUi>,
    diagnostics: Option<fn() -> Value>,
    capture: Option<fn(Option<&str>) -> DriverResult<Value>>,
    inventory_object: Option<usize>,
    inventory_generation: u64,
}

const ACTIONS: [ActionCapability; 4] = [
    ActionCapability {
        kind: "close",
        evidence: ActionEvidence::DispatchOnly,
        transport: "window_message",
        scenes: &[],
    },
    ActionCapability {
        kind: "set_panel_open",
        evidence: ActionEvidence::Observed,
        transport: "native_ui",
        scenes: &["town"],
    },
    ActionCapability {
        kind: "select_character",
        evidence: ActionEvidence::DispatchOnly,
        transport: "native_ui",
        scenes: &["character_select"],
    },
    ActionCapability {
        kind: "click",
        evidence: ActionEvidence::DispatchOnly,
        transport: "native_ui",
        scenes: &["town"],
    },
];

pub(super) fn key_notice_ref() -> String {
    format!("s5a3:confirm_key_notice:{}", std::process::id())
}

impl S5a3Driver {
    pub(super) fn new(
        close: fn() -> DriverResult<ActionOutcome>,
        window_ready: fn() -> Option<bool>,
        native: Option<NativeUi>,
    ) -> Self {
        Self {
            close,
            window_ready,
            native,
            whitebox: None,
            gameplay: None,
            diagnostics: None,
            capture: None,
            inventory_object: None,
            inventory_generation: 0,
        }
    }

    #[cfg_attr(not(all(windows, target_arch = "x86")), allow(dead_code))]
    pub(super) fn with_whitebox(mut self, whitebox: Option<WhiteboxUi>) -> Self {
        self.whitebox = whitebox;
        self
    }

    #[cfg_attr(not(all(windows, target_arch = "x86")), allow(dead_code))]
    pub(super) fn with_runtime(
        mut self,
        diagnostics: fn() -> Value,
        capture: Option<fn(Option<&str>) -> DriverResult<Value>>,
    ) -> Self {
        self.diagnostics = Some(diagnostics);
        self.capture = capture;
        self
    }

    fn inventory_view(&mut self) -> Value {
        let inventory = self
            .native
            .as_ref()
            .and_then(|ui| (ui.inventory)().ok().flatten());
        let object = match inventory {
            Some(Inventory::Open(object)) => Some(object),
            _ => None,
        };
        if object != self.inventory_object {
            self.inventory_object = object;
            self.inventory_generation += 1;
        }
        let window_ref = object.map(|_| {
            format!(
                "s5a3:inventory:{}:{}",
                std::process::id(),
                self.inventory_generation
            )
        });
        json!({"open":inventory.map(Inventory::is_open),"windowRef":window_ref})
    }

    fn inventory_node(&mut self) -> Option<UiNode> {
        let sample = self.inventory_view();
        let id = sample["windowRef"].as_str()?.to_owned();
        Some(UiNode {
            id,
            role: "window".into(),
            visible: Some(true),
            ..UiNode::default()
        })
    }
}

fn merge_details(target: &mut Value, extra: Value) {
    if let Value::Object(src) = extra {
        if !target.is_object() {
            *target = json!({});
        }
        if let Value::Object(dst) = target {
            for (k, v) in src {
                if k == "client_window" {
                    if let (Some(Value::Object(dst_cw)), Value::Object(src_cw)) =
                        (dst.get_mut("client_window"), v.clone())
                    {
                        for (ck, cv) in src_cw {
                            dst_cw.entry(ck).or_insert(cv);
                        }
                        continue;
                    }
                }
                dst.entry(k).or_insert(v);
            }
        }
    }
}

impl DnfDriver for S5a3Driver {
    fn identity(&self) -> Option<DriverIdentity> {
        Some(DriverIdentity {
            game_id: "dnf".into(),
            game_version: "S5A3".into(),
            driver_id: "s5a3".into(),
            driver_version: env!("CARGO_PKG_VERSION").into(),
        })
    }

    fn info(&self) -> DriverInfo {
        let mut capabilities = vec!["act.close".into(), "state.client_window.ready".into()];
        let mut extensions = Vec::new();
        if self.native.is_some() {
            capabilities.extend([
                "act.set_panel_open".into(),
                "act.select_character".into(),
                "act.click".into(),
                "ui.read".into(),
                "state.native_scene".into(),
                "state.character".into(),
            ]);
            extensions.push(Extension {
                name: CHARACTER_ROSTER.into(),
                version: ApiVersion::V1,
                params: json!({"type":"object","additionalProperties":false}),
                result: json!({"type":"object","required":["characters"],
                    "properties":{"characters":{"type":"array"}}}),
            });
        }
        extensions.push(Extension {
            name: INVENTORY_STATE.into(),
            version: ApiVersion::V1,
            params: json!({"type":"object","additionalProperties":false}),
            result: json!({"type":"object","required":["open","windowRef"],
                "properties":{"open":{"type":["boolean","null"]},"windowRef":{"type":["string","null"]}}}),
        });
        if self.whitebox.is_some() {
            extensions.push(Extension {
                name: INVENTORY_SLOTS.into(),
                version: ApiVersion::V1,
                params: json!({
                    "type":"object",
                    "additionalProperties":false,
                    "properties":{
                        "list":{"type":"integer"},
                        "slots":{"type":"array","items":{"type":"integer"}}
                    }
                }),
                result: json!({
                    "type":"object",
                    "required":["list","slots"],
                    "properties":{
                        "list":{"type":"integer"},
                        "slots":{"type":"array"}
                    }
                }),
            });
            extensions.push(Extension {
                name: CRAFT_RECIPE_SLOT.into(),
                version: ApiVersion::V1,
                params: json!({
                    "type":"object",
                    "additionalProperties":false,
                    "required":["slot","expectedItemId"],
                    "properties":{
                        "slot":{"type":"integer"},
                        "expectedItemId":{"type":"integer"},
                        "count":{"type":"integer"}
                    }
                }),
                result: json!({
                    "type":"object",
                    "required":["dispatched","opcode","slot","itemId","count"],
                    "properties":{
                        "dispatched":{"type":"boolean"},
                        "opcode":{"type":"integer"},
                        "slot":{"type":"integer"},
                        "itemId":{"type":"integer"},
                        "count":{"type":"integer"}
                    }
                }),
            });
        }
        if let Some(bindings) = &self.gameplay {
            extensions.extend(
                bindings
                    .names
                    .iter()
                    .map(|name| super::gameplay::schema(name)),
            );
        }
        if self.capture.is_some() {
            extensions.push(Extension {
                name: CAPTURE_FRAME.into(),
                version: ApiVersion::V1,
                params: json!({
                    "type":"object",
                    "additionalProperties":false,
                    "properties":{"name":{"type":"string"}}
                }),
                result: json!({
                    "type":"object",
                    "required":["file","format","width","height","bytes","sha256","captureSource","nonBlackRatio","blankFrame"],
                    "properties":{
                        "file":{"type":"string"},
                        "format":{"type":"string"},
                        "width":{"type":"integer"},
                        "height":{"type":"integer"},
                        "bytes":{"type":"integer"},
                        "sha256":{"type":"string"},
                        "captureSource":{"type":"string"},"nonBlackRatio":{"type":"number"},"blankFrame":{"type":"boolean"}
                    }
                }),
            });
        }
        DriverInfo {
            driver: "s5a3".into(),
            build: "24.9.12.0-x86".into(),
            api: DRIVER_API_VERSION,
            capabilities,
            extensions,
        }
    }

    fn action_capabilities(&self) -> &'static [ActionCapability] {
        if self.native.is_some() {
            &ACTIONS
        } else {
            &ACTIONS[..1]
        }
    }

    fn supports_state_sample_times(&self) -> bool {
        true
    }

    fn state(&mut self) -> DriverResult<Snapshot> {
        let mut snapshot = self
            .native
            .as_ref()
            .and_then(|ui| (ui.snapshot)().ok())
            .unwrap_or_else(|| Snapshot {
                scene: "unknown".into(),
                modal: Some("unknown".into()),
                ..Snapshot::default()
            });
        if let Some(diagnostics) = self.diagnostics {
            merge_details(&mut snapshot.details, diagnostics());
        }
        snapshot.details["client_window"]["ready"] = json!((self.window_ready)());
        Ok(snapshot)
    }

    fn state_with_sample_times(
        &mut self,
        _fresh_after: Option<Instant>,
    ) -> DriverResult<(Snapshot, StateSampleTimes)> {
        let sampled_at = Instant::now();
        let snapshot = self.state()?;
        let times = StateSampleTimes {
            client_window: Some(sampled_at),
            scene: self.native.as_ref().map(|_| sampled_at),
            ..StateSampleTimes::default()
        };
        Ok((snapshot, times))
    }

    fn tree(&mut self, parent: Option<&str>) -> DriverResult<Vec<UiNode>> {
        if self.native.is_none() {
            return Err(DriverError::new("unsupported", NATIVE_UI_UNAVAILABLE));
        }
        if let Some(id) = parent {
            self.ui_read(id)?;
            return Ok(Vec::new());
        }
        Ok(self.inventory_node().into_iter().collect())
    }

    fn ui_read(&mut self, node_id: &str) -> DriverResult<UiContent> {
        if let Some(node) = self.inventory_node().filter(|node| node.id == node_id) {
            return Ok(UiContent {
                node,
                ..UiContent::default()
            });
        }
        Err(DriverError::new(
            "stale_node",
            "The S5A3 inventory window is unavailable",
        ))
    }

    fn act(&mut self, action: Action) -> DriverResult<ActionOutcome> {
        match action {
            Action::Close => (self.close)(),
            Action::SetPanelOpen {
                panel: Panel::Inventory,
                open,
            } => {
                let ui = self
                    .native
                    .as_ref()
                    .ok_or_else(|| DriverError::new("unsupported", NATIVE_UI_UNAVAILABLE))?;
                (ui.set_inventory)(open)
            }
            Action::SelectCharacter { name } => {
                let ui = self
                    .native
                    .as_ref()
                    .ok_or_else(|| DriverError::new("unsupported", NATIVE_UI_UNAVAILABLE))?;
                (ui.select_character)(name)
            }
            Action::Click { node } if node == key_notice_ref() => {
                let ui = self
                    .native
                    .as_ref()
                    .ok_or_else(|| DriverError::new("unsupported", NATIVE_UI_UNAVAILABLE))?;
                (ui.confirm_notice)()
            }
            _ => Err(DriverError::new("unsupported", NATIVE_UI_UNAVAILABLE)),
        }
    }

    fn extension(&mut self, name: &str, params: Value) -> DriverResult<Value> {
        if let Some(b) = self.gameplay.as_ref().filter(|b| b.names.contains(&name)) {
            return (b.dispatch)(super::gameplay::parse(name, params)?);
        }
        if name == INVENTORY_SLOTS {
            let wb = self
                .whitebox
                .as_ref()
                .ok_or_else(|| DriverError::new("unsupported", WHITEBOX_UNAVAILABLE))?;
            let obj = params
                .as_object()
                .ok_or_else(|| DriverError::new("invalid_params", "Expected an object"))?;
            for key in obj.keys() {
                if key != "list" && key != "slots" {
                    return Err(DriverError::new(
                        "invalid_params",
                        "Unexpected inventory_slots parameter",
                    ));
                }
            }
            let list = match obj.get("list") {
                None => 0i32,
                Some(v) => match v.as_i64() {
                    Some(0) => 0,
                    Some(3) => 3,
                    _ => {
                        return Err(DriverError::new(
                            "invalid_params",
                            "Supported inventory lists are 0 (main) and 3 (equipped)",
                        ));
                    }
                },
            };
            let slots: Vec<u32> = match obj.get("slots") {
                None => {
                    if list == 3 {
                        (0..=32).collect()
                    } else {
                        (9..=176).collect()
                    }
                }
                Some(Value::Array(arr)) if arr.len() <= 256 => {
                    let mut out = Vec::with_capacity(arr.len());
                    for item in arr {
                        let Some(slot) = item.as_u64().filter(|&s| s <= 255) else {
                            return Err(DriverError::new(
                                "invalid_params",
                                "Each slot must be an integer in 0..=255",
                            ));
                        };
                        out.push(slot as u32);
                    }
                    out
                }
                Some(_) => {
                    return Err(DriverError::new(
                        "invalid_params",
                        "slots must be an array of at most 256 slot indices",
                    ));
                }
            };
            let items: Vec<_> = (wb.inventory_slots)(list, slots)?
                .into_iter()
                .map(|(slot, item_id)| json!({"slot": slot, "itemId": item_id}))
                .collect();
            return Ok(json!({"list": list, "slots": items}));
        }
        if name == CRAFT_RECIPE_SLOT {
            let wb = self
                .whitebox
                .as_ref()
                .ok_or_else(|| DriverError::new("unsupported", WHITEBOX_UNAVAILABLE))?;
            let obj = params
                .as_object()
                .ok_or_else(|| DriverError::new("invalid_params", "Expected an object"))?;
            for key in obj.keys() {
                if key != "slot" && key != "expectedItemId" && key != "count" {
                    return Err(DriverError::new(
                        "invalid_params",
                        "Unexpected craft_recipe_slot parameter",
                    ));
                }
            }
            let slot = obj
                .get("slot")
                .and_then(Value::as_u64)
                .filter(|&s| (9..=255).contains(&s))
                .ok_or_else(|| {
                    DriverError::new("invalid_params", "slot must be an integer in 9..=255")
                })? as u32;
            let expected_item_id = obj
                .get("expectedItemId")
                .and_then(Value::as_u64)
                .filter(|&id| id > 0 && id <= u32::MAX as u64)
                .ok_or_else(|| {
                    DriverError::new("invalid_params", "expectedItemId must be a positive u32")
                })? as u32;
            let count = match obj.get("count") {
                None => 1u16,
                Some(v) => v
                    .as_u64()
                    .filter(|&c| (1..=99).contains(&c))
                    .ok_or_else(|| {
                        DriverError::new("invalid_params", "count must be an integer in 1..=99")
                    })? as u16,
            };
            return (wb.craft_recipe_slot)(slot, expected_item_id, count);
        }
        if name == CAPTURE_FRAME {
            let capture = self.capture.ok_or_else(|| {
                DriverError::new("unsupported", "Offscreen capture is unavailable")
            })?;
            let obj = params
                .as_object()
                .ok_or_else(|| DriverError::new("invalid_params", "Expected an object"))?;
            let label = match obj.len() {
                0 => None,
                1 => Some(obj.get("name").and_then(Value::as_str).ok_or_else(|| {
                    DriverError::new("invalid_params", "Only optional string 'name' allowed")
                })?),
                _ => {
                    return Err(DriverError::new(
                        "invalid_params",
                        "Unexpected capture parameters",
                    ));
                }
            };
            return capture(label);
        }
        if !params.as_object().is_some_and(|object| object.is_empty()) {
            return Err(DriverError::new(
                "invalid_params",
                "Expected an empty object",
            ));
        }
        match name {
            INVENTORY_STATE => Ok(self.inventory_view()),
            CHARACTER_ROSTER => {
                let ui = self
                    .native
                    .as_ref()
                    .ok_or_else(|| DriverError::new("unsupported", NATIVE_UI_UNAVAILABLE))?;
                let rows: Vec<_> = (ui.roster)()?
                    .into_iter()
                    .enumerate()
                    .map(|(slot, entry)| {
                        json!({
                            "slot": slot,
                            "name": entry.name,
                            "job": entry.job,
                            "growType": entry.grow_type,
                            "level": entry.level,
                            "isPvpPrivate": entry.is_pvp_private,
                        })
                    })
                    .collect();
                Ok(json!({"characters":rows}))
            }
            _ => Err(DriverError::new("unsupported", "Unknown S5A3 native read")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU8, Ordering};

    #[test]
    fn missing_native_binding_yields_unknown_and_refuses_dispatch() {
        let mut driver = S5a3Driver::new(
            || {
                Ok(ActionOutcome {
                    status: driver_dnf::ActionPhase::Dispatched,
                    detail: json!({"message":"WM_CLOSE"}),
                })
            },
            || Some(false),
            None,
        );
        assert_eq!(
            driver.action_capabilities()[0].evidence,
            ActionEvidence::DispatchOnly
        );
        assert_eq!(
            driver.info().capabilities,
            ["act.close", "state.client_window.ready"]
        );
        assert_eq!(
            driver.act(Action::Close).unwrap().status,
            driver_dnf::ActionPhase::Dispatched
        );
        assert_eq!(
            driver.extension(INVENTORY_STATE, json!({})).unwrap(),
            json!({"open":null,"windowRef":null})
        );
        assert_eq!(
            driver
                .act(Action::SetPanelOpen {
                    panel: Panel::Inventory,
                    open: true
                })
                .unwrap_err()
                .code,
            "unsupported"
        );
    }

    #[test]
    fn window_readiness_distinguishes_absent_and_unverified() {
        let mut driver = S5a3Driver::new(
            || panic!("state must not dispatch close"),
            || Some(false),
            None,
        );
        assert_eq!(
            driver.state().unwrap().details["client_window"]["ready"],
            false
        );
        driver.window_ready = || Some(true);
        assert_eq!(
            driver.state().unwrap().details["client_window"]["ready"],
            true
        );
        driver.window_ready = || None;
        assert_eq!(
            driver.state().unwrap().details["client_window"]["ready"],
            Value::Null
        );
    }

    #[test]
    fn inventory_read_keeps_unknown_distinct_from_a_closed_window() {
        static SAMPLE: AtomicU8 = AtomicU8::new(0);
        let native = NativeUi {
            snapshot: || unreachable!(),
            inventory: || {
                Ok(match SAMPLE.load(Ordering::Relaxed) {
                    0 => Some(Inventory::Closed),
                    1 => Some(Inventory::Open(42)),
                    _ => None,
                })
            },
            set_inventory: |_| unreachable!(),
            roster: || unreachable!(),
            select_character: |_| unreachable!(),
            confirm_notice: || unreachable!(),
        };
        let mut driver = S5a3Driver::new(|| unreachable!(), || Some(true), Some(native));
        assert_eq!(
            driver.inventory_view(),
            json!({"open":false,"windowRef":null})
        );
        SAMPLE.store(1, Ordering::Relaxed);
        let first = driver.inventory_view();
        assert_eq!(first["open"], true);
        assert_eq!(driver.inventory_view(), first);
        SAMPLE.store(2, Ordering::Relaxed);
        assert_eq!(
            driver.inventory_view(),
            json!({"open":null,"windowRef":null})
        );
        SAMPLE.store(1, Ordering::Relaxed);
        assert_ne!(driver.inventory_view()["windowRef"], first["windowRef"]);
    }

    #[test]
    fn whitebox_inventory_and_craft_validate_params_and_dispatch() {
        let mut bare = S5a3Driver::new(|| unreachable!(), || Some(true), None);
        assert_eq!(
            bare.extension(INVENTORY_SLOTS, json!({})).unwrap_err().code,
            "unsupported"
        );
        assert_eq!(
            bare.extension(
                CRAFT_RECIPE_SLOT,
                json!({"slot": 69, "expectedItemId": 490007866})
            )
            .unwrap_err()
            .code,
            "unsupported"
        );

        let wb = WhiteboxUi {
            inventory_slots: |list, slots| {
                assert_eq!(list, 0);
                assert_eq!(slots, vec![9, 69]);
                Ok(vec![(9, 100312425), (69, 490007866)])
            },
            craft_recipe_slot: |slot, item_id, count| {
                Ok(json!({
                    "dispatched": true,
                    "opcode": 25,
                    "slot": slot,
                    "itemId": item_id,
                    "count": count
                }))
            },
        };
        let mut driver =
            S5a3Driver::new(|| unreachable!(), || Some(true), None).with_whitebox(Some(wb));
        assert_eq!(
            driver
                .extension(INVENTORY_SLOTS, json!({"list": 99}))
                .unwrap_err()
                .code,
            "invalid_params"
        );
        let slots = driver
            .extension(INVENTORY_SLOTS, json!({"list": 0, "slots": [9, 69]}))
            .unwrap();
        assert_eq!(
            slots,
            json!({"list": 0, "slots": [{"slot": 9, "itemId": 100312425}, {"slot": 69, "itemId": 490007866}]})
        );
        assert_eq!(
            driver
                .extension(
                    CRAFT_RECIPE_SLOT,
                    json!({"slot": 2, "expectedItemId": 490007866})
                )
                .unwrap_err()
                .code,
            "invalid_params"
        );
        let crafted = driver
            .extension(
                CRAFT_RECIPE_SLOT,
                json!({"slot": 69, "expectedItemId": 490007866, "count": 1}),
            )
            .unwrap();
        assert_eq!(crafted["dispatched"], true);
        assert_eq!(crafted["opcode"], 25);
        assert_eq!(crafted["slot"], 69);
    }

    #[test]
    fn character_roster_serializes_pvp_private_metadata_without_fabricating_unknowns() {
        let native = NativeUi {
            snapshot: || unreachable!(),
            inventory: || unreachable!(),
            set_inventory: |_| unreachable!(),
            roster: || {
                Ok(vec![
                    RosterEntry {
                        name: "PvpHero".into(),
                        job: Some(0),
                        grow_type: Some(1),
                        level: Some(85),
                        is_pvp_private: Some(true),
                    },
                    RosterEntry {
                        name: "UnknownMeta".into(),
                        job: Some(9),
                        grow_type: Some(0),
                        level: None,
                        is_pvp_private: None,
                    },
                ])
            },
            select_character: |_| unreachable!(),
            confirm_notice: || unreachable!(),
        };
        let mut driver = S5a3Driver::new(|| unreachable!(), || Some(true), Some(native));
        let roster = driver.extension(CHARACTER_ROSTER, json!({})).unwrap();
        assert_eq!(
            roster,
            json!({
                "characters": [
                    {"slot": 0, "name": "PvpHero", "job": 0, "growType": 1, "level": 85, "isPvpPrivate": true},
                    {"slot": 1, "name": "UnknownMeta", "job": 9, "growType": 0, "level": null, "isPvpPrivate": null}
                ]
            })
        );
    }
}
