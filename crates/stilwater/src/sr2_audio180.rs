// SPDX-License-Identifier: Apache-2.0
//! play180: the SR2 pause-menu AUDIO tab (retail pause_menu.lua `Pause_menu_radio` = STATION SELECTION + PLAYLIST EDITOR),
//! run from the user's own files (pause_menu.vint_doc / .lua, music_store / radio / radio_groups / music .xtbl, MUS *.xwb).
//! STILWATER_SR2AUDIO180=0 = old (the SR2 pause menu has no AUDIO tab).
//!
//! VERIFIED (retail Lua / tables): the two screens, their layout, texts, footers, button tips, save question, sort / move /
//! preview rules; responders pause_menu_populate 17 / 18 / 19; native names + arguments; station -> song (Station_Songs);
//! track -> TrackGroup -> music set -> wave + bank + volume.
//! GUESSED (SR2_pc.exe side, its code is encrypted): what the natives do inside: tracks that cost 0 and are not Locked are
//! owned from the start; locked stations are left out; previews start at the beginning of the song, 0.25 s after the
//! highlight stops; PageUp / PageDown = the retail right stick on a keyboard; mouse support (this engine's other tabs have it).
//! Engine only: the tab strip lists this engine's SR2 tabs (retail INFO / PHONE do not exist here).

use crate::sr2_vint::{DV, VintHost};
use mlua::{MultiValue, Value};
use sr_formats::sr2_tables::Sr2Install;
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use stilwater_audio::{Bus, SoundClip, VoiceId, VoiceOpts, VoiceSpec};
use winit::keyboard::KeyCode;

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SR2AUDIO180").map_or(true, |v| v.trim() != "0"))
}

// ---------------------------------------------------------------- data

struct Track { title: String, artist: String, group: String, owned: bool }
struct Genre { name: String, tracks: Vec<Track> }
struct Station { name: String, shown: String, slot: i64, before: Option<String>, after: Option<String> }
struct Data { genres: Vec<Genre>, stations: Vec<Station>, groups: String, music: String }

pub(crate) fn unxml(s: &str) -> String { s.trim().replace("&lt;", "<").replace("&gt;", ">").replace("&apos;", "'").replace("&quot;", "\"").replace("&amp;", "&") }
pub(crate) fn tag<'a>(s: &'a str, t: &str) -> Option<&'a str> {
    let a = s.find(&format!("<{t}>"))? + t.len() + 2;
    Some(&s[a..a + s[a..].find(&format!("</{t}>"))?])
}
/// The rows of an xtbl (without its description / template parts).
pub(crate) fn rows<'a>(s: &'a str, t: &str) -> Vec<&'a str> {
    let end = ["<TableDescription>", "<TableTemplates>"].iter().filter_map(|e| s.find(e)).min().unwrap_or(s.len());
    let close = format!("</{t}>");
    s[..end].split(&format!("<{t}>")).skip(1).map(|r| &r[..r.rfind(&close).unwrap_or(r.len())]).collect()
}

fn load_data(inst: &Sr2Install) -> Option<Data> {
    let read = |n: &str| { let d = inst.read(n); if d.is_none() { log::warn!("play180 sr2: {n} missing"); } d.map(|d| d.iter().map(|&b| b as char).collect::<String>()) };
    let (store, radio) = (read("music_store.xtbl")?, read("radio.xtbl")?);
    let genres = rows(&store, "Genre").iter().map(|g| Genre {
        name: unxml(tag(g, "DisplayName").unwrap_or("")),
        tracks: rows(g, "Track").iter().map(|t| Track {
            title: unxml(tag(t, "Track_Name").unwrap_or("")), artist: unxml(tag(t, "Artist").unwrap_or("")), group: unxml(tag(t, "TrackGroup").unwrap_or("")),
            owned: tag(t, "Cost").and_then(|c| c.trim().parse::<f32>().ok()) == Some(0.0) && !tag(t, "Locked").is_some_and(|l| l.trim().eq_ignore_ascii_case("true")),
        }).filter(|t| !t.group.is_empty()).collect(),
    }).collect();
    let mut stations: Vec<Station> = rows(&radio, "Station").iter().filter_map(|s| {
        let name = unxml(tag(s, "Name")?);
        let flags = tag(s, "Flags").unwrap_or("");
        if name == "OFF" || ["Not Selectable", "Is Police", "Is FBI"].iter().any(|f| flags.contains(f)) { return None; }
        Some(Station { shown: tag(s, "display_name").map_or_else(|| name.clone(), unxml), slot: tag(s, "Slot").and_then(|v| v.trim().parse().ok()).unwrap_or(99),
            before: ["Locked_Before_Mission", "Locked_Before_Percent_Complete"].iter().find_map(|t| tag(s, t)).map(lock), after: ["Locked_After_Mission", "Locked_After_Percent_Complete"].iter().find_map(|t| tag(s, t)).map(lock), name })
    }).collect();
    stations.sort_by_key(|s| s.slot);
    Some(Data { genres, stations, groups: read("radio_groups.xtbl")?, music: read("music.xtbl")? })
}
/// `<Mission>ss04</Mission>` -> "ss04", `<Percent_Complete>50</..>` -> "%50".
pub(crate) fn lock(s: &str) -> String { tag(s, "Mission").map_or_else(|| format!("%{}", tag(s, "Percent_Complete").unwrap_or("").trim()), unxml) }
/// A radio.xtbl restriction is reached. The engine has no SR2 completion percentage: it counts as 0.
pub(crate) fn reached(l: &str) -> bool { !l.starts_with('%') && crate::sr2fix57::mission_done57(l) }

