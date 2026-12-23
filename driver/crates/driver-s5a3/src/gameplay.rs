//! Explicit test-host operations. Keep mutation outside the framework read port.
use driver_dnf::{ApiVersion, DriverError, DriverResult, Extension};
use serde::Deserialize;
use serde_json::{json, Value};

pub const PACKET: &str = "s5a3.send_packet";
pub const CAST: &str = "s5a3.use_skill";
pub const CHARACTER: &str = "s5a3.character_state";
pub const SKILL: &str = "s5a3.skill_state";
pub const QUEST: &str = "s5a3.quest_state";
pub const CHANNEL: &str = "s5a3.change_channel";
const MAX_PACKET_BYTES: usize = 520;
const OPS: [u16; 29] = [
    5, 6, 7, 16, 25, 28, 29, 31, 34, 36, 42, 44, 50, 51, 52, 53, 55, 57, 132, 260, 331, 332, 447,
    491, 520, 521, 692, 870, 1273,
];

#[derive(Debug)]
#[cfg_attr(not(target_arch = "x86"), allow(dead_code))]
pub enum Request {
    Character,
    Skills(Option<Vec<u32>>),
    Quests(Option<Vec<u32>>),
    Channel(u32),
    Cast(u32, bool),
    Packet(u16, Vec<u8>),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct CastArgs {
    skill_id: u32,
    #[serde(default)]
    require_quick_slot: bool,
}

fn invalid() -> DriverError {
    DriverError::new("invalid_params", "Invalid S5A3 gameplay arguments")
}
fn ids(obj: &Value, name: &str, max: u32) -> DriverResult<Option<Vec<u32>>> {
    if obj == &json!({}) {
        return Ok(None);
    }
    if obj.as_object().is_none_or(|o| o.len() != 1) {
        return Err(invalid());
    }
    let values: Vec<u32> = serde_json::from_value(obj[name].clone()).map_err(|_| invalid())?;
    if values.len() > 512 || values.iter().any(|v| *v > max) {
        return Err(invalid());
    }
    Ok(Some(values))
}

pub fn parse(name: &str, args: Value) -> DriverResult<Request> {
    match name {
        CHARACTER if args == json!({}) => Ok(Request::Character),
        SKILL => Ok(Request::Skills(ids(&args, "skillIds", 511)?)),
        QUEST => Ok(Request::Quests(ids(&args, "questIds", u32::MAX)?)),
        CHANNEL if args.as_object().is_some_and(|v| v.len() == 1) => {
            let id = args["channel_id"]
                .as_u64()
                .filter(|id| (1..=255).contains(id))
                .ok_or_else(invalid)?;
            Ok(Request::Channel(id as u32))
        }
        CAST => {
            let c: CastArgs = serde_json::from_value(args).map_err(|_| invalid())?;
            if !(1..512).contains(&c.skill_id) {
                return Err(invalid());
            }
            Ok(Request::Cast(c.skill_id, c.require_quick_slot))
        }
        PACKET => {
            let op = args["opcode"]
                .as_u64()
                .and_then(|v| u16::try_from(v).ok())
                .ok_or_else(invalid)?;
            if !OPS.contains(&op) || args.as_object().is_none_or(|o| o.len() != 2) {
                return Err(invalid());
            }
            let data = if let Some(hex) = args["hex"].as_str() {
                if hex.len() > MAX_PACKET_BYTES * 2
                    || hex.len() % 2 != 0
                    || !hex.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    return Err(invalid());
                }
                (0..hex.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| invalid()))
                    .collect::<DriverResult<Vec<_>>>()?
            } else {
                serde_json::from_value::<Vec<u8>>(args["payload"].clone()).map_err(|_| invalid())?
            };
            if data.len() > MAX_PACKET_BYTES {
                return Err(invalid());
            }
            Ok(Request::Packet(op, data))
        }
        _ => Err(invalid()),
    }
}

pub struct Bindings {
    pub names: Vec<&'static str>,
    pub dispatch: fn(Request) -> DriverResult<Value>,
}

