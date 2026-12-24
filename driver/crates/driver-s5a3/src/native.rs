use super::{
    driver::{Inventory, RosterEntry},
    sigprofile::{self, S5a3Offsets},
};
use std::{mem::size_of, ptr};
use windows_sys::Win32::System::{
    Diagnostics::Debug::ReadProcessMemory, LibraryLoader::GetModuleHandleW,
    Threading::GetCurrentProcess,
};

const IMAGE_BASE: usize = 0x0040_0000;
const INVENTORY: i32 = 221;
const KEY_NOTICE: i32 = 0x2D6;
const UI_PVP_PRIVATE_CREATE: i32 = 0x34D;
const UI_PVP_CONVERT_MAIN: i32 = 0x3BE;
const UI_PVP_CONVERT_CONFIRM: i32 = 0x3BF;
const UI_PVP_CONVERT_GUIDE: i32 = 0x174;
const SECURITY_MANAGER_VA: usize = 0x057F_8A18;
const KEY_NOTICE_TEXT: &str =
    "正在修改当前空格键的快捷键。为了更好的键盘操作，请将设置的功能更改为其它按键。";
const PVP_DOJO_NOTICE_TEXT: &str =
    "请在风铃道场中继续进行修炼。完成所有修炼后，可以获得决斗场经验和奖励。";

#[derive(Clone, Copy)]
pub(super) enum Scene {
    CharacterSelect(usize),
    Town,
    PvpLobby(Option<i32>),
    PvpMatch(i32),
    Dungeon(Option<i32>),
    SelectDungeon,
    SelectChannel,
    Login,
    Loading,
    Unknown,
}

fn offsets() -> Option<&'static S5a3Offsets> {
    sigprofile::current().offsets.as_ref()
}

fn rva(offset: usize) -> usize {
    (unsafe { GetModuleHandleW(ptr::null()) } as usize) + offset
}

fn address(preferred: usize) -> usize {
    rva(preferred - IMAGE_BASE)
}

fn read_bytes(at: usize, bytes: &mut [u8]) -> Option<()> {
    let mut copied = 0;
    let ok = unsafe {
        ReadProcessMemory(
            GetCurrentProcess(),
            at as _,
            bytes.as_mut_ptr().cast(),
            bytes.len(),
            &mut copied,
        )
    };
    (ok != 0 && copied == bytes.len()).then_some(())
}

fn word(at: usize) -> Option<usize> {
    let mut bytes = [0; size_of::<usize>()];
    read_bytes(at, &mut bytes)?;
    Some(usize::from_le_bytes(bytes))
}

fn pointer(at: usize) -> Option<usize> {
    word(at).filter(|&value| value != 0)
}

fn byte(at: usize) -> Option<u8> {
    let mut bytes = [0];
    read_bytes(at, &mut bytes)?;
    Some(bytes[0])
}

fn text(at: usize, limit: usize) -> Option<String> {
    let mut codepoints = Vec::with_capacity(20);
    for index in 0..limit {
        let mut bytes = [0; 2];
        read_bytes(at + index * 2, &mut bytes)?;
        let value = u16::from_le_bytes(bytes);
        if value == 0 {
            return (!codepoints.is_empty())
                .then(|| String::from_utf16(&codepoints).ok())
                .flatten();
        }
        codepoints.push(value);
    }
    None
}

fn matches<const N: usize>(preferred: usize, expected: [u8; N]) -> bool {
    let mut bytes = [0; N];
    read_bytes(address(preferred), &mut bytes).is_some() && bytes == expected
}

fn matches_rva(rva_offset: usize, expected: &[u8]) -> bool {
    if expected.is_empty() || expected.len() > 64 {
        return false;
    }
    let mut bytes = vec![0u8; expected.len()];
    read_bytes(rva(rva_offset), &mut bytes).is_some() && bytes.as_slice() == expected
}

pub(super) fn inventory_binding_matches() -> bool {
    let Some(o) = offsets() else {
        return false;
    };
    matches_rva(o.inv_push_221.rva, &o.inv_push_221.prologue)
        && matches_rva(o.open_window.rva, &o.open_window.prologue)
        && matches_rva(o.close_window.rva, &o.close_window.prologue)
        && matches_rva(o.is_visible_chain.rva, &o.is_visible_chain.prologue)
        && matches(0x008C_FE80, [0x8a, 0x41, 0x60, 0xc3])
        && matches_rva(o.confirm_notice.rva, &o.confirm_notice.prologue)
}

pub(super) fn roster_binding_matches() -> bool {
    let Some(o) = offsets() else {
        return false;
    };
    matches(
        0x037D_F430,
        [0x55, 0x8b, 0xec, 0x8b, 0x45, 0x08, 0x0f, 0xb6, 0x08],
    ) && matches_rva(o.focus_character.rva, &o.focus_character.prologue)
        && matches_rva(o.enter_character.rva, &o.enter_character.prologue)
        && matches_rva(o.entry_confirmation.rva, &o.entry_confirmation.prologue)
        && matches_rva(o.entry_restriction.rva, &o.entry_restriction.prologue)
}

pub(super) fn scene() -> Scene {
    let Some(o) = offsets() else {
        return Scene::Unknown;
    };
    let Some(manager) = pointer(rva(o.scene_manager)) else {
        return Scene::Unknown;
    };
    let mut index = [0u8; 4];
    if read_bytes(manager + 0xAC, &mut index).is_none() {
        return Scene::Unknown;
    }
    for (offset, value) in index.iter_mut().enumerate() {
        let Some(decoded) = byte(rva(o.scene_byte_table) + *value as usize) else {
            return Scene::Unknown;
        };
        *value = decoded.wrapping_sub(offset as u8);
    }
    identify(manager, u32::from_le_bytes(index), o).unwrap_or(Scene::Unknown)
}