impl Station { fn open(&self) -> bool { !self.before.as_deref().is_some_and(|l| !reached(l)) && !self.after.as_deref().is_some_and(reached) } }

impl Data {
    fn find(&self, group: &str) -> Option<(usize, usize)> { self.genres.iter().enumerate().find_map(|(g, x)| x.tracks.iter().position(|t| t.group.eq_ignore_ascii_case(group)).map(|i| (g, i))) }
    fn title(&self, t: &str) -> Option<&Track> { self.genres.iter().flat_map(|g| &g.tracks).find(|x| x.title.eq_ignore_ascii_case(t)) }
    /// TrackGroup -> (bank, wave, volume).
    fn wave(&self, group: &str) -> Option<(String, String, f32)> {
        fn at<'a>(s: &'a str, name: &str) -> Option<&'a str> {
            let key = format!("<Name>{name}</Name>");
            let i = s.to_ascii_lowercase().find(&key.to_ascii_lowercase())? + key.len();
            Some(&s[i..i + s[i..].find("<Name>").unwrap_or(s.len() - i)])
        }
        let set = unxml(tag(at(&self.groups, group)?, "Track")?);
        let m = at(&self.music, &set)?;
        Some((unxml(tag(m, "AudioBanks")?), unxml(tag(m, "Filename")?), tag(m, "Volume").and_then(|v| v.trim().parse().ok()).unwrap_or(1.0)))
    }
}

fn data() -> Option<&'static Data> {
    static D: OnceLock<Option<Data>> = OnceLock::new();
    D.get_or_init(|| { let d = load_data(&Sr2Install::find_default()?); if let Some(d) = &d { log::info!("play180 sr2: {} genres, {} tracks ({} owned), {} stations", d.genres.len(), d.genres.iter().map(|g| g.tracks.len()).sum::<usize>(), d.genres.iter().flat_map(|g| &g.tracks).filter(|t| t.owned).count(), d.stations.len()); } d }).as_ref()
}

// ---------------------------------------------------------------- the player's choices (kept in the SR2 save)

#[derive(Clone, Debug, Default, PartialEq)]
struct Picks { off: BTreeSet<String>, list: Vec<String> }
static PICKS: Mutex<Picks> = Mutex::new(Picks { off: BTreeSet::new(), list: Vec::new() });
fn picks<R>(f: impl FnOnce(&mut Picks) -> R) -> R { f(&mut PICKS.lock().unwrap_or_else(|e| e.into_inner())) }

/// radio181 (car radio): stations switched off here, and the saved playlist (TrackGroups).
pub(crate) fn switched_off181() -> BTreeSet<String> { picks(|p| p.off.clone()) }
pub(crate) fn playlist181() -> Vec<String> { picks(|p| p.list.clone()) }

/// Lines for the SR2 save's text block.
pub(crate) fn save_text() -> String {
    if !on() { return String::new(); }
    picks(|p| format!("radio180off={}\nplaylist180={}\n", p.off.iter().cloned().collect::<Vec<_>>().join("|"), p.list.join("|")))
}
/// A save was loaded / a new game began (""): its stations + playlist (none in older saves = retail start: all on, empty).
pub(crate) fn load_text(t: &str) {
    if !on() { return; }
    let get = |k: &str| t.lines().find_map(|l| l.trim().strip_prefix(k)).map(|v| v.split('|').filter(|x| !x.is_empty()).map(str::to_owned).collect::<Vec<_>>()).unwrap_or_default();
    picks(|p| *p = Picks { off: get("radio180off=").into_iter().collect(), list: get("playlist180=") });
}

// ---------------------------------------------------------------- song playback

type Decoded = (u32, Result<(SoundClip, f32), String>);
#[derive(Default)]
struct Song { jobs: Option<(Sender<(u32, String)>, Receiver<Decoded>)>, serial: u32, wait: Option<(String, f32)>, loading: bool, voice: Option<VoiceId>, gain: f32 }

