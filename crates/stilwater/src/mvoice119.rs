// SPDX-License-Identifier: Apache-2.0
//! play119 #65 (STILWATER_MVOICE119, default ON, =0 old = silent): SR1 mission dialogue. The retail mission scripts call
//! audio_play_for_character("TROY_FRECKLEBITCH_1", "tss01a_troy", "voice", ...) (tss01a.lua:262/280, VERIFIED); the
//! natives queued the request (MissionScript::take_voice_lines) but nothing played it, so every companion line was silent.
//! Here a loader thread indexes the retail VOC_* sound banks once (cue names VERIFIED as listed by the XSBs; the script name
//! is tried as is, then with the "VOC_" prefix the US_Strings subtitle keys use, e.g. VOC_TROY_FRECKLEBITCH_1) and decodes the
//! cue; the main thread plays it on the Voice bus, not positioned (GUESSED: retail plays it from the character).
//! Only the cue is played - subtitles are not drawn (GUESSED off, retail has a subtitle option).

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use stilwater_audio::{AudioOutput, AudioOutputConfig, Bus, SoundClip, VoiceOpts};

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MVOICE119").as_deref() != Ok("0"))
}

/// voice167: a request to the loader thread.
enum Req {
    /// script cue (or 'a|b|c'), speaker, gain (1 = not positioned; override barks pass a distance gain, GUESSED falloff)
    Line(String, String, f32, bool), // voice167: + show its subtitle (script / phone lines yes, override barks no)
    /// audio_play_persona_line / persona barks: persona key ("" = from the preset), preset, id, retail situation, gain
    Persona(String, String, u64, String, f32),
}

/// voice167: a loader result: cue, clip + bank gain, subtitle (text, US_Strings seconds), foley cue to play instead, gain.
type Done = (String, Option<(SoundClip, f32)>, Option<(String, Option<f32>)>, Option<String>, f32);

#[derive(Default)]
struct State {
    tx: Option<Sender<Req>>,
    rx: Option<Receiver<Done>>,
    /// voice167: delayed requests (cellphone conversation after its rings) and ring cues still to play.
    delayed167: Vec<(std::time::Instant, Req)>,
    rings167: Vec<(std::time::Instant, String)>,
    out: Option<AudioOutput>,
    playing: Vec<stilwater_audio::VoiceId>, // play141: lines still sounding (radio ducks under them)
}

/// play141 #213: STILWATER_DUCK141 (default on, =0 old): the car radio ducks under mission / homie voice lines.
pub(crate) fn duck141() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DUCK141").as_deref() != Ok("0"))
}

/// play141 #213: a mission / homie line is playing now (or decoding: queued lines duck early so the first word is clear).
pub(crate) fn speaking() -> bool {
    if !on() { return false; }
    ST.with(|s| {
        let mut s = s.borrow_mut();
        let State { out, playing, .. } = &mut *s;
        match out { Some(o) => { playing.retain(|v| o.is_active(*v)); !playing.is_empty() } None => false }
    })
}

thread_local! { static ST: RefCell<State> = RefCell::new(State::default()); }

/// Queue a mission voice line (script cue name) for playback.
pub(crate) fn play(cue: &str, who: &str) {
    if !on() || !crate::sfx::enabled() || cue.is_empty() { return; }
    log::info!("mvoice119: script line {cue} ({who})");
    send(Req::Line(cue.to_owned(), who.to_owned(), 1.0, true));
}

/// voice167: a native's request with its tag (script.rs voice_lines 3rd field): "cell167:<rings>:<interval s>" = cellphone ring
/// cue (rings x interval, ug_lib audio_play_for_cellphone args 2-3 VERIFIED), "cellconv167:<delay s>" = the call's conversation
/// line after the rings (player answers at once, GUESSED like mission47), anything else = a plain line.
pub(crate) fn play_tagged167(cue: &str, who: &str, tag: &str) {
    if !on() || !crate::sfx::enabled() || cue.is_empty() { return; }
    let now = std::time::Instant::now();
    if let Some(r) = tag.strip_prefix("cell167:") {
        let mut it = r.split(':').map(|x| x.trim().parse::<f32>().unwrap_or(1.0));
        let (n, iv) = (it.next().unwrap_or(1.0).clamp(1.0, 10.0) as usize, it.next().unwrap_or(1.0).clamp(0.2, 10.0));
        log::info!("voice167: cellphone ring {cue} x{n} every {iv:.1} s");
        ST.with(|s| { let mut s = s.borrow_mut(); for k in 0..n { s.rings167.push((now + std::time::Duration::from_secs_f32(k as f32 * iv), cue.to_owned())); } });
        return;
    }
    if let Some(d) = tag.strip_prefix("cellconv167:") {
        let d = d.trim().parse::<f32>().unwrap_or(0.0).clamp(0.0, 30.0);
        log::info!("voice167: cellphone conversation {cue} ({who}) in {d:.1} s");
        ST.with(|s| s.borrow_mut().delayed167.push((now + std::time::Duration::from_secs_f32(d), Req::Line(cue.to_owned(), who.to_owned(), 1.0, true))));
        return;
    }
    play(cue, who);
}