impl Scene {
    pub fn name(self) -> &'static str {
        match self {
            Self::CharacterSelect(_) => "character_select",
            Self::Town => "town",
            Self::PvpLobby(_) => "pvp_lobby",
            Self::PvpMatch(_) => "pvp_match",
            Self::Dungeon(_) => "dungeon",
            Self::Loading => "loading",
            Self::SelectDungeon => "select_dungeon",
            Self::SelectChannel => "select_channel",
            Self::Login => "login",
            Self::Unknown => "unknown",
        }
    }
    pub fn dungeon(self) -> Option<i32> {
        if let Self::Dungeon(id) = self {
            id
        } else {
            None
        }
    }
    fn playing(self) -> bool {
        matches!(
            self,
            Self::Town
                | Self::PvpLobby(_)
                | Self::PvpMatch(_)
                | Self::Dungeon(_)
                | Self::SelectDungeon
        )
    }
}

fn is_pvp(kind: usize) -> bool {
    matches!(kind, 4 | 5 | 7..=10 | 13 | 14 | 20 | 24 | 31 | 34 | 35 | 41)
}
fn in_match(state: i32) -> bool {
    matches!(state,2..=4|7..=9|14..=16)
}
fn global(key: &str) -> Option<usize> {
    Some(rva(*offsets()?.globals.get(key)?))
}
fn verified(key: &str) -> Option<usize> {
    let sig = offsets()?.gameplay.get(key)?;
    matches_rva(sig.rva, &sig.prologue).then(|| rva(sig.rva))
}
fn scene_probes() -> bool {
    [
        "get_effective_scene",
        "set_draw_loading_mode",
        "is_pvp_channel_type",
        "pvp_is_in_match",
    ]
    .iter()
    .all(|k| verified(k).is_some())
}

fn identify(manager: usize, mut index: u32, o: &S5a3Offsets) -> Option<Scene> {
    let extended = scene_probes();
    if extended {
        if index == 18 || word(global("draw_loading_cb")?)? != 0 {
            return Some(Scene::Loading);
        }
        let extra = word(global("scene_override")?)?;
        if extra != 0 {
            let vt = pointer(extra)?;
            if [0x0491FFBC, 0x04880704, 0x04836EE4, 0x04D358B4, 0x04771424]
                .into_iter()
                .any(|v| address(v) == vt)
            {
                index = 3;
            }
        }
    }
    let module = |idx, vt| {
        let active = pointer(manager + 0xb0 + idx * 4)?;
        (word(active)? == rva(vt)).then_some(active)
    };
    Some(match index {
        0 => Scene::CharacterSelect(module(0usize, o.character_select_vtable)?),
        1 => {
            module(1, o.town_vtable)?;
            if extended && is_pvp(word(manager + 0xfc8)?) {
                Scene::PvpLobby(None)
            } else {
                Scene::Town
            }
        }
        _ if !extended => return None,
        2 => Scene::SelectDungeon,
        5 => Scene::SelectChannel,
        7 => Scene::Login,
        4 => {
            let pvp = module(4, *o.vtables.get("pvp")?)?;
            let state = word(pvp + 0x78)? as i32;
            if in_match(state) {
                Scene::PvpMatch(state)
            } else {
                Scene::PvpLobby(Some(state))
            }
        }
        3 | 8..=17 | 19..=23 => {
            let main = module(3, *o.vtables.get("main_game")?)?;
            let id = pointer(main + 0x70)
                .and_then(|p| pointer(p + 0xc8))
                .and_then(|p| word(p + 0x19c));
            Scene::Dungeon(id.map(|v| v as i32))
        }
        _ => return None,
    })
}

pub(super) fn character() -> Option<String> {
    if !scene().playing() {
        return None;
    }
    let o = offsets()?;
    let manager = pointer(rva(o.local_player_manager))?;
    let actor = pointer(manager + 0x70)?;
    text(pointer(actor + 0x30)?, 32)
}

pub(super) fn roster_ready(manager: usize) -> bool {
    byte(manager + 0x9c) == Some(1) && byte(manager + 0x10c) == Some(0)
}

fn security_entry(handle: u32) -> Option<u32> {
    let sec_mgr = pointer(address(SECURITY_MANAGER_VA))?;
    let bucket_idx = (handle >> 16) as usize;
    let item_idx = (handle & 0xFFFF) as usize;
    let bucket = pointer(
        sec_mgr
            .checked_add(0x24)?
            .checked_add(bucket_idx.checked_mul(4)?)?,
    )?;
    word(
        bucket
            .checked_add(0x2114)?
            .checked_add(item_idx.checked_mul(4)?)?,
    )
    .map(|v| v as u32)
}

fn decode_safe_u32(enc: u32, entry: u32) -> u32 {
    let key16 = entry & 0xFFFF;
    enc ^ ((key16 << 16) | key16)
}