fn worker(rx: Receiver<(u32, String)>, tx: Sender<Decoded>) {
    let mut store = None;
    while let Ok(mut job) = rx.recv() {
        while let Ok(j) = rx.try_recv() { job = j; } // only the newest request counts
        let (n, group) = job;
        let t0 = std::time::Instant::now();
        let r = (|| {
            let (bank, wave, vol) = data().and_then(|d| d.wave(&group)).ok_or(format!("{group}: no music set"))?;
            if store.is_none() { store = Some(crate::sr2_audio::Sr2Voice::open()?); }
            let st = store.as_mut().ok_or("no store")?;
            let wi = st.song181(&bank, &wave).ok_or(format!("{bank}/{wave}: not in the banks"))?; // radio181: was the cue number = another song
            let c = st.decode_index(&bank, wi)?;
            log::info!("play180 sr2: {group} = {bank}/{wave} volume {vol}: {:.0} s decoded in {:.2} s", c.pcm.len() as f32 / 2.0 / c.sample_rate.max(1) as f32, t0.elapsed().as_secs_f32());
            Ok((c, vol))
        })();
        if tx.send((n, r)).is_err() { break; }
    }
}

impl Song {
    fn playing(&self) -> bool { self.wait.is_some() || self.loading || self.voice.is_some() }
    fn stop(&mut self) {
        self.serial += 1; // drops a decode on its way
        self.wait = None;
        self.loading = false;
        if let Some(v) = self.voice.take() { crate::sr2_sfx61::out180(|o| o.fade_out(v, 0.05)); }
    }
    fn play(&mut self, group: &str, delay: f32) { self.stop(); self.wait = Some((group.to_owned(), delay)); }
    /// True once when a song ends by itself (or cannot be played).
    fn frame(&mut self, dt: f32) -> bool {
        if let Some((_, t)) = self.wait.as_mut() { *t -= dt; }
        if self.wait.as_ref().is_some_and(|w| w.1 <= 0.0) && let Some((g, _)) = self.wait.take() {
            let (tx, _) = self.jobs.get_or_insert_with(|| {
                let ((tx, jrx), (dtx, rx)) = (channel(), channel());
                let _ = std::thread::Builder::new().name("sr2-song180".into()).spawn(move || worker(jrx, dtx));
                (tx, rx)
            });
            self.loading = tx.send((self.serial, g)).is_ok();
            if !self.loading { return true; }
        }
        let mut got = None;
        while let Some(m) = self.jobs.as_ref().and_then(|(_, rx)| rx.try_recv().ok()) { if m.0 == self.serial { got = Some(m.1); } }
        if let Some(r) = got {
            self.loading = false;
            match r {
                Ok((c, vol)) => {
                    let spec = VoiceSpec { pcm: c.pcm, sample_rate: c.sample_rate, volume: vol * self.gain, pan: 0.0, position: None, loop_start: 0, loop_end: None, pitch: 1.0 };
                    self.voice = crate::sr2_sfx61::out180(|o| o.play_ex(spec, VoiceOpts { bus: Bus::Music, min_dist: 0.0, max_dist: 0.0 }).ok()).flatten();
                    log::info!("play180 sr2: song voice {:?}", self.voice);
                    if self.voice.is_none() { return true; }
                }
                Err(e) => { log::warn!("play180 sr2: {e}"); return true; }
            }
        } else if let Some(v) = self.voice && crate::sr2_sfx61::out180(|o| !o.is_active(v)).unwrap_or(true) {
            self.voice = None;
            log::info!("play180 sr2: song ended");
            return true;
        }
        false
    }
}

// ---------------------------------------------------------------- the retail document

/// Input device whose button art the tips show.
fn device() -> &'static str { if crate::input_device::using_ps() { "ps" } else if crate::input_device::using_pad() { "xbox" } else { "kbm" } }

/// `{MENU_UP}` / `{MENU_DOWN}` in retail tips = the bound control's picture: inline image names (sr2_vint draws them).
/// Pads: one right-stick picture for both.
pub(crate) fn token_img(t: &str) -> Option<&'static str> {
    Some(match (t, device()) {
        ("MENU_UP", "xbox") => "ui_ctrl_360_btn_rs",
        ("MENU_UP", "ps") => "ui_ctrl_ps3_btn_r3",
        ("MENU_UP", _) => "ui_ctrl_pc_key_pgup",
        ("MENU_DOWN", "kbm") => "ui_ctrl_pc_key_pgdown",
        ("MENU_DOWN", _) => "",
        _ => return None,
    })
}