/// voice167: a mission persona override line said by a ped (ped_audio bark), `gain` = distance falloff from the caller.
pub(crate) fn play_at167(cue: &str, who: &str, gain: f32) {
    if !on() || !crate::sfx::enabled() || cue.is_empty() || gain <= 0.01 { return; }
    log::info!("voice167: override line {cue} ({who}) gain {gain:.2}");
    send(Req::Line(cue.to_owned(), who.to_owned(), gain, false));
}

/// voice167: retail persona situation line (voice_xbox2 section 2) of a character: persona key ("BFHO1"; "" = from the preset
/// via character.xtbl), a mission override for that persona + situation wins (persona_override_persona_start, VERIFIED args).
/// For audio_play_persona_line and other callers (recruit replies).
pub(crate) fn play_persona167(persona: &str, preset: &str, id: u64, situation: &str, gain: f32) {
    if !on() || !crate::voice167::on() || !crate::sfx::enabled() || situation.is_empty() { return; }
    log::info!("voice167: persona line '{situation}' persona '{persona}' preset {preset}");
    send(Req::Persona(persona.to_owned(), preset.to_owned(), id, situation.to_owned(), gain));
}

fn send(req: Req) {
    ST.with(|s| {
        let mut s = s.borrow_mut();
        if s.tx.is_none() {
            let (tx, rx) = channel::<Req>();
            let (btx, brx) = channel();
            let _ = std::thread::Builder::new().name("mvoice119".into()).spawn(move || loader(rx, btx));
            s.tx = Some(tx);
            s.rx = Some(brx);
        }
        if let Some(tx) = &s.tx { let _ = tx.send(req); }
    });
}

/// Per frame: start the lines the loader finished.
pub(crate) fn frame() {
    if !on() { return; }
    // voice167: due cellphone rings (foley, sfx.rs) + delayed conversation lines
    let now = std::time::Instant::now();
    let (rings, due) = ST.with(|s| {
        let mut s = s.borrow_mut();
        let rings: Vec<String> = s.rings167.iter().filter(|r| r.0 <= now).map(|r| r.1.clone()).collect();
        s.rings167.retain(|r| r.0 > now);
        let (due, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut s.delayed167).into_iter().partition(|d| d.0 <= now);
        s.delayed167 = keep;
        (rings, due)
    });
    for r in rings { crate::sfx::play(&r, None, 1.0); }
    for (_, r) in due { if let Req::Line(c, w, ..) = &r { log::info!("mvoice119: script line {c} ({w}) [voice167 delayed]"); } send(r); }
    ST.with(|s| {
        let mut s = s.borrow_mut();
        let ready: Vec<Done> = s.rx.as_ref().map(|r| r.try_iter().collect()).unwrap_or_default();
        for (cue, clip, sub, foley, g167) in ready {
            if let Some(f) = foley { log::info!("voice167: {cue} -> foley cue {f} (sfx)"); crate::sfx::play(&f, None, g167.clamp(0.0, 1.0)); continue; }
            let Some((clip, gain)) = clip else { log::warn!("mvoice119: no retail cue for {cue}"); continue };
            let secs = clip.pcm.len() as f32 / clip.channels.max(1) as f32 / clip.sample_rate.max(1) as f32;
            if let Some((t, ms)) = sub { log::info!("voice167: subtitle '{t}' ({:.1} s, shown {})", ms.unwrap_or(secs + 0.3), crate::tweak70::subtitles71()); crate::voice167::show_sub(&t, ms.unwrap_or(secs + 0.3)); }
            let out = s.out.get_or_insert_with(|| AudioOutput::start(AudioOutputConfig { voices: 4, master_volume: 1.0 }));
            let vol = gain.clamp(0.2, 2.0) * crate::ped_audio::voice_volume55() * g167.clamp(0.0, 1.0);
            let v = out.play_ex(crate::audio::voice(&clip, vol), VoiceOpts { bus: Bus::Voice, min_dist: 1.0, max_dist: 0.0 }).ok();
            if let Some(id) = v { s.playing.push(id); } // play141
            log::info!("mvoice119: plays {cue} ({:.2} s, voice {})", clip.pcm.len() as f32 / clip.channels.max(1) as f32 / clip.sample_rate.max(1) as f32, v.is_some());
        }
    });
}

