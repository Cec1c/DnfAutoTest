use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sigscan::{match_at_rva, parse_pattern, scan_rva, Arch, Image, RvaMatch};
use std::{collections::BTreeMap, fs, io::Read, path::Path, sync::OnceLock};

const DEFAULT_PROFILE_TOML: &str =
    include_str!("../../../../profiles/dnf90/s5a3-base.example.toml");
const REQUIRED_SIGNATURES: [&str; 9] = [
    "open_window",
    "close_window",
    "is_visible_chain",
    "confirm_notice",
    "focus_character",
    "enter_character",
    "entry_confirmation",
    "entry_restriction",
    "inv_push_221",
];
const WHITEBOX_SIGNATURES: [&str; 8] = [
    "item_at",
    "item_info_id",
    "net_singleton",
    "net_begin_op",
    "net_write_u8",
    "net_write_u16",
    "net_write_u32",
    "net_flush",
];

const GAMEPLAY: [&str; 25] = [
    "swordman_proc_skill",
    "channel_change_mgr",
    "request_change_channel",
    "channel_find_by_no",
    "char_vt_d18",
    "char_get_skill_mgr",
    "skill_mgr_get_slot_by_id",
    "skill_mgr_find_quick_slot",
    "char_use_skill_job_base",
    "get_effective_scene",
    "set_draw_loading_mode",
    "is_pvp_channel_type",
    "pvp_is_in_match",
    "get_my_char",
    "char_get_state",
    "get_remain_cooltime",
    "char_get_skill_obj",
    "skill_get_level",
    "is_quest_cleared",
    "has_active_quest",
    "char_use_skill",
    "ird_char_use_skill",
    "d3d9_present_frame",
    "d3d9_create_device",
    "quest_mgr_store",
];

fn operands(name: &str) -> &'static [(usize, &'static str)] {
    match name {
        "channel_find_by_no" => &[(14, "channel_list")],
        "get_effective_scene" => &[(11, "scene_override")],
        "set_draw_loading_mode" => &[(114, "draw_loading_cb")],
        "get_my_char" => &[(1, "my_char_active"), (10, "my_char_base")],
        "quest_mgr_store" => &[(26, "quest_manager")],
        "d3d9_create_device" => &[
            (9, "d3d9_device"),
            (14, "d3d9_present_params"),
            (23, "d3d9_hwnd"),
        ],
        "d3d9_present_frame" => &[(53, "d3d9_present_skip")],
        _ => &[],
    }
}

// Require unique code, verified prologues and matching global operands even when
// the preferred RVA matches. A bad optional group must not disable the roster.
fn gameplay(
    profile: &ProfileFile,
    image: &Image<'_>,
    sections: &[&str],
) -> BTreeMap<&'static str, ResolvedSignature> {
    GAMEPLAY
        .into_iter()
        .filter_map(|name| {
            let rule = profile.signatures.get(name)?;
            let pattern = parse_pattern(&rule.pattern).ok()?;
            let prologue = parse_prologue(&rule.prologue)?;
            let RvaMatch::Unique(rva) = scan_rva(image, sections, &pattern) else {
                return None;
            };
            if prologue.is_empty()
                || prologue.len() > 64
                || !match_at_rva(
                    image,
                    rva,
                    &prologue.iter().copied().map(Some).collect::<Vec<_>>(),
                )
            {
                return None;
            }
            for &(at, key) in operands(name) {
                let va = u32::try_from(*profile.globals.extra.get(key)?).ok()?;
                if !match_at_rva(
                    image,
                    rva.checked_add(at as u32)?,
                    &va.to_le_bytes().map(Some),
                ) {
                    return None;
                }
            }
            Some((
                name,
                ResolvedSignature {
                    rva: rva as usize,
                    prologue,
                },
            ))
        })
        .collect()
}