/// Runs between the retail script load and its menu creation. Everything named here is a retail global.
const GLUE: &str = r#"
local function pick(k, x, p) return function() local d = play180_device() if d == "xbox" then return x elseif d == "ps" then return p end return k end end
get_a_button = pick("ui_ctrl_PC_key_enter", "play180_btn_a", "play180_btn_a")
get_b_button = pick("ui_ctrl_PC_key_esc", "ui_ctrl_360_btn_b", "ui_ctrl_ps3_btn_circle")
get_x_button = pick("ui_ctrl_PC_key_x", "play180_btn_x", "ui_ctrl_ps3_btn_square")
get_lt_button = pick("ui_ctrl_PC_key_ctrl", "ui_ctrl_360_btn_lt", "ui_ctrl_ps3_btn_l1")
get_rt_button = pick("ui_ctrl_PC_key_shift", "ui_ctrl_360_btn_rt", "ui_ctrl_ps3_btn_r1")
get_right_stick = pick("ui_ctrl_PC_mouse", "ui_ctrl_360_btn_rs", "ui_ctrl_ps3_btn_r3")
Pause_menu_playlist_editor.on_pause = pause_menu_playlist_confirm_exit
Pause_horz_menu = { num_items = 0, current_selection = 0, on_back = pause_menu_exit, on_pause = pause_menu_exit }
function play180_add_tab(i, label, is_audio)
    local sub = Pause_menu_radio
    if not is_audio then
        sub = { num_items = 1, on_show = function() play180_leave(i) end, [0] = { label = "", type = MENU_ITEM_TYPE_SELECTABLE } }
    else
        Pause_horz_menu.current_selection = i
    end
    Pause_horz_menu[i] = { label = label, sub_menu = sub }
    Pause_horz_menu.num_items = i + 1
end
function play180_tips()
    if Menu_horz_active == 0 or Menu_active == 0 then return end
    btn_tips_update()
    for _, n in ipairs({ "upper_nav_trigger_right", "upper_nav_trigger_right_hl" }) do vint_set_property(vint_object_find(n, nil, MENU_BASE_DOC_HANDLE), "image", get_rt_button()) end
    for _, n in ipairs({ "upper_nav_trigger_left", "upper_nav_trigger_left_hl" }) do vint_set_property(vint_object_find(n, nil, MENU_BASE_DOC_HANDLE), "image", get_lt_button()) end
end
function play180_song_ended()
    if Menu_active == Pause_menu_playlist_editor and Menu_option_labels[0].arrow_h ~= nil then pause_menu_playlist_stop() end
end
function play180_targets(dialog)
    if dialog then
        for i = 0, Dialog_box.options.num_options - 1 do play180_target(Dialog_box.options[i].label_h, "dlg", i) end
        return
    end
    if Menu_active == 0 or menu_input_is_blocked() then return end
    for i = 0, Menu_horz_active.num_items - 1 do play180_target(Menu_horz_active[i].label_h, "tab", i) end
    local m = Menu_active[0]
    if Menu_active == Pause_menu_station_selection then
        for i = 0, m.swatches.num_swatches - 1 do play180_target(m.swatches[i].swatch_h, "sw", i) end
    elseif Menu_active == Pause_menu_playlist_editor then
        local l = Menu_option_labels[0]
        for i = 0, PLAYLIST_MAX_ITEMS - 1 do
            if m.edit.first_vis_item + i < m.edit.num_items then play180_target(l.edit.option_labels[i].label_h, "edit", i) end
            if m.playlist.first_vis_item + i < m.playlist.num_items then play180_target(l.playlist.option_labels[i].label_h, "list", i) end
        end
    else
        for i = 0, Menu_active.num_items - 1 do play180_target(Menu_option_labels[i].label_h, "row", i) end
    end
end
function play180_hover(kind, i)
    if kind == "sw" then
        local m = Menu_active[0]
        if m.cur_row * m.num_cols + m.cur_col ~= i then
            local row = math.floor(i / m.num_cols)
            menu_grid_update_highlighted(m, i - row * m.num_cols, row)
            audio_play(Menu_sound_value_nav)
            m.on_nav(nil, m)
        end
    elseif kind == "row" then
        for _ = 1, Menu_active.num_items do if Menu_active.highlighted_item ~= i then menu_nav(nil, "nav_down", 1) end end
    elseif kind == "dlg" then
        for _ = 1, Dialog_box.options.num_options do if Dialog_box.cur_idx ~= i then dialog_box_input(nil, "nav_down", 1) end end
    end