fn loader(rx: Receiver<Req>, tx: Sender<Done>) {
    let t0 = std::time::Instant::now();
    let Some(packs) = crate::audio::default_packs_dir().and_then(|d| sr_formats::vpp::PackSet::open_dir(&d).ok()) else {
        log::warn!("mvoice119: no packfiles");
        while let Ok(c) = rx.recv() { let c = match c { Req::Line(c, ..) => c, Req::Persona(_, _, _, s, _) => s }; let _ = tx.send((c, None, None, None, 1.0)); }
        return;
    };
    if crate::voice167::on() { return loader167(packs, rx, tx, t0); }
    // cue (upper case) -> (bank, real cue name) over the voice banks
    let mut index: HashMap<String, (String, String)> = HashMap::new();
    let names: Vec<String> = packs.by_extension("xsb").map(|(_, e)| e.name.clone()).filter(|n| n.to_ascii_uppercase().starts_with("VOC_")).collect();
    for n in &names {
        let bank = n.trim_end_matches(".xsb").to_owned();
        let Ok(b) = packs.read(n) else { continue };
        let Ok(x) = sr_xact::SoundBank::parse(&b) else { continue };
        for c in x.list_cues() { index.entry(c.name.to_ascii_uppercase()).or_insert_with(|| (bank.clone(), c.name.clone())); }
    }
    log::info!("mvoice119: {} voice banks, {} cues indexed in {:.2} s", names.len(), index.len(), t0.elapsed().as_secs_f32());
    let mut stores: HashMap<String, stilwater_audio::SoundStore> = HashMap::new();
    while let Ok(req) = rx.recv() {
        let Req::Line(cue, _, g167, _) = req else { continue };
        let u = cue.to_ascii_uppercase();
        let hit = u.split('|').find_map(|c| index.get(c).or_else(|| index.get(&format!("VOC_{c}")))).cloned(); // play128: 'a|b|c' = first cue found
        let clip = hit.and_then(|(bank, real)| {
            if !stores.contains_key(&bank) {
                match crate::audio::load_bank(&packs, &bank) {
                    Ok(s) => { stores.insert(bank.clone(), s); }
                    Err(e) => { log::warn!("mvoice119: bank {bank}: {e:#}"); return None; }
                }
            }
            let st = stores.get_mut(&bank)?;
            let n = st.variant_count(&bank, &real).max(1);
            let i = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos()) as usize) % n;
            let g = st.cue_gain(&bank, &real);
            match st.load_variant(&bank, &real, i) {
                Ok(c) => { log::info!("mvoice119: {cue} -> {bank}/{real}#{i}"); Some((c, g)) }
                Err(e) => { log::warn!("mvoice119: {bank}/{real}: {e}"); None }
            }
        });
        if tx.send((cue, clip, None, None, g167)).is_err() { return; }
    }
}