#[derive(Deserialize)]
struct ProfileFile {
    meta: ProfileMeta,
    globals: ProfileGlobals,
    vtables: ProfileVtables,
    signatures: BTreeMap<String, SignatureSpec>,
    #[serde(default)]
    #[allow(dead_code)]
    extensions: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
struct ProfileMeta {
    id: String,
    arch: Arch,
    preferred_image_base: u64,
    scan_sections: Vec<String>,
    #[allow(dead_code)]
    game_version: Option<String>,
    #[allow(dead_code)]
    pe_machine: Option<u32>,
    #[allow(dead_code)]
    pe_optional_magic: Option<u32>,
}

#[derive(Deserialize)]
struct ProfileGlobals {
    #[serde(flatten)]
    extra: BTreeMap<String, u64>,
    window_manager: u64,
    scene_manager: u64,
    scene_byte_table: u64,
    local_player_manager: u64,
}

#[derive(Deserialize)]
struct ProfileVtables {
    #[serde(flatten)]
    extra: BTreeMap<String, u64>,
    inventory: u64,
    character_select: u64,
    town: u64,
    key_notice: u64,
    main_menu_v2: u64,
    popup_message: u64,
}

#[derive(Deserialize)]
struct SignatureSpec {
    hint_va: u64,
    pattern: String,
    prologue: String,
}

#[cfg_attr(not(all(windows, target_arch = "x86")), allow(dead_code))]
#[derive(Clone, Debug)]
pub(crate) struct ResolvedSignature {
    pub rva: usize,
    pub prologue: Vec<u8>,
}

#[cfg_attr(not(all(windows, target_arch = "x86")), allow(dead_code))]
#[derive(Clone, Debug)]
pub(crate) struct WhiteboxOffsets {
    pub item_at: ResolvedSignature,
    pub item_info_id: ResolvedSignature,
    pub net_singleton: ResolvedSignature,
    pub net_begin_op: ResolvedSignature,
    pub net_write_u8: ResolvedSignature,
    pub net_write_u16: ResolvedSignature,
    pub net_write_u32: ResolvedSignature,
    pub net_flush: ResolvedSignature,
}

#[cfg_attr(not(all(windows, target_arch = "x86")), allow(dead_code))]
#[derive(Clone, Debug)]
pub(crate) struct S5a3Offsets {
    pub window_manager: usize,
    pub scene_manager: usize,
    pub scene_byte_table: usize,
    pub local_player_manager: usize,
    pub inventory_vtable: usize,
    pub character_select_vtable: usize,
    pub town_vtable: usize,
    pub key_notice_vtable: usize,
    pub main_menu_v2_vtable: usize,
    pub popup_message_vtable: usize,
    pub open_window: ResolvedSignature,
    pub close_window: ResolvedSignature,
    pub is_visible_chain: ResolvedSignature,
    pub confirm_notice: ResolvedSignature,
    pub focus_character: ResolvedSignature,
    pub enter_character: ResolvedSignature,
    pub entry_confirmation: ResolvedSignature,
    pub entry_restriction: ResolvedSignature,
    pub inv_push_221: ResolvedSignature,
    pub whitebox: Option<WhiteboxOffsets>,
    pub core_code: Vec<std::ops::Range<usize>>,
    pub gameplay: BTreeMap<&'static str, ResolvedSignature>,
    pub globals: BTreeMap<String, usize>,
    pub vtables: BTreeMap<String, usize>,
}

#[cfg_attr(not(all(windows, target_arch = "x86")), allow(dead_code))]
#[derive(Clone, Debug)]
pub(crate) struct ResolutionReport {
    pub arch: &'static str,
    pub profile_id: String,
    pub exe_sha256: Option<String>,
    pub offset_source: &'static str,
    pub matched_signatures: usize,
    pub total_signatures: usize,
    pub matched_whitebox: usize,
    pub total_whitebox: usize,
    pub degraded_reasons: Vec<String>,
    pub offsets: Option<S5a3Offsets>,
}

impl ResolutionReport {
    pub(crate) fn is_ready(&self) -> bool {
        self.offsets.is_some() && self.degraded_reasons.is_empty()
    }