end
-- true = send 'select' as well
function play180_click(kind, i)
    if kind == "tab" then
        if i == Menu_horz_active.current_selection then return false end
        if Menu_active.on_horz_show ~= nil then Menu_active.on_horz_show(i) return false end
        menu_horz_do_nav(i)
        menu_show(Menu_horz_active[i].sub_menu, MENU_TRANSITION_SWAP)
        return false
    elseif kind == "edit" or kind == "list" then
        local m, l = Menu_active[0], Menu_option_labels[0]
        local pane = kind == "edit" and m.edit or m.playlist
        local idx = pane.first_vis_item + i
        local same = m.active_pane == pane and pane.highlighted_item == idx
        if m.active_pane ~= pane then pause_menu_control_playlist_activate_pane(l, m) end
        pane.highlighted_item = idx
        pause_menu_control_playlist_update_selectbar(l, m)
        pause_menu_playlist_update_footer(pane[idx].artist_name, pane[idx].track_name)
        if not same then audio_play(Menu_sound_item_nav) end
        return same
    end
    play180_hover(kind, i)
    return true
end
"#;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Out { Stay, /// The user chose tab n of the strip.
    Tab(usize), /// Back / pause: the retail document closed itself.
    Closed }

struct Target { r: [f32; 4], kind: String, i: i64 }

