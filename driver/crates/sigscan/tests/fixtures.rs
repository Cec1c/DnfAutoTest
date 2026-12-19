use sha2::{Digest, Sha256};
use sigscan::{Arch, Image, Outcome, Profile};
use std::{fs, process::Command};

fn put(data: &mut [u8], at: usize, value: u32) {
    data[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

const PE: usize = 0x80;
const OPT: usize = PE + 24;
const TABLE: usize = OPT + 224;
fn fixture(wide: bool, expanded: bool) -> Vec<u8> {
    let count = if expanded { 2 } else { 1 };
    let mut data = vec![0; 512 * (1 + count)];
    data[..2].copy_from_slice(b"MZ");
    put(&mut data, 60, PE as u32);
    data[PE..PE + 2].copy_from_slice(b"PE");
    put(
        &mut data,
        PE + 4,
        (count as u32) << 16 | if wide { 0x8664 } else { 0x14c },
    );
    let len = if wide { 240 } else { 224 };
    put(&mut data, PE + 20, (2 << 16) | len);
    put(&mut data, OPT, if wide { 0x20b } else { 0x10b });
    put(&mut data, OPT + 32, 4096);
    put(&mut data, OPT + 36, 512);
    put(&mut data, OPT + 56, (count as u32 + 1) * 4096);
    put(&mut data, OPT + 60, 512);
    for index in 0..count {
        let row = OPT + len as usize + index * 40;
        data[row..row + 5].copy_from_slice(if index == 0 { b".text" } else { b".more" });
        put(&mut data, row + 8, 5);
        put(&mut data, row + 12, 4096 * (index as u32 + 1));
        put(&mut data, row + 16, 512);
        put(&mut data, row + 20, 512 * (index as u32 + 1));
        let start = 512 * (index + 1);
        data[start..start + 5].copy_from_slice(b"AAA42");
        data[start + 5..start + 8].copy_from_slice(b"A42"); // file padding
    }
    data
}

const RULES: &str = include_str!("profile.toml");

#[test]
fn load_an_external_profile() {
    let profile =
        Profile::load(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/profile.toml"))
            .unwrap();
    let data = fixture(false, true);
    assert_eq!(
        profile.inspect(&Image::parse(&data).unwrap())["one"],
        Outcome::Unique
    );
}

#[test]
fn profiles_preserve_unique_evidence_across_expansion() {
    for wide in [false, true] {
        for expanded in [false, true] {
            let data = fixture(wide, expanded);
            let image = Image::parse(&data).unwrap();
            assert_eq!(image.arch, if wide { Arch::X64 } else { Arch::X86 });
            let rules = RULES.replace("x86", if wide { "x64" } else { "x86" });
            let profile = Profile::parse(&rules).unwrap();
            let results = profile.inspect(&image);
            assert_eq!(results["one"], Outcome::Unique);
            assert_eq!(results["none"], Outcome::Missing);
            assert_eq!(results["overlap"], Outcome::Ambiguous);
            let both = Profile::parse(&rules.replace("\".text\"", "\".text\", \".more\"")).unwrap();
            assert_eq!(
                both.inspect(&image)["one"],
                if expanded {
                    Outcome::Ambiguous
                } else {
                    Outcome::MissingSection
                }
            );
            if wide {
                assert_eq!(
                    Profile::parse(RULES).unwrap().inspect(&image)["one"],
                    Outcome::WrongArchitecture
                );
            }
        }
    }
}

#[test]
fn bad_rules_fail_closed() {
    for bad in ["", "??", "+1", "F", "ag", "0x41", "1?", &"00 ".repeat(129)] {
        assert!(Profile::parse(&RULES.replace("41 ?? 32", bad)).is_err());
    }
    for bad in ["", "other = 1\n", "arch = 0\n"] {
        let invalid = if bad.is_empty() {
            String::new()
        } else {
            format!("{bad}{RULES}")
        };
        assert!(Profile::parse(&invalid).is_err());
    }
}

#[test]
fn invalid_offsets_ranges_and_truncations_are_rejected() {
    let valid = fixture(false, true);
    for n in 0..valid.len() {
        assert!(Image::parse(&valid[..n]).is_none());
    }
    for (at, value) in [
        (0, 0),
        (60, u32::MAX),
        (PE, 0),
        (PE + 4, 0),
        (PE + 20, 0),
        (OPT, 0x20b),
        (OPT + 32, 3),
        (OPT + 56, 4096),
        (OPT + 60, 0),
        (OPT + 92, u32::MAX),
        (TABLE + 16, u32::MAX),
        (TABLE + 20, 0),
        (TABLE + 40 + 20, 512),
        (TABLE + 40 + 12, 4096),
    ] {
        let mut bad = valid.clone();
        put(&mut bad, at, value);
        assert!(Image::parse(&bad).is_none());
    }
}

#[test]
fn reject_test_sections_and_indirect_names() {
    for marker in [b".AuToTeS", b"autotest"] {
        let mut bytes = fixture(false, true);
        bytes[TABLE + 40..TABLE + 48].copy_from_slice(marker);
        assert!(Image::parse(&bytes).unwrap().has_test_marker());
    }
    let mut bytes = fixture(false, false);
    bytes[TABLE..TABLE + 8].copy_from_slice(b"/4\0\0\0\0\0\0");
    assert!(Image::parse(&bytes).is_none());
}

#[test]
fn release_guard_compares_the_actual_package_with_the_allowlist() {
    let tmp = std::env::temp_dir().join(format!("fixture-guard-{}", std::process::id()));
    fs::create_dir(&tmp).unwrap();
    let root = tmp.join("stage");
    fs::create_dir(&root).unwrap();
    let list = tmp.join("approved.toml");
    let path = root.join("app.exe");
    let approve = |bytes: &[u8]| {
        let digest = Sha256::digest(bytes);
        fs::write(
            &list,
            format!(
                "[[file]]\npath='app.exe'\nbytes={}\nsha256='{digest:x}'\n",
                bytes.len()
            ),
        )
        .unwrap();
    };
    let accepted = || {
        Command::new(env!("CARGO_BIN_EXE_release-guard"))
            .arg(&root)
            .arg(&list)
            .output()
            .unwrap()
            .status
            .success()
    };
    let mut bytes = fixture(false, false);
    approve(&bytes);
    assert!(!accepted());
    fs::write(&path, &bytes).unwrap();
    assert!(accepted());
    fs::write(root.join("unknown.dll"), &bytes).unwrap();
    assert!(!accepted());
    fs::remove_file(root.join("unknown.dll")).unwrap();
    bytes[512] ^= 1;
    fs::write(&path, &bytes).unwrap();
    assert!(!accepted());
    bytes[TABLE..TABLE + 8].copy_from_slice(b".autotes");
    fs::write(&path, &bytes).unwrap();
    approve(&bytes);
    assert!(!accepted());
    fs::remove_file(path).unwrap();
    fs::remove_file(list).unwrap();
    fs::remove_dir(root).unwrap();
    fs::remove_dir(tmp).unwrap();
}

#[test]
fn duplicate_section_names_and_rva_scan_survive_trailing_expansion() {
    use sigscan::{match_at_rva, parse_pattern, scan_rva, RvaMatch};

    let mut data = vec![0; 512 * 4];
    data[..2].copy_from_slice(b"MZ");
    put(&mut data, 60, PE as u32);
    data[PE..PE + 2].copy_from_slice(b"PE");
    put(&mut data, PE + 4, (3u32 << 16) | 0x14c);
    put(&mut data, PE + 20, (2 << 16) | 224);
    put(&mut data, OPT, 0x10b);
    put(&mut data, OPT + 28, 0x0040_0000);
    put(&mut data, OPT + 32, 4096);
    put(&mut data, OPT + 36, 512);
    put(&mut data, OPT + 56, 4 * 4096);
    put(&mut data, OPT + 60, 512);
    let specs: [(&[u8], &[u8]); 3] = [
        (b".tp3\0\0\0\0", b"\x55\x8b\xec\x6a\xff\x68\x11\x22\x33\x44\x64\xa1"),
        (b".tp3\0\0\0\0", b"\x90\x90\xaa\xbb\xaa\xbb\x90\x90"),
        (b".patch\0\0", b"\x55\x8b\xec\x6a\xff\x68\x11\x22\x33\x44\x64\xa1"),
    ];
    for (index, (name, payload)) in specs.iter().enumerate() {
        let row = TABLE + index * 40;
        data[row..row + 8].copy_from_slice(name);
        put(&mut data, row + 8, payload.len() as u32);
        put(&mut data, row + 12, 4096 * (index as u32 + 1));
        put(&mut data, row + 16, 512);
        put(&mut data, row + 20, 512 * (index as u32 + 1));
        let start = 512 * (index + 1);
        data[start..start + payload.len()].copy_from_slice(payload);
    }
    let image = Image::parse(&data).unwrap();
    assert_eq!(image.image_base, 0x0040_0000);
    assert_eq!(image.sections_named(".tp3").len(), 2);

    let pat = parse_pattern("55 8B EC 6A FF 68 ?? ?? ?? ?? 64 A1").unwrap();
    // Trailing .patch duplicates the bytes, but scanning only core [".tp3", ".text"] stays unique.
    assert_eq!(scan_rva(&image, &[".tp3", ".text"], &pat), RvaMatch::Unique(4096));
    assert!(match_at_rva(&image, 4096, &pat));
    assert!(!match_at_rva(&image, 4097, &pat));

    let dup = parse_pattern("AA BB").unwrap();
    assert_eq!(scan_rva(&image, &[".tp3"], &dup), RvaMatch::Ambiguous);
    let missing = parse_pattern("DE AD BE EF").unwrap();
    assert_eq!(scan_rva(&image, &[".tp3"], &missing), RvaMatch::Missing);
    assert_eq!(scan_rva(&image, &[".text"], &pat), RvaMatch::MissingSection);
}

#[test]
fn s5a9_base_profile_loads_and_scans_uniquely_across_trailing_expansion() {
    use serde::Deserialize;
    use sigscan::{match_at_rva, parse_pattern, scan_rva, RvaMatch};
    use std::collections::BTreeMap;

    #[derive(Deserialize)]
    struct BaseProfile {
        meta: BaseMeta,
        globals: BTreeMap<String, u64>,
        vtables: BTreeMap<String, u64>,
        signatures: BTreeMap<String, BaseSignature>,
        extensions: BaseExtensions,
    }
    #[derive(Deserialize)]
    struct BaseMeta {
        id: String,
        status: String,
        game_version: String,
        executable_name: String,
        arch: Arch,
        pe_machine: u32,
        pe_optional_magic: u32,
        preferred_image_base: u64,
        scan_sections: Vec<String>,
    }
    #[derive(Deserialize)]
    struct BaseSignature {
        hint_va: u64,
        pattern: String,
        prologue: String,
    }
    #[derive(Deserialize)]
    struct BaseExtensions {
        window_entries_offset: u64,
        window_id_limit: u64,
        scene_array_offset: u64,
        roster_row_stride: u64,
        local_player_actor_offset: u64,
        window_class_prefix: String,
    }

    let profile_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../profiles/dnf95/s5a9-base.example.toml");
    let raw = fs::read_to_string(&profile_path).expect("s5a9-base.example.toml must exist");
    let parsed: BaseProfile = toml::from_str(&raw).expect("s5a9-base.example.toml must parse");

    assert_eq!(parsed.meta.id, "dnf95-s5a9-base");
    assert_eq!(parsed.meta.status, "headless-ready");
    assert_eq!(parsed.meta.game_version, "s5a9");
    assert_eq!(parsed.meta.executable_name, "ARAD.exe");
    assert_eq!(parsed.meta.arch, Arch::X86);
    assert_eq!(parsed.meta.pe_machine, 0x014c);
    assert_eq!(parsed.meta.pe_optional_magic, 0x010b);
    assert_eq!(parsed.meta.preferred_image_base, 0x0040_0000);
    assert_eq!(parsed.meta.scan_sections, vec![".text".to_owned()]);

    // Verify required globals, vtables, and structural offset differences vs S5A3.
    for key in [
        "window_manager",
        "scene_manager",
        "scene_byte_table",
        "local_player_manager",
    ] {
        assert!(parsed.globals.get(key).copied().unwrap_or(0) > 0x0040_0000);
    }
    for key in [
        "inventory",
        "character_select",
        "town",
        "key_notice",
        "main_menu_v2",
        "popup_message",
    ] {
        assert!(parsed.vtables.get(key).copied().unwrap_or(0) > 0x0040_0000);
    }
    assert_eq!(parsed.extensions.window_entries_offset, 0x10C);
    assert_eq!(parsed.extensions.window_id_limit, 0x659);
    assert_eq!(parsed.extensions.scene_array_offset, 0xB4);
    assert_eq!(parsed.extensions.roster_row_stride, 0x4D0);
    assert_eq!(parsed.extensions.local_player_actor_offset, 0x6C);
    assert_eq!(parsed.extensions.window_class_prefix, "Dungeon & Fighter 95");

    // Verify all 20 signatures (9 core + 8 whitebox + 3 helpers) parse cleanly and have non-wildcard prologues.
    let expected_sigs = [
        "open_window",
        "close_window",
        "is_visible_chain",
        "confirm_notice",
        "focus_character",
        "enter_character",
        "entry_confirmation",
        "entry_restriction",
        "inv_push_221",
        "item_at",
        "item_info_id",
        "net_singleton",
        "net_begin_op",
        "net_write_u8",
        "net_write_u16",
        "net_write_u32",
        "net_flush",
        "net_write_bytes",
        "is_visible_byte",
        "scene_decode_4b",
    ];
    assert_eq!(parsed.signatures.len(), expected_sigs.len());

    // Build a synthetic x86 PE image with `.text` + trailing `.patch` duplicating the payload,
    // proving `.text`-only scanning uniquely resolves every S5A9 signature even after section expansion.
    let mut text_payload = Vec::new();
    let mut expected_rvas = Vec::new();
    for name in expected_sigs {
        let spec = parsed
            .signatures
            .get(name)
            .unwrap_or_else(|| panic!("missing signature {name}"));
        assert!(spec.hint_va > parsed.meta.preferred_image_base);
        let pattern = parse_pattern(&spec.pattern).expect("valid AOB pattern");
        let prologue = parse_pattern(&spec.prologue).expect("valid prologue");
        assert!(
            prologue.iter().all(Option::is_some),
            "{name} prologue must be concrete bytes"
        );
        // Materialize concrete bytes (using deterministic filler for wildcards) at a 16-byte aligned offset.
        while text_payload.len() % 16 != 0 {
            text_payload.push(0x90);
        }
        let rva = 4096u32 + text_payload.len() as u32;
        for (idx, byte) in pattern.iter().enumerate() {
            text_payload.push(byte.unwrap_or_else(|| {
                prologue
                    .get(idx)
                    .and_then(|b| *b)
                    .unwrap_or(0x42)
            }));
        }
        expected_rvas.push((name, rva, pattern));
    }

    let raw_size = text_payload.len().div_ceil(512) * 512;
    let virt_span = text_payload.len().div_ceil(4096) * 4096;
    let mut data = vec![0u8; 512 + raw_size * 2];
    data[..2].copy_from_slice(b"MZ");
    put(&mut data, 60, PE as u32);
    data[PE..PE + 2].copy_from_slice(b"PE");
    put(&mut data, PE + 4, (2u32 << 16) | 0x14c);
    put(&mut data, PE + 20, (2 << 16) | 224);
    put(&mut data, OPT, 0x10b);
    put(&mut data, OPT + 28, 0x0040_0000);
    put(&mut data, OPT + 32, 4096);
    put(&mut data, OPT + 36, 512);
    put(&mut data, OPT + 56, 4096 + (virt_span as u32) * 2);
    put(&mut data, OPT + 60, 512);

    for (idx, sec_name) in [b".text\0\0\0", b".patch\0\0"].iter().enumerate() {
        let row = TABLE + idx * 40;
        data[row..row + 8].copy_from_slice(*sec_name);
        put(&mut data, row + 8, text_payload.len() as u32);
        put(&mut data, row + 12, 4096 + (virt_span * idx) as u32);
        put(&mut data, row + 16, raw_size as u32);
        put(&mut data, row + 20, (512 + raw_size * idx) as u32);
        let start = 512 + raw_size * idx;
        data[start..start + text_payload.len()].copy_from_slice(&text_payload);
    }

    let image = Image::parse(&data).expect("valid synthetic x86 PE");
    let sections: Vec<&str> = parsed.meta.scan_sections.iter().map(String::as_str).collect();
    for (name, expected_rva, pattern) in &expected_rvas {
        assert_eq!(
            scan_rva(&image, &sections, pattern),
            RvaMatch::Unique(*expected_rva),
            "signature {name} should match uniquely in .text despite trailing .patch"
        );
        assert!(match_at_rva(&image, *expected_rva, pattern));
    }
}