    #[cfg_attr(not(all(windows, target_arch = "x86")), allow(dead_code))]
    pub(crate) fn as_json(&self) -> Value {
        json!({
            "arch": self.arch,
            "profileId": self.profile_id,
            "exeSha256": self.exe_sha256,
            "offsetSource": self.offset_source,
            "matchedSignatures": self.matched_signatures,
            "totalSignatures": self.total_signatures,
            "whiteboxSignatures": self.matched_whitebox,
            "whiteboxTotal": self.total_whitebox,
            "gameplaySignatures": self.offsets.as_ref().map_or(0, |o| o.gameplay.len()),
            "gameplayTotal": GAMEPLAY.len(),
            "gameplayMissing": GAMEPLAY.iter().filter(|name| !self.offsets.as_ref().is_some_and(|o| o.gameplay.contains_key(**name))).collect::<Vec<_>>(),
            "whiteboxReady": self.offsets.as_ref().is_some_and(|o| o.whitebox.is_some()),
            "degradedReasons": self.degraded_reasons,
        })
    }
}

static CURRENT: OnceLock<ResolutionReport> = OnceLock::new();

fn to_rva(va: u64, base: u64) -> Option<usize> {
    let delta = va.checked_sub(base)?;
    usize::try_from(delta).ok()
}

fn parse_prologue(raw: &str) -> Option<Vec<u8>> {
    let parsed = parse_pattern(raw).ok()?;
    parsed.into_iter().collect()
}

fn degraded(
    profile_id: impl Into<String>,
    exe_sha256: Option<String>,
    reasons: Vec<String>,
) -> ResolutionReport {
    ResolutionReport {
        arch: std::env::consts::ARCH,
        profile_id: profile_id.into(),
        exe_sha256,
        offset_source: "degraded",
        matched_signatures: 0,
        total_signatures: REQUIRED_SIGNATURES.len(),
        matched_whitebox: 0,
        total_whitebox: WHITEBOX_SIGNATURES.len(),
        degraded_reasons: reasons,
        offsets: None,
    }
}

pub(crate) fn resolve_from_bytes(
    exe_bytes: &[u8],
    external_profile_toml: Option<&str>,
) -> ResolutionReport {
    let digest = format!("{:x}", Sha256::digest(exe_bytes));
    let is_external = external_profile_toml.is_some();
    let raw_toml = external_profile_toml.unwrap_or(DEFAULT_PROFILE_TOML);
    let profile: ProfileFile = match toml::from_str(raw_toml) {
        Ok(parsed) => parsed,
        Err(_) => {
            return degraded("invalid", Some(digest), vec!["profile:invalid_toml".into()]);
        }
    };
    if profile.meta.arch != Arch::X86 || profile.meta.scan_sections.is_empty() {
        return degraded(
            profile.meta.id,
            Some(digest),
            vec!["profile:unsupported_meta".into()],
        );
    }
    let Some(image) = Image::parse(exe_bytes) else {
        return degraded(
            profile.meta.id,
            Some(digest),
            vec!["pe:invalid_image".into()],
        );
    };
    if image.arch != Arch::X86 {
        return degraded(
            profile.meta.id,
            Some(digest),
            vec!["pe:wrong_architecture".into()],
        );
    }
    let base = profile.meta.preferred_image_base;
    let section_refs: Vec<&str> = profile
        .meta
        .scan_sections
        .iter()
        .map(String::as_str)
        .collect();
    let mut resolved = BTreeMap::new();
    let mut reasons = Vec::new();
    let mut used_sigscan = false;

    for name in REQUIRED_SIGNATURES {
        let Some(spec) = profile.signatures.get(name) else {
            reasons.push(format!("{name}:missing_rule"));
            continue;
        };
        let Ok(pattern) = parse_pattern(&spec.pattern) else {
            reasons.push(format!("{name}:invalid_pattern"));
            continue;
        };
        let Some(prologue) = parse_prologue(&spec.prologue) else {
            reasons.push(format!("{name}:invalid_prologue"));
            continue;
        };
        if let Some(hint_rva) = spec
            .hint_va
            .checked_sub(base)
            .and_then(|v| u32::try_from(v).ok())
        {
            if match_at_rva(&image, hint_rva, &pattern) {
                resolved.insert(
                    name,
                    ResolvedSignature {
                        rva: hint_rva as usize,
                        prologue,
                    },
                );
                continue;
            }
        }
        match scan_rva(&image, &section_refs, &pattern) {
            RvaMatch::Unique(rva) => {
                used_sigscan = true;
                resolved.insert(
                    name,
                    ResolvedSignature {
                        rva: rva as usize,
                        prologue,
                    },
                );
            }
            RvaMatch::Missing => reasons.push(format!("{name}:missing")),
            RvaMatch::Ambiguous => reasons.push(format!("{name}:ambiguous")),
            RvaMatch::MissingSection => reasons.push(format!("{name}:missing_section")),
        }
    }

    let matched = resolved.len();
    if !reasons.is_empty() || matched != REQUIRED_SIGNATURES.len() {
        return ResolutionReport {
            arch: "x86",
            profile_id: profile.meta.id,
            exe_sha256: Some(digest),
            offset_source: "degraded",
            matched_signatures: matched,
            total_signatures: REQUIRED_SIGNATURES.len(),
            matched_whitebox: 0,
            total_whitebox: WHITEBOX_SIGNATURES.len(),
            degraded_reasons: reasons,
            offsets: None,
        };
    }

    let mut wb_resolved = BTreeMap::new();
    for name in WHITEBOX_SIGNATURES {
        let Some(spec) = profile.signatures.get(name) else {
            continue;
        };
        let Ok(pattern) = parse_pattern(&spec.pattern) else {
            continue;
        };
        let Some(prologue) = parse_prologue(&spec.prologue) else {
            continue;
        };
        if let Some(hint_rva) = spec
            .hint_va
            .checked_sub(base)
            .and_then(|v| u32::try_from(v).ok())
        {
            if match_at_rva(&image, hint_rva, &pattern) {
                wb_resolved.insert(
                    name,
                    ResolvedSignature {
                        rva: hint_rva as usize,
                        prologue,
                    },
                );
                continue;
            }
        }
        if let RvaMatch::Unique(rva) = scan_rva(&image, &section_refs, &pattern) {
            wb_resolved.insert(
                name,
                ResolvedSignature {
                    rva: rva as usize,
                    prologue,
                },
            );
        }
    }
    let matched_whitebox = wb_resolved.len();
    let whitebox = (matched_whitebox == WHITEBOX_SIGNATURES.len())
        .then(|| -> Option<WhiteboxOffsets> {
            Some(WhiteboxOffsets {
                item_at: wb_resolved.remove("item_at")?,
                item_info_id: wb_resolved.remove("item_info_id")?,
                net_singleton: wb_resolved.remove("net_singleton")?,
                net_begin_op: wb_resolved.remove("net_begin_op")?,
                net_write_u8: wb_resolved.remove("net_write_u8")?,
                net_write_u16: wb_resolved.remove("net_write_u16")?,
                net_write_u32: wb_resolved.remove("net_write_u32")?,
                net_flush: wb_resolved.remove("net_flush")?,
            })
        })
        .flatten();

    let offsets = (|| -> Option<S5a3Offsets> {
        Some(S5a3Offsets {
            window_manager: to_rva(profile.globals.window_manager, base)?,
            scene_manager: to_rva(profile.globals.scene_manager, base)?,
            scene_byte_table: to_rva(profile.globals.scene_byte_table, base)?,
            local_player_manager: to_rva(profile.globals.local_player_manager, base)?,
            inventory_vtable: to_rva(profile.vtables.inventory, base)?,
            character_select_vtable: to_rva(profile.vtables.character_select, base)?,
            town_vtable: to_rva(profile.vtables.town, base)?,
            key_notice_vtable: to_rva(profile.vtables.key_notice, base)?,
            main_menu_v2_vtable: to_rva(profile.vtables.main_menu_v2, base)?,
            popup_message_vtable: to_rva(profile.vtables.popup_message, base)?,
            open_window: resolved.remove("open_window")?,
            close_window: resolved.remove("close_window")?,
            is_visible_chain: resolved.remove("is_visible_chain")?,
            confirm_notice: resolved.remove("confirm_notice")?,
            focus_character: resolved.remove("focus_character")?,
            enter_character: resolved.remove("enter_character")?,
            entry_confirmation: resolved.remove("entry_confirmation")?,
            entry_restriction: resolved.remove("entry_restriction")?,
            inv_push_221: resolved.remove("inv_push_221")?,
            whitebox,
            core_code: image
                .sections()
                .iter()
                .filter(|sec| sec.name == ".tp3")
                .filter_map(|sec| {
                    let start = sec.virtual_address as usize;
                    Some(start..start.checked_add(sec.data.len())?)
                })
                .collect(),
            gameplay: gameplay(&profile, &image, &section_refs),
            globals: profile
                .globals
                .extra
                .iter()
                .filter_map(|(k, &v)| Some((k.clone(), to_rva(v, base)?)))
                .collect(),
            vtables: profile
                .vtables
                .extra
                .iter()
                .filter_map(|(k, &v)| Some((k.clone(), to_rva(v, base)?)))
                .collect(),
        })
    })();

    let Some(offsets) = offsets else {
        return degraded(
            profile.meta.id,
            Some(digest),
            vec!["profile:invalid_va_range".into()],
        );
    };

    let offset_source = if used_sigscan {
        "sigscan"
    } else if is_external {
        "profile"
    } else {
        "hint"
    };

    ResolutionReport {
        arch: "x86",
        profile_id: profile.meta.id,
        exe_sha256: Some(digest),
        offset_source,
        matched_signatures: matched,
        total_signatures: REQUIRED_SIGNATURES.len(),
        matched_whitebox,
        total_whitebox: WHITEBOX_SIGNATURES.len(),
        degraded_reasons: Vec::new(),
        offsets: Some(offsets),
    }
}

fn read_external_profile(path: &Path) -> Result<String, String> {
    let mut text = String::new();
    let file = fs::File::open(path).map_err(|_| "profile:unreadable".to_owned())?;
    file.take(65537)
        .read_to_string(&mut text)
        .map_err(|_| "profile:unreadable".to_owned())?;
    if text.len() > 65536 {
        return Err("profile:too_large".to_owned());
    }
    Ok(text)
}

#[cfg_attr(not(all(windows, target_arch = "x86")), allow(dead_code))]
pub(crate) fn current() -> &'static ResolutionReport {
    CURRENT.get_or_init(|| {
        let exe_path = match std::env::current_exe() {
            Ok(path) => path,
            Err(_) => return degraded("unknown", None, vec!["exe:path_unavailable".into()]),
        };
        let exe_bytes = match fs::read(&exe_path) {
            Ok(bytes) => bytes,
            Err(_) => return degraded("unknown", None, vec!["exe:unreadable".into()]),
        };
        if let Some(profile_path) = std::env::var_os("DNF_AUTOTEST_PROFILE") {
            let external = match read_external_profile(Path::new(&profile_path)) {
                Ok(text) => text,
                Err(reason) => {
                    let digest = format!("{:x}", Sha256::digest(&exe_bytes));
                    return degraded("external", Some(digest), vec![reason]);
                }
            };
            resolve_from_bytes(&exe_bytes, Some(&external))
        } else {
            resolve_from_bytes(&exe_bytes, None)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(data: &mut [u8], at: usize, value: u32) {
        data[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn build_synthetic_s5a3_exe(shift_bytes: usize, extra_trailing_section: bool) -> Vec<u8> {
        let pe = 0x80usize;
        let opt = pe + 24;
        let table = opt + 224;
        let sec_count = if extra_trailing_section { 3 } else { 2 };
        let core_raw = 0x4000usize;
        let total_file = 0x1000 + core_raw + 0x1000 * (sec_count - 1);
        let mut data = vec![0u8; total_file];
        data[..2].copy_from_slice(b"MZ");
        put(&mut data, 60, pe as u32);
        data[pe..pe + 2].copy_from_slice(b"PE");
        put(&mut data, pe + 4, ((sec_count as u32) << 16) | 0x14c);
        put(&mut data, pe + 20, (2 << 16) | 224);
        put(&mut data, opt, 0x10b);
        put(&mut data, opt + 28, 0x0040_0000);
        put(&mut data, opt + 32, 0x1000);
        put(&mut data, opt + 36, 0x1000);
        put(
            &mut data,
            opt + 56,
            (0x1000 + core_raw + 0x1000 * (sec_count - 1)) as u32,
        );
        put(&mut data, opt + 60, 0x1000);

        let profile: ProfileFile = toml::from_str(DEFAULT_PROFILE_TOML).unwrap();
        let mut cursor = 0x1000 + shift_bytes;
        for name in REQUIRED_SIGNATURES
            .into_iter()
            .chain(WHITEBOX_SIGNATURES)
            .chain(GAMEPLAY)
        {
            let spec = &profile.signatures[name];
            let pat = parse_pattern(&spec.pattern).unwrap();
            for (idx, byte) in pat.iter().enumerate() {
                data[cursor + idx] = byte.unwrap_or(0x90);
            }
            for &(at, key) in operands(name) {
                put(&mut data, cursor + at, profile.globals.extra[key] as u32);
            }
            cursor += 0x80;
        }

        // Section 0: .tp3
        data[table..table + 4].copy_from_slice(b".tp3");
        put(&mut data, table + 8, core_raw as u32);
        put(&mut data, table + 12, 0x1000);
        put(&mut data, table + 16, core_raw as u32);
        put(&mut data, table + 20, 0x1000);

        // Section 1: duplicate .tp3
        let row1 = table + 40;
        data[row1..row1 + 4].copy_from_slice(b".tp3");
        put(&mut data, row1 + 8, 0x1000);
        put(&mut data, row1 + 12, (0x1000 + core_raw) as u32);
        put(&mut data, row1 + 16, 0x1000);
        put(&mut data, row1 + 20, (0x1000 + core_raw) as u32);

        if extra_trailing_section {
            let row2 = table + 80;
            data[row2..row2 + 7].copy_from_slice(b".cftext");
            put(&mut data, row2 + 8, 0x1000);
            put(&mut data, row2 + 12, (0x2000 + core_raw) as u32);
            put(&mut data, row2 + 16, 0x1000);
            put(&mut data, row2 + 20, (0x2000 + core_raw) as u32);
        }
        data
    }

    #[test]
    fn default_profile_resolves_via_sigscan_across_trailing_expansion() {
        let exe = build_synthetic_s5a3_exe(0x80, true);
        let report = resolve_from_bytes(&exe, None);
        assert!(
            report.is_ready(),
            "unexpected reasons: {:?}",
            report.degraded_reasons
        );
        assert_eq!(report.offset_source, "sigscan");
        assert_eq!(report.matched_signatures, REQUIRED_SIGNATURES.len());
        assert_eq!(report.matched_whitebox, WHITEBOX_SIGNATURES.len());
        assert_eq!(report.exe_sha256.as_deref().map(str::len), Some(64));
        let offsets = report.offsets.unwrap();
        assert!(offsets.whitebox.is_some());
        assert_eq!(offsets.open_window.rva, 0x1080);
        assert_eq!(offsets.close_window.rva, 0x1100);
        assert_eq!(offsets.gameplay.len(), GAMEPLAY.len());
    }

    #[test]
    fn optional_operand_drift_and_duplicate_only_disable_affected_probes() {
        let mut exe = build_synthetic_s5a3_exe(0, false);
        let at = 0x1000
            + (REQUIRED_SIGNATURES.len()
                + WHITEBOX_SIGNATURES.len()
                + GAMEPLAY
                    .iter()
                    .position(|&n| n == "get_effective_scene")
                    .unwrap())
                * 0x80;
        exe[at + 11] ^= 1;
        exe.copy_within(at + 128..at + 256, 0x4000);
        let report = resolve_from_bytes(&exe, None);
        assert!(report.is_ready());
        let o = report.offsets.unwrap();
        assert!(o.whitebox.is_some());
        assert!(!o.gameplay.contains_key("get_effective_scene"));
        assert!(!o.gameplay.contains_key("set_draw_loading_mode"));
        assert_eq!(o.gameplay.len(), GAMEPLAY.len() - 2);
    }

    #[test]
    #[ignore = "requires a local test client"]
    fn check_local_profile() {
        let exe = fs::read(std::env::var_os("DAT_LOCAL_TEST_EXE").unwrap()).unwrap();
        let report = resolve_from_bytes(&exe, None);
        println!("{}", report.as_json());
        assert!(report.is_ready());
        assert_eq!(report.offsets.unwrap().gameplay.len(), GAMEPLAY.len());
    }

    #[test]
    fn missing_or_corrupt_profile_degrades_cleanly() {
        let exe = build_synthetic_s5a3_exe(0x0, false);
        let bad = resolve_from_bytes(&exe, Some("not = [valid"));
        assert!(!bad.is_ready());
        assert_eq!(bad.offset_source, "degraded");
        assert_eq!(bad.degraded_reasons, vec!["profile:invalid_toml"]);

        let empty = resolve_from_bytes(b"not a pe", None);
        assert!(!empty.is_ready());
        assert_eq!(empty.offset_source, "degraded");
        assert_eq!(empty.degraded_reasons, vec!["pe:invalid_image"]);
    }
}