pub(crate) struct Audio180 {
    vint: VintHost,
    song: Rc<RefCell<Song>>,
    leave: Rc<Cell<Option<usize>>>,
    targets: Rc<RefCell<Vec<(u32, String, i64)>>>,
    hits: Vec<Target>,
    hover: Option<(String, i64)>,
    held: Vec<(&'static str, KeyCode, f32)>,
    dev: &'static str,
    pub(crate) gain: f32,
}

fn s(lua: &mlua::Lua, t: &str) -> Value { lua.create_string(t).map(Value::String).unwrap_or(Value::Nil) }
fn int(v: Option<&Value>) -> i64 { match v { Some(Value::Integer(i)) => *i, Some(Value::Number(n)) => *n as i64, _ => -1 } }
fn truth(v: Option<&Value>) -> bool { matches!(v, Some(Value::Boolean(true))) }
fn vstr(v: Option<&Value>) -> String { match v { Some(Value::String(s)) => s.to_string_lossy().to_string(), _ => String::new() } }
fn ret(v: impl IntoIterator<Item = Value>) -> mlua::Result<MultiValue> { Ok(MultiValue::from_iter(v)) }
fn call(lua: &mlua::Lua, f: &str, args: Vec<Value>) -> Option<Value> {
    let Ok(Value::Function(fun)) = lua.globals().raw_get::<Value>(f) else { return None };
    match fun.call::<MultiValue>(MultiValue::from_iter(args)) { Ok(r) => r.into_iter().next(), Err(e) => { log::warn!("play180 sr2 {f}: {e}"); None } }
}
/// Track of a (genre, index) pair the responder handed out.
fn track(g: i64, i: i64) -> Option<&'static Track> { data()?.genres.get(usize::try_from(g).ok()?)?.tracks.get(usize::try_from(i).ok()?) }
/// The editor's `indices` table (0-based genre, index, genre, index ...) as TrackGroups.
fn list_of(v: Option<&Value>) -> Vec<String> {
    let Some(Value::Table(t)) = v else { return Vec::new() };
    let at = |k: i64| match t.raw_get::<Value>(k) { Ok(Value::Nil) | Err(_) => None, Ok(v) => Some(int(Some(&v))) };
    (0..).map_while(|k| Some((at(k * 2)?, at(k * 2 + 1)?))).filter_map(|(g, i)| track(g, i)).map(|t| t.group.clone()).collect()
}

/// The rows of one pause_menu_populate request: callback arguments per call.
fn rows_for(id: i64, genre: i64, by_artist: bool, lua: &mlua::Lua) -> Vec<Vec<Value>> {
    let Some(d) = data() else { return Vec::new() };
    let line = |g: usize, i: usize| { let t = &d.genres[g].tracks[i]; vec![s(lua, &t.title), s(lua, &t.artist), Value::Integer(g as i64), Value::Integer(i as i64)] };
    match id {
        17 => picks(|p| p.list.clone()).iter().filter_map(|g| d.find(g)).map(|(g, i)| line(g, i)).collect(),
        18 if genre < 0 => d.genres.iter().enumerate().map(|(i, g)| vec![s(lua, &g.name), Value::Integer(i as i64)]).collect(),
        18 => {
            let Some(g) = d.genres.get(genre as usize) else { return Vec::new() };
            let mut v: Vec<usize> = (0..g.tracks.len()).filter(|&i| g.tracks[i].owned).collect();
            v.sort_by_key(|&i| { let t = &g.tracks[i]; let (a, b) = (t.artist.to_lowercase(), t.title.to_lowercase()); if by_artist { (a, b) } else { (b, a) } });
            v.into_iter().map(|i| line(genre as usize, i)).collect()
        }
        19 => { let off = picks(|p| p.off.clone()); d.stations.iter().enumerate().filter(|(_, x)| x.open()).map(|(i, x)| vec![s(lua, &x.shown), Value::Boolean(!off.contains(&x.name)), s(lua, &x.name), Value::Integer(i as i64)]).collect() }
        _ => Vec::new(),
    }
}

fn install(vint: &VintHost, song: &Rc<RefCell<Song>>, leave: &Rc<Cell<Option<usize>>>, targets: &Rc<RefCell<Vec<(u32, String, i64)>>>, tabs: &[(String, bool)]) -> mlua::Result<()> {
    let h = &vint.host;
    for n in ["hud_hide", "event_tracking_interface_exit", "event_tracking_interface_tab_change_string", "vint_force_lua_gc", "pause_menu_release_camera", "pause_menu_revert_options", "pause_menu_set_playlist_input_callback"] { h.register(n, |_, _| ret([]))?; }
    for n in ["is_connected_to_network", "is_connected_to_service", "is_signed_in", "is_coop_start_screen", "coop_is_active", "mp_is_enabled", "get_is_tutorial", "get_is_syslink", "pause_menu_can_swap", "pause_menu_options_is_dirty", "vint_hack_is_std_res"] { h.register(n, |_, _| ret([Value::Boolean(false)]))?; }
    h.register("get_is_host", |_, _| ret([Value::Boolean(true)]))?;
    h.register("pause_menu_get_state", |_, _| ret([Value::Integer(0)]))?;
    h.register("get_game_play_mode", |lua, _| ret([s(lua, "Single player")]))?;
    h.register("play180_device", |lua, _| ret([s(lua, device())]))?;
    let tabs = tabs.to_vec();
    // called by pause_menu_init right before it builds the tab strip
    h.register("event_tracking_interface_enter", move |lua, _| {
        #[cfg(test)]
        let glue = std::env::var("PLAY180_GLUE").ok().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_else(|| GLUE.to_owned()); // tests: try glue edits without a rebuild
        #[cfg(not(test))]
        let glue = GLUE;
        lua.load(glue).set_name("=play180").exec()?;
        for (i, (n, a)) in tabs.iter().enumerate() { call(lua, "play180_add_tab", vec![Value::Integer(i as i64), s(lua, n), Value::Boolean(*a)]); }
        ret([])
    })?;
    let l = leave.clone();
    h.register("play180_leave", move |_, a| { l.set(usize::try_from(int(a.get(0))).ok()); ret([]) })?;
    let t = targets.clone();
    h.register("play180_target", move |_, a| { t.borrow_mut().push((int(a.get(0)).max(0) as u32, vstr(a.get(1)), int(a.get(2)))); ret([]) })?;
    // vint_lib.lua vint_dataresponder_request(responder, callback, 0, id, ...)
    h.register("vint_internal_dataresponder_request", |lua, a| {
        let (id, cb) = (int(a.get(3)), vstr(a.get(1)));
        if vstr(a.get(0)) == "pause_menu_populate" { for r in rows_for(id, int(a.get(4)), truth(a.get(5)), lua) { call(lua, &cb, r); } }
        ret([])
    })?;
    // --- stations
    h.register("radio_station_disable", |_, a| {
        let on = truth(a.get(1));
        if let Some(st) = data().and_then(|d| d.stations.get(int(a.get(0)).max(0) as usize)) {
            log::info!("play180 sr2: station {} {}", st.name, if on { "on" } else { "off" });
            picks(|p| if on { p.off.remove(&st.name); } else { p.off.insert(st.name.clone()); });
        }
        ret([])
    })?;
    let p = song.clone();
    h.register("radio_station_preview", move |_, a| {
        match data().and_then(|d| d.title(&vstr(a.get(1)))) { Some(t) if !truth(a.get(0)) => p.borrow_mut().play(&t.group, 0.25), _ => p.borrow_mut().stop() }
        ret([])
    })?;
    // --- playlist
    let p = song.clone();
    h.register("playlist_play_track", move |_, a| {
        match track(int(a.get(0)), int(a.get(1))) { Some(t) if !truth(a.get(2)) => p.borrow_mut().play(&t.group, 0.0), _ => p.borrow_mut().stop() }
        ret([])
    })?;
    let p = song.clone();
    h.register("playlist_is_playing", move |_, _| ret([Value::Boolean(p.borrow().playing())]))?;
    h.register("playlist_is_dirty", |_, a| { let l = list_of(a.get(0)); ret([Value::Boolean(picks(|p| p.list != l))]) })?;
    h.register("playlist_save_list", |_, a| { let l = list_of(a.get(0)); log::info!("play180 sr2: playlist saved: {l:?}"); picks(|p| p.list = l); ret([]) })?;
    Ok(())
}

impl Audio180 {
    /// `tabs` = labels of the engine's strip (true = this tab).
    pub(crate) fn open(tabs: &[(String, bool)]) -> anyhow::Result<Self> {
        let t0 = std::time::Instant::now();
        data().ok_or_else(|| anyhow::anyhow!("SR2 music tables missing"))?;
        let inst = Arc::new(Sr2Install::find_default().ok_or_else(|| anyhow::anyhow!("no SR2 install"))?);
        let vint = VintHost::new(inst)?;
        let (song, leave, targets) = (Rc::<RefCell<Song>>::default(), Rc::<Cell<Option<usize>>>::default(), Rc::<RefCell<Vec<_>>>::default());
        song.borrow_mut().gain = 1.0;
        install(&vint, &song, &leave, &targets, tabs).map_err(|e| anyhow::anyhow!("natives: {e}"))?;
        vint.load("dialog_box");
        vint.load("menu_base");
        let _ = vint.host.lua().globals().raw_set("Menu_mode_current", "pause");
        if vint.load("pause_menu") == 0 { anyhow::bail!("pause_menu did not load"); }
        log::info!("play180 sr2: AUDIO tab open in {:.2} s (stubs {:?})", t0.elapsed().as_secs_f32(), vint.host.stubbed());
        Ok(Self { vint, song, leave, targets, hits: Vec::new(), hover: None, held: Vec::new(), dev: device(), gain: 1.0 })
    }