pub fn schema(name: &str) -> Extension {
    let mut args = json!({"type":"object","additionalProperties":false,"properties":{}});
    let required = match name {
        CHANNEL => {
            args["required"] = json!(["channel_id"]);
            args["properties"] = json!({"channel_id":{"type":"integer","minimum":1,"maximum":255}});
            vec!["dispatched", "channel_id"]
        }
        PACKET => {
            args["required"] = json!(["opcode"]);
            args["oneOf"] = json!([{"required":["hex"]},{"required":["payload"]}]);
            args["properties"] = json!({"opcode":{"type":"integer","enum":OPS},"hex":{"type":"string","pattern":"^([0-9a-fA-F]{2}){0,520}$"},"payload":{"type":"array","maxItems":MAX_PACKET_BYTES,"items":{"type":"integer","minimum":0,"maximum":255}}});
            vec!["dispatched", "opcode"]
        }
        CAST => {
            args["required"] = json!(["skillId"]);
            args["properties"] = json!({"skillId":{"type":"integer","minimum":1,"maximum":511},"requireQuickSlot":{"type":"boolean"}});
            vec!["skillId", "dispatched", "transport"]
        }
        SKILL | QUEST => {
            let skill = name == SKILL;
            args["properties"][if skill { "skillIds" } else { "questIds" }] = json!({"type":"array","maxItems":512,"items":{"type":"integer","minimum":0,"maximum":if skill{511}else{u32::MAX}}});
            if skill {
                vec!["learned", "quickSlots", "cooldowns"]
            } else {
                vec!["active", "cleared"]
            }
        }
        _ => vec!["scene", "channelType", "dungeonId"],
    };
    Extension {
        name: name.into(),
        version: ApiVersion::V1,
        params: args,
        result: json!({"type":"object","required":required}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn channel_only_accepts_directory_id() {
        assert!(parse(CHANNEL, json!({"channel_id":191})).is_ok());
        for bad in [
            json!({"channel_id":0}),
            json!({"channel_id":256}),
            json!({"channel_id":10,"host":"remote.invalid"}),
        ] {
            assert!(parse(CHANNEL, bad).is_err())
        }
    }
    #[test]
    fn strict_packets() {
        for op in OPS {
            assert!(parse(PACKET, json!({"opcode":op,"hex":"ff".repeat(MAX_PACKET_BYTES)})).is_ok());
        }
        for op in [0, 4, 38, 570, 871, 1233, 1274, 65543] {
            assert!(parse(PACKET, json!({"opcode":op,"hex":""})).is_err());
        }
        for bad in [
            json!({"opcode":7,"payload":[-1]}),
            json!({"opcode":7,"hex":"ff".repeat(MAX_PACKET_BYTES + 1)}),
            json!({"opcode":7,"hex":"a"}),
            json!({"opcode":7,"hex":"xx"}),
            json!({"opcode":7,"hex":"","payload":[]}),
        ] {
            assert!(parse(PACKET, bad).is_err());
        }
        assert!(
            matches!(parse(PACKET,json!({"opcode":31,"hex":"1f005D01"})),Ok(Request::Packet(31,v)) if v==[31,0,93,1])
        );
        assert!(
            matches!(parse(PACKET,json!({"opcode":260,"hex":"0000000000"})),Ok(Request::Packet(260,v)) if v==[0,0,0,0,0])
        );
        assert!(
            matches!(parse(PACKET,json!({"opcode":331,"hex":"012e0003020306"})),Ok(Request::Packet(331,v)) if v==[1,46,0,3,2,3,6])
        );
        assert!(
            matches!(parse(PACKET,json!({"opcode":332,"hex":""})),Ok(Request::Packet(332,v)) if v.is_empty())
        );
        assert!(
            matches!(parse(PACKET,json!({"opcode":447,"hex":"00020000".to_owned() + &"ff".repeat(512)})),Ok(Request::Packet(447,v)) if v.len()==516)
        );
        assert!(
            matches!(parse(PACKET,json!({"opcode":870,"hex":"0000000001000000"})),Ok(Request::Packet(870,v)) if v==[0,0,0,0,1,0,0,0])
        );
        assert!(
            matches!(parse(PACKET,json!({"opcode":1273,"hex":""})),Ok(Request::Packet(1273,v)) if v.is_empty())
        );
        for op in [5u16, 6, 692] {
            assert!(matches!(parse(PACKET,json!({"opcode":op,"hex":"00"})),Ok(Request::Packet(got,_)) if got==op));
        }
    }
    #[test]
    fn state_filters_and_cast_are_bounded() {
        assert!(parse(SKILL, json!({"skillIds":[512]})).is_err());
        assert!(parse(QUEST, json!({"questIds":null})).is_err());
        assert!(parse(SKILL, json!({})).is_ok());
        assert!(parse(CAST, json!({"skillId":0})).is_err());
        assert!(parse(CAST, json!({"skillId":31,"force":true})).is_err());
        assert!(matches!(
            parse(CAST, json!({"skillId":31})),
            Ok(Request::Cast(31, false))
        ));
    }
}