fn decode_safe_bool(enc: u8, entry: u32) -> Option<bool> {
    let key16 = (entry & 0xFFFF) as u16;
    let check16 = (entry >> 16) as u16;
    let plain = enc ^ (key16 as u8);
    if ((plain as u16) ^ key16) != check16 {
        return None;
    }
    match plain {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

fn read_safe_u32(at: usize) -> Option<u32> {
    let handle = word(at)? as u32;
    let enc = word(at + 4)? as u32;
    let entry = security_entry(handle)?;
    Some(decode_safe_u32(enc, entry))
}

fn read_safe_bool(at: usize) -> Option<bool> {
    let handle = word(at)? as u32;
    let enc = byte(at + 4)?;
    let entry = security_entry(handle)?;
    decode_safe_bool(enc, entry)
}

fn resolve_pvp_private_flag(char_obj_flag: Option<bool>, safe_bool_flag: Option<bool>) -> Option<bool> {
    match (char_obj_flag, safe_bool_flag) {
        (Some(a), Some(b)) if a == b => Some(a),
        (Some(_), Some(_)) => None,
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

pub(super) fn roster(manager: usize) -> Option<Vec<RosterEntry>> {
    if !roster_ready(manager) {
        return None;
    }
    let begin = word(manager + 0xb8)?;
    let end = word(manager + 0xbc)?;
    let rows = end.checked_sub(begin)?;
    if rows % 0x450 != 0 || rows / 0x450 > 400 {
        return None;
    }
    let count = rows / 0x450;
    let char_begin = word(manager + 0xa4).unwrap_or(0);
    let char_end = word(manager + 0xa8).unwrap_or(0);
    let char_count = char_end
        .checked_sub(char_begin)
        .filter(|&span| char_begin != 0 && span % 4 == 0 && span / 4 <= 400)
        .map_or(0, |span| span / 4);
    (0..count)
        .map(|row| {
            let slot = begin + row * 0x450;
            let name = text(pointer(slot)?, 32)?;
            let job = word(slot + 0x04).map(|v| v as u32);
            let grow_type = word(slot + 0x08).map(|v| (v as u32) & 0x0F);
            let level = read_safe_u32(slot + 0x14).filter(|&lv| (1..=255).contains(&lv));
            let char_obj_flag = (row < char_count)
                .then(|| pointer(char_begin + row * 4))
                .flatten()
                .and_then(|obj| byte(obj + 0x115c))
                .and_then(|v| match v {
                    0 => Some(false),
                    1 => Some(true),
                    _ => None,
                });
            let safe_bool_flag = read_safe_bool(slot + 0x3dc);
            let is_pvp_private = resolve_pvp_private_flag(char_obj_flag, safe_bool_flag);
            Some(RosterEntry {
                name,
                job,
                grow_type,
                level,
                is_pvp_private,
            })
        })
        .collect()
}

pub(super) fn select_character(name: &str) -> Option<()> {
    let o = offsets()?;
    let Scene::CharacterSelect(manager) = scene() else {
        return None;
    };
    let windows = pointer(rva(o.window_manager))?;
    for id in [0x404, 0x406, 0x405, 0x2D6] {
        if registered_window(windows, id)?.is_some() {
            return None;
        }
    }
    let rows = roster(manager)?;
    let mut matches = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.name.as_str() == name);
    let (row, _) = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    type Focus = unsafe extern "thiscall" fn(usize, i32);
    type Enter = unsafe extern "thiscall" fn(usize, i32, i32, i32);
    type Guard = unsafe extern "thiscall" fn(usize) -> u8;
    let focus: Focus = unsafe { std::mem::transmute(rva(o.focus_character.rva)) };
    let enter: Enter = unsafe { std::mem::transmute(rva(o.enter_character.rva)) };
    let confirmation: Guard = unsafe { std::mem::transmute(rva(o.entry_confirmation.rva)) };
    let restriction: Guard = unsafe { std::mem::transmute(rva(o.entry_restriction.rva)) };
    if word(manager + 0x108)? != row {
        unsafe { focus(manager, row as i32) };
    }
    if word(manager + 0x108)? != row
        || !roster_ready(manager)
        || unsafe { confirmation(manager) } != 0
        || unsafe { restriction(manager) } != 0
    {
        return None;
    }
    unsafe { enter(manager, row as i32, 0, 0) };
    (byte(manager + 0x10c) == Some(1)).then_some(())
}

pub(super) fn modal() -> Option<bool> {
    let o = offsets()?;
    let manager = pointer(rva(o.window_manager))?;
    let blocking_windows = [
        (1107, o.main_menu_v2_vtable),
        (0x2D6, o.key_notice_vtable),
        (0x4B0, 0x0462_9914 - IMAGE_BASE),
        (0x1E3, o.popup_message_vtable),
    ];
    for (id, vtable_rva) in blocking_windows {
        if let Some(gate) = registered_window(manager, id)? {
            if word(gate)? != rva(vtable_rva) {
                return None;
            }
            if is_visible(pointer(gate + 0x30)?)? {
                return Some(true);
            }
        }
    }
    let native_gate = word(manager + 0xC3BC)?;
    if native_gate != 0 && word(native_gate + 8)? == 1 {
        return Some(true);
    }
    let active_actor = word(address(0x057B_6FB4))?;
    let actor = if active_actor == 0 {
        word(address(0x057B_6FB0))?
    } else {
        active_actor
    };
    let mut checker = address(0x056A_3C50);
    if actor != 0 {
        let vtable = pointer(actor)?;
        if word(vtable + 0xD18)? != address(0x0276_91A0) {
            return None;
        }
        let actor_checker = word(actor + 0x643c)?;
        if actor_checker != 0 {
            checker = actor_checker;
        }
    }
    if word(checker)? != address(0x04D2_63C4) {
        return None;
    }
    Some(word(checker + 0x4c)? != 0)
}

fn expected_notice_text(current: Scene) -> Option<&'static str> {
    match current {
        Scene::Town => Some(KEY_NOTICE_TEXT),
        Scene::PvpLobby(None) => Some(PVP_DOJO_NOTICE_TEXT),
        _ => None,
    }
}

pub(super) fn key_notice(current: Scene) -> Option<usize> {
    let expected = expected_notice_text(current);
    let char_select_single_ok = matches!(current, Scene::CharacterSelect(_));
    if expected.is_none() && !char_select_single_ok {
        return None;
    }
    let o = offsets()?;
    let manager = pointer(rva(o.window_manager))?;
    let window = registered_window(manager, KEY_NOTICE)??;
    let vtable = pointer(window)?;
    if vtable != rva(o.key_notice_vtable)
        || word(vtable + 0x7c)? != rva(o.confirm_notice.rva)
        || word(window + 0x1b8)? != 0
        || !is_visible(pointer(window + 0x30)?)?
    {
        return None;
    }
    let button = pointer(window + 0x1b0)?;
    if !is_visible(button)? || byte(button + 0x61)? == 0 {
        return None;
    }
    let Some(expected) = expected else {
        return Some(window);
    };
    let wrapper = pointer(window + 0x38)?;
    let lines = pointer(wrapper + 0x3bc)?;
    let start = pointer(lines + 0x10)?;
    let size = word(lines + 0x14)?.checked_sub(start)?;
    if size == 0 || size % 4 != 0 || size > 40 {
        return None;
    }
    let body = (0..size / 4)
        .map(|line| {
            let object = pointer(start + line * 4)?;
            text(pointer(object + 0x18)?, 100)
        })
        .collect::<Option<String>>()?;
    body.chars()
        .filter(|ch| !ch.is_whitespace())
        .eq(expected.chars())
        .then_some(window)
}

pub(super) fn confirm_key_notice(current: Scene) -> Option<()> {
    let o = offsets()?;
    let window = key_notice(current)?;
    type Confirm = unsafe extern "thiscall" fn(usize);
    let confirm: Confirm = unsafe { std::mem::transmute(rva(o.confirm_notice.rva)) };
    unsafe { confirm(window) };
    Some(())
}

// The manager retains live objects by native window ID. A complete empty vector
// proves absence. A retained object is tested for visibility through its XUI parents.
fn registered_window(manager: usize, id: i32) -> Option<Option<usize>> {
    let entries = manager + 0x104 + 20 * id as usize;
    let begin = word(entries + 4)?;
    let end = word(entries + 8)?;
    let capacity = word(entries + 12)?;
    if !(begin <= end && end <= capacity) || (begin == 0 && capacity != 0) {
        return None;
    }
    match end - begin {
        0 => Some(None),
        4 => Some(Some(pointer(begin)?)),
        _ => None,
    }
}

fn ui_visible(manager: usize, id: i32) -> Option<bool> {
    let entries = manager + 0x104 + 20 * id as usize;
    let begin = word(entries + 4)?;
    let end = word(entries + 8)?;
    let capacity = word(entries + 12)?;
    if !(begin <= end && end <= capacity) || (begin == 0 && capacity != 0) {
        return None;
    }
    let span = end - begin;
    if span % 4 != 0 || span > 64 {
        return None;
    }
    for at in (begin..end).step_by(4) {
        let window = pointer(at)?;
        let root = pointer(window + 0x30)?;
        if is_visible(root)? {
            return Some(true);
        }
    }
    Some(false)
}

pub(super) fn packet_allowed_under_expected_ui(op: u16) -> bool {
    let Some(o) = offsets() else {
        return false;
    };
    let Some(wm) = pointer(rva(o.window_manager)) else {
        return false;
    };
    for id in [1107, KEY_NOTICE, 0x4B0, 0x1E3] {
        if ui_visible(wm, id) != Some(false) {
            return false;
        }
    }
    match (op, scene()) {
        (5, Scene::CharacterSelect(_)) => ui_visible(wm, UI_PVP_PRIVATE_CREATE) == Some(true),
        (1273, Scene::PvpLobby(_)) => {
            ui_visible(wm, UI_PVP_CONVERT_MAIN) == Some(true)
                || ui_visible(wm, UI_PVP_CONVERT_CONFIRM) == Some(true)
        }
        _ => false,
    }
}

fn is_visible(mut control: usize) -> Option<bool> {
    for _ in 0..32 {
        match byte(control + 0x60)? {
            0 => return Some(false),
            1 => {}
            _ => return None,
        }
        let parent = word(control + 0x84)?;
        let owner = word(control + 0x88)?;
        if parent == 0 && owner == 0 {
            return Some(true);
        }
        if parent == 0 || owner == 0 || word(owner + 4)? == 0 {
            return None;
        }
        control = parent;
    }
    None
}

pub(super) fn inventory() -> Option<Inventory> {
    let o = offsets()?;
    let manager = pointer(rva(o.window_manager))?;
    let Some(window) = registered_window(manager, INVENTORY)? else {
        return Some(Inventory::Closed);
    };
    if word(window)? != rva(o.inventory_vtable) {
        return None;
    }
    let root = pointer(window + 0x30)?;
    if is_visible(root)? {
        Some(Inventory::Open(window))
    } else {
        Some(Inventory::Closed)
    }
}

// Only call after checking the matching executable and sampling the action
// preconditions on this window thread. Closing is committed at the next UI tick.
pub(super) fn change_inventory(open: bool) -> Option<()> {
    let o = offsets()?;
    let manager = pointer(rva(o.window_manager))?;
    if open {
        type Open = unsafe extern "thiscall" fn(usize, i32, i32, i32) -> usize;
        let call: Open = unsafe { std::mem::transmute(rva(o.open_window.rva)) };
        unsafe { call(manager, INVENTORY, 0, 0) };
    } else {
        type Close = unsafe extern "thiscall" fn(usize, i32, i32, i32) -> i32;
        let call: Close = unsafe { std::mem::transmute(rva(o.close_window.rva)) };
        unsafe { call(manager, INVENTORY, -1, 0) };
    }
    Some(())
}

pub(super) fn whitebox_binding_matches() -> bool {
    let Some(wb) = offsets().and_then(|o| o.whitebox.as_ref()) else {
        return false;
    };
    matches_rva(wb.item_at.rva, &wb.item_at.prologue)
        && matches_rva(wb.item_info_id.rva, &wb.item_info_id.prologue)
        && matches_rva(wb.net_singleton.rva, &wb.net_singleton.prologue)
        && matches_rva(wb.net_begin_op.rva, &wb.net_begin_op.prologue)
        && matches_rva(wb.net_write_u8.rva, &wb.net_write_u8.prologue)
        && matches_rva(wb.net_write_u16.rva, &wb.net_write_u16.prologue)
        && matches_rva(wb.net_write_u32.rva, &wb.net_write_u32.prologue)
        && matches_rva(wb.net_flush.rva, &wb.net_flush.prologue)
}

pub(super) fn inventory_slot_item_id(list: i32, slot: u32) -> Option<Option<u32>> {
    if !matches!(scene(), Scene::Town) {
        return None;
    }
    let wb = offsets()?.whitebox.as_ref()?;
    type ItemAt = unsafe extern "C" fn(i32, u32) -> usize;
    type GetInfo = unsafe extern "thiscall" fn(usize) -> usize;
    type InfoId = unsafe extern "thiscall" fn(usize) -> u32;
    let item_at: ItemAt = unsafe { std::mem::transmute(rva(wb.item_at.rva)) };
    let info_id: InfoId = unsafe { std::mem::transmute(rva(wb.item_info_id.rva)) };
    let item = unsafe { item_at(list, slot) };
    if item == 0 {
        return Some(None);
    }
    let vtable = pointer(item)?;
    let get_info_addr = pointer(vtable + 0x28)?;
    let get_info: GetInfo = unsafe { std::mem::transmute(get_info_addr) };
    let info = unsafe { get_info(item) };
    if info == 0 {
        return None;
    }
    // Validate the info object's ID security header is readable before calling getter.
    let _ = pointer(info)?;
    let id = unsafe { info_id(info + 0x14) };
    Some(if id == 0 { None } else { Some(id) })
}

pub(super) fn inventory_slots(list: i32, slots: &[u32]) -> Option<Vec<(u32, u32)>> {
    if !matches!(scene(), Scene::Town) {
        return None;
    }
    let mut found = Vec::new();
    for &slot in slots {
        if let Some(id) = inventory_slot_item_id(list, slot)? {
            found.push((slot, id));
        }
    }
    Some(found)
}

pub(super) fn craft_recipe_slot(slot: u32, expected_item_id: u32, count: u16) -> Option<()> {
    if !matches!(scene(), Scene::Town) || count == 0 || count > 99 {
        return None;
    }
    if inventory_slot_item_id(0, slot)? != Some(expected_item_id) {
        return None;
    }
    let wb = offsets()?.whitebox.as_ref()?;
    type NetSingleton = unsafe extern "C" fn() -> usize;
    type BeginOp = unsafe extern "thiscall" fn(usize, u32);
    type WriteU8 = unsafe extern "thiscall" fn(usize, u8) -> u32;
    type WriteU16 = unsafe extern "thiscall" fn(usize, u16) -> u32;
    type WriteU32 = unsafe extern "thiscall" fn(usize, u32) -> u32;
    type Flush = unsafe extern "C" fn();

    let net_singleton: NetSingleton = unsafe { std::mem::transmute(rva(wb.net_singleton.rva)) };
    let begin_op: BeginOp = unsafe { std::mem::transmute(rva(wb.net_begin_op.rva)) };
    let write_u8: WriteU8 = unsafe { std::mem::transmute(rva(wb.net_write_u8.rva)) };
    let write_u16: WriteU16 = unsafe { std::mem::transmute(rva(wb.net_write_u16.rva)) };
    let write_u32: WriteU32 = unsafe { std::mem::transmute(rva(wb.net_write_u32.rva)) };
    let flush: Flush = unsafe { std::mem::transmute(rva(wb.net_flush.rva)) };

    let net = unsafe { net_singleton() };
    if net == 0 || byte(net + 8)? == 0 {
        return None;
    }
    unsafe {
        begin_op(net, 25);
        let n1 = net_singleton();
        write_u32(n1, slot);
        let n2 = net_singleton();
        write_u8(n2, 0);
        let n3 = net_singleton();
        write_u16(n3, count);
        let n4 = net_singleton();
        write_u8(n4, 0);
        let n5 = net_singleton();
        write_u8(n5, 1);
        flush();
    }
    Some(())
}

use super::gameplay::{self, Request};
use serde_json::{json, Value};
fn loopback() -> bool {
    std::env::var("DNF_AUTOTEST_HOST_MODE").as_deref() == Ok("loopback_only")
}

pub(super) fn available() -> Vec<&'static str> {
    let mut names = Vec::new();
    if !loopback() {
        return names;
    }
    if whitebox_binding_matches() {
        names.push(gameplay::PACKET)
    }
    if !scene_probes() {
        return names;
    }
    names.push(gameplay::CHARACTER);
    if [
        "channel_change_mgr",
        "request_change_channel",
        "channel_find_by_no",
    ]
    .iter()
    .all(|key| verified(key).is_some())
    {
        names.push(gameplay::CHANNEL);
    }
    if verified("quest_mgr_store").is_some()
        && verified("has_active_quest").is_some()
        && verified("is_quest_cleared").is_some()
    {
        names.push(gameplay::QUEST);
    }
    if [
        "get_my_char",
        "char_get_skill_obj",
        "skill_get_level",
        "get_remain_cooltime",
    ]
    .iter()
    .all(|key| verified(key).is_some())
    {
        names.push(gameplay::SKILL);
        if verified("swordman_proc_skill").is_some()
            && verified("char_use_skill").is_some()
            && verified("ird_char_use_skill").is_some()
        {
            names.push(gameplay::CAST)
        }
    }
    names
}

fn actor() -> Option<usize> {
    verified("get_my_char")?;
    let active = word(global("my_char_active")?)?;
    let a = if active != 0 {
        active
    } else {
        pointer(global("my_char_base")?)?
    };
    let vt = pointer(a)?;
    (word(vt + 0xec)? == verified("char_get_state")?
        && word(vt + 0xd18)? == verified("char_vt_d18")?
        && word(vt + 0xd1c)? == verified("char_get_skill_mgr")?)
    .then_some(a)
}
fn cast_target(a: usize) -> Option<usize> {
    verified("char_use_skill")?;
    verified("ird_char_use_skill")?;
    verified("char_use_skill_job_base")?;
    let target = pointer(pointer(a)? + 0xc60)?;
    let relative = target.checked_sub(rva(0))?;
    const WRAPPERS: [usize; 11] = [
        0x0244E390, 0x01BDAC00, 0x00D930C0, 0x0164E9F0, 0x02E01BD0, 0x02E31B20, 0x02FE6C80,
        0x021DA5A0, 0x02E2B3B0, 0x0275DBE0, 0x027E2DD0,
    ];
    if !offsets()?
        .core_code
        .iter()
        .any(|range| range.contains(&relative))
        || !WRAPPERS.into_iter().any(|va| address(va) == target)
    {
        return None;
    }
    Some(target)
}
fn tree(a: usize) -> Option<usize> {
    word(a + 0x5d74).filter(|&t| t < 2)
}
fn skill_tree_expanded(a: usize) -> Option<bool> {
    byte(a + 0x5d78).map(|v| v != 0)
}
fn command_target(a: usize) -> Option<usize> {
    let table = pointer(a)?;
    if table != address(0x04B6CF04) || cast_target(a)? != address(0x021DA5A0) {
        return None;
    }
    let target = pointer(table + 0xe0c)?;
    (target == verified("swordman_proc_skill")?).then_some(target)
}
fn action(a: usize) -> Option<i32> {
    let get = verified("char_get_state")?;
    if pointer(pointer(a)? + 0xec)? != get {
        return None;
    }
    let state: unsafe extern "thiscall" fn(usize) -> i32 = unsafe { std::mem::transmute(get) };
    Some(unsafe { state(a) })
}
fn character_state(current: Scene) -> Option<Value> {
    let o = offsets()?;
    let manager = pointer(rva(o.scene_manager))?;
    let channel = word(manager + 0xfc8)?;
    let pvp = match current {
        Scene::PvpMatch(v) | Scene::PvpLobby(Some(v)) => Some(v),
        _ => None,
    };
    let wm = pointer(rva(o.window_manager));
    let ui_flag = |id: i32| wm.and_then(|m| ui_visible(m, id));
    let mut result = json!({
        "scene": current.name(),
        "channelType": channel,
        "isPvpChannel": is_pvp(channel),
        "pvpState": pvp,
        "dungeonId": current.dungeon(),
        "townId": null,
        "areaId": null,
        "isPvpPrivate": null,
        "pvpPrivateConvertCur": null,
        "pvpPrivateConvertMax": null,
        "ui34dVisible": ui_flag(UI_PVP_PRIVATE_CREATE),
        "ui2d6Visible": ui_flag(KEY_NOTICE),
        "ui3beVisible": ui_flag(UI_PVP_CONVERT_MAIN),
        "ui3bfVisible": ui_flag(UI_PVP_CONVERT_CONFIRM),
        "ui174Visible": ui_flag(UI_PVP_CONVERT_GUIDE),
    });
    if matches!(current, Scene::Town | Scene::PvpLobby(None)) {
        let town = pointer(manager + 0xb4)?;
        result["townId"] = json!(word(town + 0x1e4)? as i32);
        let area = word(town + 0x1e8)?;
        result["areaId"] = json!(if area == 0 { -1 } else { word(area)? as i32 });
    }
    if let Some(a) = current.playing().then(actor).flatten() {
        result["nativeUseSkillReady"] = json!(
            matches!(current, Scene::Dungeon(_) | Scene::PvpMatch(_))
                && command_target(a).is_some()
        );
        let table = pointer(a)?;
        let cmd = pointer(table + 0xe0c)?;
        result["commandBinding"] = json!({
          "wrapperVerified":cast_target(a).is_some(),
          "swordmanTable":table==address(0x04B6CF04),
          "swordmanWrapper":word(table+0xc60)==Some(address(0x021DA5A0)),
          "swordmanCommand":cmd==address(0x021DDBC0),
          "baseStub":cmd==address(0x00711ca0),
          "commandVerified":verified("swordman_proc_skill")==Some(cmd),
        });
        result["useSkillCount"] = json!(word(a + 0x5df0));
        result["lastExecutedSkillId"] = json!(word(a + 0x695c));
        result["skillTreeIndex"] = json!(tree(a));
        result["skillTreeExpanded"] = json!(skill_tree_expanded(a));
        result["currentAction"] = json!(action(a));
        // CTownCharacter singleton sits at 0x057B6FB8; IsPVPPrivateCharacter (0x0269E8D0)
        // reads [CTownCharacter+0x115C].
        result["isPvpPrivate"] = json!(pointer(address(0x057B_6FB8))
            .and_then(|town_char| byte(town_char + 0x115c))
            .and_then(|v| match v {
                0 => Some(false),
                1 => Some(true),
                _ => None,
            }));
        // Embedded PvPInfo sits at actor+0x4088 (Character::vt+0xAC4); op1233 writes
        // PvPInfo+0x90 (cur) -> actor+0x4118 and PvPInfo+0x94 (max) -> actor+0x411C.
        result["pvpPrivateConvertCur"] = json!(word(a + 0x4118).map(|v| v as u32));
        result["pvpPrivateConvertMax"] = json!(word(a + 0x411c).map(|v| v as u32));
    }
    Some(result)
}

fn vector(
    at: usize,
    stride: usize,
    limit: usize,
) -> Option<std::iter::StepBy<std::ops::Range<usize>>> {
    let start = word(at)?;
    let end = word(at + 4)?;
    let size = end.checked_sub(start)?;
    if (start == 0 && end != 0) || size % stride != 0 || size / stride > limit {
        return None;
    }
    Some((start..end).step_by(stride))
}
fn quests(ids: Option<Vec<u32>>) -> Option<Value> {
    verified("quest_mgr_store")?;
    verified("has_active_quest")?;
    let manager = pointer(global("quest_manager")?)?;
    let mut active = Vec::new();
    for off in [8, 0x1c, 0x30] {
        for entry in vector(manager + off, 12, 512)? {
            let id = word(pointer(entry)?)? as u32;
            if ids.as_ref().is_none_or(|v| v.contains(&id)) {
                active.push(json!({"id":id}));
            }
        }
    }
    let mut cleared = Vec::new();
    if let Some(ids) = ids {
        let check: unsafe extern "thiscall" fn(usize, u32) -> u8 =
            unsafe { std::mem::transmute(verified("is_quest_cleared")?) };
        for id in ids {
            if unsafe { check(manager, id) } != 0 {
                cleared.push(id)
            }
        }
    } else {
        let head = pointer(manager + 0xd0)?;
        let count = word(manager + 0xd4)?;
        if count > 16384 {
            return None;
        }
        let mut node = pointer(head)?;
        for _ in 0..count {
            if node == head {
                return None;
            }
            cleared.push(word(node + 8)? as u32);
            node = pointer(node)?;
        }
        if node != head {
            return None;
        }
    }
    Some(json!({"active":active,"cleared":cleared,"progressAvailable":false}))
}

// The game owns levels, action and cooldown. No copies of protected value logic.
fn skill_table(a: usize) -> Option<[u32; 512]> {
    verified("char_get_skill_obj")?;
    let mut bytes = [0; 2048];
    read_bytes(a + 0x4d74 + tree(a)? * 2048, &mut bytes)?;
    Some(std::array::from_fn(|i| {
        u32::from_le_bytes(bytes[4 * i..4 * i + 4].try_into().unwrap())
    }))
}
fn quick(a: usize) -> Option<Vec<(usize, u32)>> {
    verified("skill_mgr_get_slot_by_id")?;
    verified("skill_mgr_find_quick_slot")?;
    let local = word(a + 0x6440)?;
    let manager = if local == 0 {
        pointer(global("skill_manager")?)?
    } else {
        local
    };
    let map = vector(manager + 0x74, 2, 4096)?;
    let start = word(manager + 0x74)?;
    let mut bytes = vec![0; map.count() * 2];
    if !bytes.is_empty() {
        read_bytes(start, &mut bytes)?;
    }
    Some(quick_indices(&bytes))
}
fn quick_indices(bytes: &[u8]) -> Vec<(usize, u32)> {
    let mut slots: Vec<_> = bytes
        .chunks_exact(2)
        .enumerate()
        .filter_map(|(id, p)| {
            let slot = u16::from_le_bytes([p[0], p[1]]) as usize;
            (slot < 12).then_some((slot, id as u32))
        })
        .collect();
    slots.sort_unstable();
    slots
}
fn skill_info(obj: usize) -> Option<(i32, i32)> {
    let vt = pointer(obj)?;
    pointer(vt)?;
    let level: unsafe extern "thiscall" fn(usize, i32) -> i32 =
        unsafe { std::mem::transmute(verified("skill_get_level")?) };
    let cd: unsafe extern "thiscall" fn(usize, u8) -> i32 =
        unsafe { std::mem::transmute(verified("get_remain_cooltime")?) };
    let lv = unsafe { level(obj, 0) };
    if !(0..=255).contains(&lv) {
        return None;
    }
    Some((lv, unsafe { cd(obj, 0) }.max(0)))
}
fn skills(ids: Option<Vec<u32>>) -> Option<Value> {
    let a = actor()?;
    let table = skill_table(a)?;
    let mut learned = Vec::new();
    let mut cooldowns = Vec::new();
    let mut slots = Vec::new();
    for (id, &obj) in table.iter().enumerate() {
        if obj == 0 || ids.as_ref().is_some_and(|v| !v.contains(&(id as u32))) {
            continue;
        }
        let (lv, cd) = skill_info(obj as usize)?;
        if lv > 0 {
            learned.push(json!({"skillId":id,"level":lv}))
        }
        cooldowns.push(json!({"skillId":id,"remainingMs":cd}));
    }
    let quick_slots = quick(a);
    let slots_available = quick_slots.is_some();
    for (slot, id) in quick_slots.unwrap_or_default() {
        if ids.as_ref().is_none_or(|v| v.contains(&id)) {
            slots.push(json!({"slot":slot,"skillId":id}))
        }
    }
    Some(
        json!({"learned":learned,"quickSlots":slots_available.then_some(slots),"cooldowns":cooldowns}),
    )
}

fn cast(id: u32, require_slot: bool) -> Option<Value> {
    let a = actor()?;
    let table = skill_table(a)?;
    let obj = *table.get(id as usize)? as usize;
    if obj == 0 || (require_slot && !quick(a)?.iter().any(|s| s.1 == id)) {
        return None;
    }
    let (level, cd) = skill_info(obj)?;
    if level <= 0 || cd != 0 {
        return None;
    }
    let target = command_target(a)?;
    let before = action(a)?;
    if before != 0 {
        return None;
    }
    // This dispatcher returns void. Only subsequent observations establish a cast.
    let proc: unsafe extern "thiscall" fn(usize, i32) = unsafe { std::mem::transmute(target) };
    unsafe { proc(a, id as i32) };
    let same = actor() == Some(a) && skill_table(a).is_some_and(|t| t[id as usize] as usize == obj);
    Some(
        json!({"skillId":id,"dispatched":true,"transport":"native_skill_command",
        "actionBefore":before,"actionState":if same{action(a)}else{None},
        "cooldownRemainingMs":if same{skill_info(obj).map(|v|v.1)}else{None}}),
    )
}

fn local_endpoint(ip: u32, port: u16) -> bool {
    matches!(ip.to_le_bytes(), [127, 0, 0, 1 | 2]) && port != 0
}
fn change_channel(id: u32) -> Option<Value> {
    verified("channel_find_by_no")?;
    let list = global("channel_list")?;
    let vt = rva(*offsets()?.vtables.get("channel_info")?);
    let mut endpoint = None;
    let mut count = 0;
    for at in vector(list + 4, 4, 512)? {
        let info = pointer(at)?;
        if pointer(info)? != vt {
            return None;
        }
        count += 1;
        if word(info + 0x70)? != id as usize {
            continue;
        }
        let ip = word(info + 0xa8)? as u32;
        let mut raw = [0; 2];
        read_bytes(info + 0xac, &mut raw)?;
        let port = u16::from_le_bytes(raw);
        if !local_endpoint(ip, port) || endpoint.is_some() {
            return None;
        }
        endpoint = Some((ip, port, word(info + 8)?));
    }
    let Some((ip, port, kind)) = endpoint else {
        return Some(
            json!({"dispatched":false,"channel_id":id,"reason":"not_in_directory","entries":count}),
        );
    };
    let get: unsafe extern "C" fn() -> usize =
        unsafe { std::mem::transmute(verified("channel_change_mgr")?) };
    let request: unsafe extern "thiscall" fn(usize, i32, u32, u32) =
        unsafe { std::mem::transmute(verified("request_change_channel")?) };
    let mgr = unsafe { get() };
    if mgr == 0 {
        return None;
    }
    unsafe { request(mgr, 6, ip, port.into()) };
    Some(json!({"dispatched":true,"channel_id":id,"channelType":kind}))
}

fn packet(op: u16, bytes: Vec<u8>) -> Option<Value> {
    if !whitebox_binding_matches() {
        return None;
    }
    let wb = offsets()?.whitebox.as_ref()?;
    let get: unsafe extern "C" fn() -> usize =
        unsafe { std::mem::transmute(rva(wb.net_singleton.rva)) };
    let begin: unsafe extern "thiscall" fn(usize, u32) =
        unsafe { std::mem::transmute(rva(wb.net_begin_op.rva)) };
    let write: unsafe extern "thiscall" fn(usize, u8) -> u32 =
        unsafe { std::mem::transmute(rva(wb.net_write_u8.rva)) };
    let flush: unsafe extern "C" fn() = unsafe { std::mem::transmute(rva(wb.net_flush.rva)) };
    let net = unsafe { get() };
    if net == 0 || byte(net + 8)? == 0 {
        return None;
    }
    unsafe {
        begin(net, op.into());
        for &b in &bytes {
            write(get(), b);
        }
        flush();
    }
    Some(json!({"opcode":op,"dispatched":true,"bytes":bytes.len()}))
}

fn packet_allowed_in_scene(op: u16, current: Scene) -> bool {
    match op {
        5 | 6 | 692 | 870 => matches!(current, Scene::CharacterSelect(_)),
        1273 => matches!(current, Scene::PvpLobby(_)),
        _ => current.playing(),
    }
}

pub(super) fn execute(req: Request) -> Option<Value> {
    if !loopback() {
        return None;
    }
    let current = scene();
    match req {
        Request::Character => character_state(current),
        Request::Quests(ids) if current.playing() => quests(ids),
        Request::Skills(ids) if current.playing() => skills(ids),
        Request::Cast(id, slot)
            if matches!(current, Scene::PvpMatch(_) | Scene::Dungeon(Some(_))) =>
        {
            cast(id, slot)
        }
        Request::Channel(id) if matches!(current, Scene::Town | Scene::PvpLobby(None)) => {
            change_channel(id)
        }
        Request::Packet(op, data) if packet_allowed_in_scene(op, current) => packet(op, data),
        _ => None,
    }
}
pub(super) fn device() -> Option<usize> {
    verified("d3d9_create_device")?;
    verified("d3d9_present_frame")?;
    if !loopback() || byte(global("d3d9_present_skip")?)? != 0 {
        return None;
    }
    let device = pointer(global("d3d9_device")?)?;
    pointer(pointer(device)? + 17 * 4)?;
    Some(device)
}

#[cfg(test)]
mod gameplay_tests {
    use super::*;
    #[test]
    fn quick_slot_indices_are_sorted_and_ignore_extended_slots() {
        assert_eq!(
            quick_indices(&[255, 255, 11, 0, 0, 0, 12, 0, 203, 0]),
            vec![(0, 2), (11, 1)]
        );
    }
    #[test]
    fn channel_addresses_are_local_only() {
        assert!(local_endpoint(u32::from_le_bytes([127, 0, 0, 2]), 10001));
        assert!(!local_endpoint(u32::from_le_bytes([127, 0, 0, 1]), 0));
        assert!(!local_endpoint(u32::from_le_bytes([1, 0, 0, 127]), 123));
    }
    #[test]
    fn scene_boundaries() {
        assert!(is_pvp(4) && is_pvp(41) && !is_pvp(6) && !is_pvp(0));
        assert!(in_match(2) && in_match(16) && !in_match(5) && !in_match(17));
        assert!(!Scene::Loading.playing() && Scene::PvpLobby(None).playing());
        assert_eq!(Scene::Dungeon(Some(5000)).dungeon(), Some(5000));
    }
    #[test]
    fn confirmable_notice_is_scene_scoped() {
        assert_eq!(expected_notice_text(Scene::Town), Some(KEY_NOTICE_TEXT));
        assert_eq!(
            expected_notice_text(Scene::PvpLobby(None)),
            Some(PVP_DOJO_NOTICE_TEXT)
        );
        assert_eq!(expected_notice_text(Scene::PvpLobby(Some(5))), None);
        assert_eq!(expected_notice_text(Scene::PvpMatch(4)), None);
        assert_eq!(expected_notice_text(Scene::Dungeon(Some(5000))), None);
    }
    #[test]
    fn packet_scene_gating_scopes_pvp_private_ops() {
        for op in [5u16, 6, 692, 870] {
            assert!(packet_allowed_in_scene(op, Scene::CharacterSelect(1)));
            assert!(!packet_allowed_in_scene(op, Scene::Town));
            assert!(!packet_allowed_in_scene(op, Scene::PvpLobby(None)));
            assert!(!packet_allowed_in_scene(op, Scene::Login));
        }
        assert!(packet_allowed_in_scene(1273, Scene::PvpLobby(None)));
        assert!(packet_allowed_in_scene(1273, Scene::PvpLobby(Some(5))));
        assert!(!packet_allowed_in_scene(1273, Scene::Town));
        assert!(!packet_allowed_in_scene(1273, Scene::CharacterSelect(1)));
        assert!(!packet_allowed_in_scene(1273, Scene::PvpMatch(2)));
        assert!(packet_allowed_in_scene(7, Scene::Town));
        assert!(packet_allowed_in_scene(7, Scene::PvpLobby(None)));
        assert!(!packet_allowed_in_scene(7, Scene::CharacterSelect(1)));
    }
    #[test]
    fn safe_int_and_safe_bool_decoding_verify_checksums() {
        let key16: u16 = 0x5A3C;
        let level: u32 = 85;
        let enc_level = level ^ (((key16 as u32) << 16) | (key16 as u32));
        assert_eq!(decode_safe_u32(enc_level, key16 as u32), 85);

        let entry_true = (((1u16 ^ key16) as u32) << 16) | (key16 as u32);
        let enc_true = 1u8 ^ (key16 as u8);
        assert_eq!(decode_safe_bool(enc_true, entry_true), Some(true));

        let entry_false = (((0u16 ^ key16) as u32) << 16) | (key16 as u32);
        let enc_false = 0u8 ^ (key16 as u8);
        assert_eq!(decode_safe_bool(enc_false, entry_false), Some(false));

        // Tampered checksum or non-boolean plaintext must return None (anti-false-green).
        assert_eq!(decode_safe_bool(enc_true ^ 1, entry_true), None);
        let entry_bad_val = (((2u16 ^ key16) as u32) << 16) | (key16 as u32);
        assert_eq!(decode_safe_bool(2u8 ^ (key16 as u8), entry_bad_val), None);
    }
    #[test]
    fn pvp_private_flag_cross_check_rejects_disagreement() {
        assert_eq!(resolve_pvp_private_flag(Some(true), Some(true)), Some(true));
        assert_eq!(
            resolve_pvp_private_flag(Some(false), Some(false)),
            Some(false)
        );
        assert_eq!(resolve_pvp_private_flag(Some(true), Some(false)), None);
        assert_eq!(resolve_pvp_private_flag(Some(true), None), Some(true));
        assert_eq!(resolve_pvp_private_flag(None, Some(false)), Some(false));
        assert_eq!(resolve_pvp_private_flag(None, None), None);
    }
}