    pub(crate) fn frame(&mut self, dt: f32) -> Out {
        let mut fire = Vec::new();
        for (ev, _, t) in self.held.iter_mut() {
            let n = |t: f32| if t < 0.35 { 0 } else { 1 + ((t - 0.35) / 0.08) as i32 };
            let before = n(*t);
            *t += dt;
            if n(*t) > before { fire.push(*ev); }
        }
        for e in fire { self.vint.input(e); }
        self.song.borrow_mut().gain = self.gain;
        let ended = self.song.borrow_mut().frame(dt);
        if ended { self.vint.call("play180_song_ended", &[]); }
        if self.dev != device() { self.dev = device(); self.vint.call("play180_tips", &[]); }
        self.vint.frame(dt);
        if let Some(t) = self.leave.take() { return Out::Tab(t); }
        if self.vint.ui.borrow().doc_find("pause_menu") == 0 { return Out::Closed; }
        Out::Stay
    }

    pub(crate) fn input(&mut self, ev: &str) { self.vint.input(ev); }

    pub(crate) fn key(&mut self, code: KeyCode, pressed: bool, repeat: bool) {
        self.held.retain(|h| h.1 != code);
        if !pressed || repeat { if repeat && let Some(e) = event(code).filter(|e| holds(e)) { self.held.push((e, code, 0.35)); } return; }
        let Some(ev) = event(code) else { return };
        if holds(ev) { self.held.push((ev, code, 0.0)); }
        self.input(ev);
    }

    pub(crate) fn draw(&mut self, out: &mut Vec<sr_ui::UiQuad>, w: f32, h: f32) {
        self.vint.render(out, w, h);
        self.targets.borrow_mut().clear();
        let dlg = !self.vint.ui.borrow().dialogs.is_empty();
        self.vint.call("play180_targets", &[DV::B(dlg)]);
        let ui = self.vint.ui.borrow();
        let k = (w / 1280.0).min(h / 720.0);
        self.hits = self.targets.borrow().iter().filter_map(|(o, kind, i)| {
            let mut r = ui.rect_deep63(*o)?;
            let c = (r[1] + r[3]) * 0.5;
            let row = match kind.as_str() { "row" => 280.0, "edit" | "list" => 300.0, "dlg" => 200.0, _ => 0.0 };
            if row > 0.0 { r = [r[0] - 8.0 * k, c - 15.0 * k, r[2].max(r[0] + row * k), c + 15.0 * k]; }
            Some(Target { r, kind: kind.clone(), i: *i })
        }).collect();
    }

    fn at(&self, x: f32, y: f32) -> Option<(String, i64)> { self.hits.iter().find(|t| x >= t.r[0] && x < t.r[2] && y >= t.r[1] && y < t.r[3]).map(|t| (t.kind.clone(), t.i)) }

    pub(crate) fn mouse_move(&mut self, x: f32, y: f32) {
        let at = self.at(x, y);
        if at == self.hover { return; }
        self.hover = at;
        if let Some((k, i)) = &self.hover { self.vint.call("play180_hover", &[DV::S(k.clone()), DV::N(*i as f64)]); }
    }