/// voice167 loader: retail voice table (voice_xbox2) + VOC bank index + foley cue names + US_Strings subtitles.
fn loader167(packs: sr_formats::vpp::PackSet, rx: Receiver<Req>, tx: Sender<Done>, t0: std::time::Instant) {
    let mut voc: HashMap<String, (String, String)> = HashMap::new();
    let mut foley: std::collections::HashSet<String> = std::collections::HashSet::new();
    let names: Vec<String> = packs.by_extension("xsb").map(|(_, e)| e.name.clone()).collect();
    for n in &names {
        let bank = n.trim_end_matches(".xsb").to_owned();
        let is_voc = bank.to_ascii_uppercase().starts_with("VOC_");
        // sfx.rs plays every foley bank except CUTSCENES and the music banks (Music Other kept), same set here
        if !is_voc && (bank == "CUTSCENES" || (bank.starts_with("Music ") && bank != "Music Other")) { continue; }
        let Ok(b) = packs.read(n) else { continue };
        let Ok(x) = sr_xact::SoundBank::parse(&b) else { continue };
        for c in x.list_cues() {
            if is_voc { voc.entry(c.name.to_ascii_uppercase()).or_insert_with(|| (bank.clone(), c.name.clone())); } else { foley.insert(c.name.to_ascii_uppercase()); }
        }
    }
    let table = packs.read("voice_xbox2").ok().and_then(|d| crate::voice167::parse(&d));
    let strings = packs.read("US_Strings.txt").map(|b| crate::mission::defs::Strings::parse(&b)).unwrap_or_default();
    log::info!("voice167: {} voice cues, {} foley cues, table {} lines / {} personas, in {:.2} s", voc.len(), foley.len(), table.as_ref().map_or(0, |t| t.lines.len()), table.as_ref().map_or(0, |t| t.personas.len()), t0.elapsed().as_secs_f32());
    let mut chars: Option<HashMap<String, crate::ped_audio::CharVoice>> = None;
    let mut stores: HashMap<String, stilwater_audio::SoundStore> = HashMap::new();
    let rnd = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos()) as usize;
    while let Ok(req) = rx.recv() {
        let (cue, g, res) = match req {
            Req::Line(cue, _, g, sub_ok) => {
                let r = cue.split('|').map(|c| crate::voice167::resolve(table.as_ref(), &voc, &|u| foley.contains(u), c)).find(|r| *r != crate::voice167::Res::None).unwrap_or(crate::voice167::Res::None);
                let r = match r { crate::voice167::Res::Voice(v, t) => crate::voice167::Res::Voice(v, t.filter(|_| sub_ok)), r => r };
                (cue, g, r)
            }
            Req::Persona(persona, preset, id, sit, g) => {
                let key = if persona.trim().is_empty() {
                    let ch = chars.get_or_insert_with(|| packs.read("character.xtbl").map(|b| crate::ped_audio::parse_characters(&String::from_utf8_lossy(&b))).unwrap_or_default());
                    crate::ped_audio::persona_of(ch, &preset, id)
                } else { crate::voice167::key(&persona) };
                let label = format!("{key} '{sit}'");
                if let Some(ov) = crate::voice167::override_for(&key, &[sit.as_str()]) {
                    let r = crate::voice167::resolve(table.as_ref(), &voc, &|u| foley.contains(u), &ov);
                    log::info!("voice167: persona {label} -> mission override {ov}");
                    (label, g, r)
                } else {
                    let v = table.as_ref().map(|t| crate::voice167::persona_lines(t, &voc, &key, &sit)).unwrap_or_default();
                    (label, g, if v.is_empty() { crate::voice167::Res::None } else { crate::voice167::Res::Voice(v, None) })
                }
            }
        };
        let done: Done = match res {
            crate::voice167::Res::Foley(f) => (cue, None, None, Some(f), g),
            crate::voice167::Res::None => (cue, None, None, None, g),
            crate::voice167::Res::Voice(v, text) => {
                let (bank, real) = v[rnd() % v.len()].clone();
                let clip = (|| {
                    if !stores.contains_key(&bank) {
                        match crate::audio::load_bank(&packs, &bank) {
                            Ok(s) => { stores.insert(bank.clone(), s); }
                            Err(e) => { log::warn!("mvoice119: bank {bank}: {e:#}"); return None; }
                        }
                    }
                    let st = stores.get_mut(&bank)?;
                    let n = st.variant_count(&bank, &real).max(1);
                    let i = rnd() % n;
                    let gain = st.cue_gain(&bank, &real);
                    match st.load_variant(&bank, &real, i) {
                        Ok(c) => { log::info!("voice167: {cue} -> {bank}/{real}#{i} ({} table variants)", v.len()); Some((c, gain)) }
                        Err(e) => { log::warn!("mvoice119: {bank}/{real}: {e}"); None }
                    }
                })();
                // retail subtitle = US_Strings[<cue>] (VERIFIED sub_8251EC20), table text as fallback
                let sub = text.map(|t| match strings.get(&real) { Some(sv) => { let (a, ms) = crate::cutscene::subs::split_value(sv); (a, ms) } None => (t, None) });
                (cue, clip, sub, None, g)
            }
        };
        if tx.send(done).is_err() { return; }
    }
}