    pub(crate) fn click(&mut self, x: f32, y: f32) {
        let Some((k, i)) = self.at(x, y) else { return };
        let lua = self.vint.host.lua();
        if truth(call(lua, "play180_click", vec![s(lua, &k), Value::Integer(i)]).as_ref()) { self.vint.input("select"); }
    }
}

impl Drop for Audio180 { fn drop(&mut self) { self.song.borrow_mut().stop(); } }

/// Held keys that repeat.
fn holds(ev: &str) -> bool { ev.starts_with("nav_") || ev.starts_with("playlist_") }
/// Retail PC keys (vint_lib.lua: Enter, Esc, X, Ctrl / Shift) + this engine's menu keys (arrows / WASD, Q / E / Tab).
fn event(code: KeyCode) -> Option<&'static str> {
    use KeyCode as K;
    Some(match code {
        K::ArrowUp | K::KeyW => "nav_up", K::ArrowDown | K::KeyS => "nav_down", K::ArrowLeft | K::KeyA => "nav_left", K::ArrowRight | K::KeyD => "nav_right",
        K::Enter | K::NumpadEnter | K::Space => "select", K::Escape | K::Backspace => "back", K::KeyX => "alt_select",
        K::PageUp => "playlist_up", K::PageDown => "playlist_down",
        K::ControlLeft | K::ControlRight | K::KeyQ => "scroll_left", K::ShiftLeft | K::ShiftRight | K::KeyE | K::Tab => "scroll_right",
        _ => return None,
    })
}

// ---------------------------------------------------------------- the one open screen (gamesel56 / app hooks)

thread_local! { static OPEN: RefCell<Option<Audio180>> = const { RefCell::new(None) }; static MOUSE: Cell<[f32; 2]> = const { Cell::new([-1.0; 2]) }; }

fn with(f: impl FnOnce(&mut Audio180)) -> bool { OPEN.with(|o| o.borrow_mut().as_mut().map(f).is_some()) }
/// Keys / pad events / mouse go to the retail screen while it is up (true = used).
pub(crate) fn key(code: KeyCode, pressed: bool, repeat: bool) -> bool { with(|a| a.key(code, pressed, repeat)) }
pub(crate) fn is_open() -> bool { OPEN.with(|o| o.borrow().is_some()) }
pub(crate) fn mouse_move(x: f32, y: f32) -> bool { MOUSE.set([x, y]); with(|a| a.mouse_move(x, y)) }
pub(crate) fn click(left: bool) -> bool { let [x, y] = MOUSE.get(); with(|a| if left { a.click(x, y) } else { a.input("back") }) }
pub(crate) fn wheel(steps: f32) -> bool { with(|a| if steps != 0.0 { a.input(if steps > 0.0 { "nav_up" } else { "nav_down" }) }) }

pub(crate) fn pad(f: &crate::input_device::PadFrame, nav: Option<u32>) -> bool {
    use crate::input_device as p;
    let stick = is_open().then(|| p::stick_menu180(f)).flatten();
    with(|a| {
        match nav { Some(p::DPAD_UP) => a.input("nav_up"), Some(p::DPAD_DOWN) => a.input("nav_down"), Some(p::DPAD_LEFT) => a.input("nav_left"), Some(p::DPAD_RIGHT) => a.input("nav_right"), _ => {} }
        for (b, e) in [(p::A, "select"), (p::B | p::BACK, "back"), (p::START, "pause"), (p::X, "alt_select"), (p::LB | p::LT, "scroll_left"), (p::RB | p::RT, "scroll_right")] { if f.pressed & b != 0 { a.input(e); } }
        match stick { Some(true) => a.input("playlist_up"), Some(false) => a.input("playlist_down"), None => {} }
    })
}

/// One frame of the SR2 pause menu. `want` = the AUDIO tab is chosen: (labels, music volume).
pub(crate) fn tick(want: Option<(Vec<(String, bool)>, f32)>, dt: f32, renderer: &mut sr_render::Renderer, quads: &mut Vec<sr_ui::UiQuad>, w: f32, h: f32) -> Out {
    OPEN.with(|o| {
        let mut o = o.borrow_mut();
        let Some((tabs, music)) = want else { *o = None; return Out::Stay };
        if o.is_none() {
            match Audio180::open(&tabs) {
                Ok(a) => *o = Some(a),
                Err(e) => { log::warn!("play180 sr2: AUDIO tab not available: {e:#}"); return Out::Tab(tabs.iter().position(|t| !t.1).unwrap_or(0)); }
            }
        }
        let Some(a) = o.as_mut() else { return Out::Stay };
        crate::sr2_sfx61::out180(|x| x.set_bus_volume(Bus::Music, music));
        let r = a.frame(dt.min(0.1));
        if r == Out::Stay { a.vint.ui.borrow_mut().upload(renderer); a.draw(quads, w, h); } else { *o = None; }
        r
    })
}

#[cfg(test)]
#[path = "sr2_audio180_tests.rs"]
mod tests;
