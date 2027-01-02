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

/// talk188 (STILWATER_TALK188, default ON, =0 = old): one mission line at a time. Old: every audio native answered "not tracked,
/// 2.5 s" (ug_lib.lua then waits exactly that, VERIFIED) and every decoded line started at once, so longer lines ran into the next.
pub(crate) fn talk188() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_TALK188").map_or(true, |v| v.trim() != "0"))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Kind {
    /// a line of the mission script
    Story,
    /// a phone conversation: nothing cuts it
    Call,
    /// the passenger about the player's driving: cuts a script line
    Comment,
    /// combat chatter of the player's companions
    Bark,
    /// anybody else (hostile override barks, persona lines)
    #[default]
    Other,
}
/// Kind of a request and the script's handle (0 = none).
type Tag = (Kind, i64);

/// Seconds between two script lines / before a bark after other speech (GUESSED).
const LINE_GAP: f64 = 0.25;
const BARK_AFTER_LINE: f64 = 2.0;
/// A line that did not start after this long is given up; play time of a missing cue / sound effect (the old estimate).
const PENDING_MAX: f64 = 30.0;
const NO_CLIP: f64 = 2.5;
/// A requested bark blocks others this long while it is decoded.
const BARK_DECODE: f64 = 2.0;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hnd { Pending(f64), Until(f64) }
#[derive(Clone, Copy, PartialEq, Debug)]
enum Verdict { /// start it now (true = stop the line that is sounding first)
    Play(bool), Wait, Drop }

/// talk188: who may speak when. Pure: times are seconds of any clock, `T` = the clip.
struct Desk<T> {
    cur: Option<(Tag, f64)>,
    wait: std::collections::VecDeque<(Tag, T)>,
    handles: HashMap<i64, Hnd>,
    next: i64,
    /// handle of a line a comment cut: it ends with the comment
    held: i64,
    line_end: f64,
    bark_end: f64,
    bark_due: f64,
}
impl<T> Default for Desk<T> {
    fn default() -> Self { Self { cur: None, wait: Default::default(), handles: HashMap::new(), next: 0, held: 0, line_end: -1e9, bark_end: -1e9, bark_due: -1e9 } }
}
impl<T> Desk<T> {
    fn active(&self, now: f64) -> Option<Kind> { self.cur.filter(|c| c.1 > now).map(|c| c.0.0) }
    fn reserve(&mut self, now: f64) -> i64 {
        self.handles.retain(|_, h| match *h { Hnd::Pending(t) => now - t < PENDING_MAX, Hnd::Until(t) => t > now });
        self.next += 1;
        self.handles.insert(self.next, Hnd::Pending(now));
        self.next
    }
    fn playing(&self, h: i64, now: f64) -> bool {
        match self.handles.get(&h) { Some(Hnd::Pending(t)) => now - t < PENDING_MAX, Some(Hnd::Until(t)) => *t > now, None => false }
    }
    /// Nobody speaks and no script line is on its way.
    fn clear(&self, now: f64) -> bool {
        self.active(now).is_none() && self.wait.is_empty() && !self.handles.values().any(|h| matches!(h, Hnd::Pending(t) if now - t < PENDING_MAX))
    }
    /// May a companion bark that wants `gap` quiet seconds after the last one?
    fn bark_ok(&self, now: f64, gap: f64) -> bool {
        self.clear(now) && now >= self.bark_due && now - self.bark_end >= gap && now - self.line_end >= BARK_AFTER_LINE
    }
    /// A decoded line arrives. `Play`: the caller starts it and calls `started`.
    fn offer(&mut self, tag: Tag, item: T, now: f64) -> (Verdict, Option<T>) {
        match tag.0 {
            Kind::Story | Kind::Call => {
                if tag.1 != 0 && !self.playing(tag.1, now) { return (Verdict::Drop, None); } // stopped / mission over
                self.wait.push_back((tag, item));
                (Verdict::Wait, None)
            }
            Kind::Comment => match self.active(now) {
                Some(Kind::Call | Kind::Comment) => (Verdict::Drop, None),
                a => {
                    if a.is_some() { self.held = self.cur.take().map_or(0, |c| c.0.1); }
                    (Verdict::Play(a.is_some()), Some(item))
                }
            },
            Kind::Bark | Kind::Other => {
                if tag.0 == Kind::Bark { self.bark_due = now; }
                if self.active(now).is_none() && self.wait.is_empty() { (Verdict::Play(false), Some(item)) } else { (Verdict::Drop, None) }
            }
        }
    }
    /// The next waiting script line, if it may start now.
    fn pop(&mut self, now: f64) -> Option<(Tag, T)> {
        if self.active(now).is_some() || now - self.line_end.max(self.bark_end) < LINE_GAP { return None; }
        while let Some((tag, item)) = self.wait.pop_front() {
            if tag.1 == 0 || self.playing(tag.1, now) { return Some((tag, item)); }
        }
        None
    }
    fn started(&mut self, tag: Tag, secs: f64, now: f64) {
        let end = now + secs;
        if tag.1 != 0 { self.handles.insert(tag.1, Hnd::Until(end)); }
        match tag.0 {
            Kind::Other => return, // may run next to others
            Kind::Bark => self.bark_end = end,
            _ => self.line_end = end,
        }
        if tag.0 == Kind::Comment && self.held != 0 { self.handles.insert(self.held, Hnd::Until(end + LINE_GAP)); self.held = 0; }
        self.cur = Some((tag, end));
    }
    /// No clip (missing cue / sound effect): the script waits the old estimate.
    fn no_clip(&mut self, tag: Tag, now: f64) {
        if tag.0 == Kind::Bark { self.bark_due = now; }
        if let Some(Hnd::Pending(t)) = self.handles.get(&tag.1).copied() { self.handles.insert(tag.1, Hnd::Until(t + NO_CLIP)); }
    }
    /// audio_stop: true = the line was sounding, silence it.
    fn stop(&mut self, h: i64, now: f64) -> bool {
        if h <= 0 || self.handles.remove(&h).is_none() { return false; }
        self.wait.retain(|w| w.0.1 != h);
        if self.cur.is_some_and(|c| c.0.1 == h && c.1 > now) { self.cur = None; self.line_end = now; return true; }
        false
    }
    /// Mission over: lines that did not start are dropped, the one sounding ends by itself.
    fn flush(&mut self) {
        self.wait.clear();
        self.handles.retain(|_, h| matches!(h, Hnd::Until(_)));
    }
}

/// Seconds since the first call.
fn now188() -> f64 {
    static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    T0.get_or_init(std::time::Instant::now).elapsed().as_secs_f64()
}
thread_local! { static LIVE188: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

/// Handle for a line a script native queues; None = not tracked (sound off, or nothing runs `frame`: tests, headless).
pub(crate) fn reserve188() -> Option<i64> {
    if !talk188() || !on() || !crate::sfx::enabled() || !LIVE188.with(|l| l.get()) { return None; }
    Some(ST.with(|s| s.borrow_mut().desk.reserve(now188())))
}
/// audio_is_playing(handle).
pub(crate) fn playing188(h: i64) -> bool { h > 0 && ST.with(|s| s.borrow().desk.playing(h, now188())) }
/// audio_stop(handle).
pub(crate) fn stop188(h: i64) {
    ST.with(|s| {
        let mut s = s.borrow_mut();
        if s.desk.stop(h, now188()) { s.silence188(); crate::voice167::clear_sub(); }
    });
}
/// A tracked request that will make no sound.
pub(crate) fn none188(h: i64) { ST.with(|s| s.borrow_mut().desk.no_clip((Kind::Story, h), now188())); }
/// Mission over.
pub(crate) fn flush188() { if talk188() { ST.with(|s| s.borrow_mut().desk.flush()); } }
/// A phone conversation is sounding now.
pub(crate) fn call188() -> bool { ST.with(|s| s.borrow().desk.active(now188()) == Some(Kind::Call)) }
/// Nobody of the mission speaks or is about to (other barks may start).
pub(crate) fn quiet188() -> bool { !talk188() || ST.with(|s| s.borrow().desk.clear(now188())) }
/// May a companion bark now (`gap` = quiet seconds since the last bark)?
pub(crate) fn bark_ok188(gap: f32) -> bool { !talk188() || ST.with(|s| s.borrow().desk.bark_ok(now188(), gap as f64)) }
/// Handle prefix of a voice_lines tag: "h188=<n>;<tag>".
pub(crate) fn tag188(h: Option<i64>, tag: &str) -> String { h.map_or_else(|| tag.to_owned(), |h| format!("h188={h};{tag}")) }
pub(crate) fn split188(tag: &str) -> (i64, &str) {
    tag.strip_prefix("h188=").and_then(|t| t.split_once(';')).and_then(|(h, t)| Some((h.parse().ok()?, t))).unwrap_or((0, tag))
}

/// voice167: a request to the loader thread.
enum Req {
    /// script cue (or 'a|b|c'), speaker, gain (1 = not positioned; override barks pass a distance gain, GUESSED falloff)
    Line(String, String, f32, bool, Tag), // voice167: + show its subtitle (script / phone lines yes, override barks no)
    /// audio_play_persona_line / persona barks: persona key ("" = from the preset), preset, id, retail situation, gain
    Persona(String, String, u64, String, f32, Tag),
}

/// voice167: a loader result: cue, clip + bank gain, subtitle (text, US_Strings seconds), foley cue to play instead, gain, talk188 tag.
type Done = (String, Option<(SoundClip, f32)>, Option<(String, Option<f32>)>, Option<String>, f32, Tag);

#[derive(Default)]
struct State {
    tx: Option<Sender<Req>>,
    rx: Option<Receiver<Done>>,
    /// voice167: delayed requests (cellphone conversation after its rings) and ring cues still to play.
    delayed167: Vec<(std::time::Instant, Req)>,
    rings167: Vec<(std::time::Instant, String)>,
    out: Option<AudioOutput>,
    playing: Vec<stilwater_audio::VoiceId>, // play141: lines still sounding (radio ducks under them)
    desk: Desk<Done>, // talk188
    cur188: Option<stilwater_audio::VoiceId>, // talk188: the exclusive line sounding
}
impl State {
    /// talk188: stop the exclusive line.
    fn silence188(&mut self) { if let (Some(v), Some(o)) = (self.cur188.take(), self.out.as_ref()) { o.stop(v); } }
    /// Start a decoded line: its length in seconds.
    fn start188(&mut self, done: &Done) -> Option<f64> {
        let (cue, Some((clip, gain)), sub, _, g167, tag) = done else { return None };
        let secs = clip.pcm.len() as f32 / clip.channels.max(1) as f32 / clip.sample_rate.max(1) as f32;
        if let Some((t, ms)) = sub { log::info!("voice167: subtitle '{t}' ({:.1} s, shown {})", ms.unwrap_or(secs + 0.3), crate::tweak70::subtitles71()); crate::voice167::show_sub(t, ms.unwrap_or(secs + 0.3)); }
        let out = self.out.get_or_insert_with(|| AudioOutput::start(AudioOutputConfig { voices: 4, master_volume: 1.0 }));
        let vol = gain.clamp(0.2, 2.0) * crate::ped_audio::voice_volume55() * g167.clamp(0.0, 1.0);
        let v = out.play_ex(crate::audio::voice(clip, vol), VoiceOpts { bus: Bus::Voice, min_dist: 1.0, max_dist: 0.0 }).ok();
        if let Some(id) = v { self.playing.push(id); } // play141
        if tag.0 != Kind::Other { self.cur188 = v; }
        log::info!("mvoice119: plays {cue} ({secs:.2} s, {:?}, voice {})", tag.0, v.is_some());
        Some(secs as f64)
    }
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
pub(crate) fn play(cue: &str, who: &str) { play188(cue, who, 0); }
/// talk188: with the script's handle. A voice line "said by" the player is a phone conversation (ug_lib.lua
/// audio_play_for_cellphone_force, VERIFIED; the player has no lines of their own).
pub(crate) fn play188(cue: &str, who: &str, h: i64) {
    if !on() || !crate::sfx::enabled() || cue.is_empty() { none188(h); return; }
    log::info!("mvoice119: script line {cue} ({who})");
    let kind = if who.eq_ignore_ascii_case("#PLAYER#") { Kind::Call } else { Kind::Story };
    send(Req::Line(cue.to_owned(), who.to_owned(), 1.0, true, (kind, h)));
}
/// talk188: the passenger about the player's driving: stops the script line that is sounding.
pub(crate) fn play_comment188(cue: &str, who: &str) {
    if !on() || !crate::sfx::enabled() || cue.is_empty() { return; }
    log::info!("mvoice119: driving comment {cue} ({who})");
    send(Req::Line(cue.to_owned(), who.to_owned(), 1.0, true, (Kind::Comment, 0)));
}
/// talk188: combat chatter of a companion (ask `bark_ok188` first).
pub(crate) fn play_companion188(cue: &str, who: &str, gain: f32) {
    if !talk188() { return play_at167(cue, who, gain); }
    if !on() || !crate::sfx::enabled() || cue.is_empty() || gain <= 0.01 { return; }
    log::info!("voice167: companion line {cue} ({who}) gain {gain:.2}");
    ST.with(|s| s.borrow_mut().desk.bark_due = now188() + BARK_DECODE);
    send(Req::Line(cue.to_owned(), who.to_owned(), gain, false, (Kind::Bark, 0)));
}

/// voice167: a native's request with its tag (script.rs voice_lines 3rd field): "cell167:<rings>:<interval s>" = cellphone ring
/// cue (rings x interval, ug_lib audio_play_for_cellphone args 2-3 VERIFIED), "cellconv167:<delay s>" = the call's conversation
/// line after the rings (player answers at once, GUESSED like mission47), anything else = a plain line.
pub(crate) fn play_tagged167(cue: &str, who: &str, tag: &str) {
    let (h, tag) = split188(tag);
    if !on() || !crate::sfx::enabled() || cue.is_empty() { none188(h); return; }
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
        ST.with(|s| s.borrow_mut().delayed167.push((now + std::time::Duration::from_secs_f32(d), Req::Line(cue.to_owned(), who.to_owned(), 1.0, true, (Kind::Call, 0)))));
        return;
    }
    play188(cue, who, h);
}

/// voice167: a mission persona override line said by a ped (ped_audio bark), `gain` = distance falloff from the caller.
pub(crate) fn play_at167(cue: &str, who: &str, gain: f32) {
    if !on() || !crate::sfx::enabled() || cue.is_empty() || gain <= 0.01 { return; }
    log::info!("voice167: override line {cue} ({who}) gain {gain:.2}");
    send(Req::Line(cue.to_owned(), who.to_owned(), gain, false, (Kind::Other, 0)));
}

/// voice167: retail persona situation line (voice_xbox2 section 2) of a character: persona key ("BFHO1"; "" = from the preset
/// via character.xtbl), a mission override for that persona + situation wins (persona_override_persona_start, VERIFIED args).
/// For audio_play_persona_line and other callers (recruit replies).
pub(crate) fn play_persona167(persona: &str, preset: &str, id: u64, situation: &str, gain: f32) { play_persona188(persona, preset, id, situation, gain, 0); }
/// talk188: with the script's handle (then it waits its turn like every script line).
pub(crate) fn play_persona188(persona: &str, preset: &str, id: u64, situation: &str, gain: f32, h: i64) {
    if !on() || !crate::voice167::on() || !crate::sfx::enabled() || situation.is_empty() { none188(h); return; }
    log::info!("voice167: persona line '{situation}' persona '{persona}' preset {preset}");
    send(Req::Persona(persona.to_owned(), preset.to_owned(), id, situation.to_owned(), gain, (if h > 0 { Kind::Story } else { Kind::Other }, h)));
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
    LIVE188.with(|l| l.set(true)); // talk188: handles are tracked from now on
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
        let t = now188();
        for done in ready {
            let tag = done.5;
            if let Some(f) = &done.3 { log::info!("voice167: {} -> foley cue {f} (sfx)", done.0); crate::sfx::play(f, None, done.4.clamp(0.0, 1.0)); s.desk.no_clip(tag, t); continue; }
            if done.1.is_none() { log::warn!("mvoice119: no retail cue for {}", done.0); s.desk.no_clip(tag, t); continue; }
            if !talk188() { let _ = s.start188(&done); continue; }
            let cue = done.0.clone();
            match s.desk.offer(tag, done, t) {
                (Verdict::Play(cut), Some(done)) => {
                    if cut { log::info!("talk188: {cue} cuts the current line"); s.silence188(); crate::voice167::clear_sub(); }
                    if let Some(secs) = s.start188(&done) { s.desk.started(tag, secs, t); }
                }
                (Verdict::Wait, _) => {}
                _ => log::info!("talk188: {cue} ({:?}) dropped, somebody speaks", tag.0),
            }
        }
        if let Some((tag, done)) = s.desk.pop(t) && let Some(secs) = s.start188(&done) { s.desk.started(tag, secs, t); }
    });
}

/// talk188: `r` picks one of `n`, never the one picked last time.
fn pick188(n: usize, last: Option<usize>, r: usize) -> usize {
    let n = n.max(1);
    let k = r % n;
    if talk188() && n > 1 && last == Some(k) { (k + 1 + (r / n) % (n - 1)) % n } else { k }
}

fn loader(rx: Receiver<Req>, tx: Sender<Done>) {
    let t0 = std::time::Instant::now();
    let Some(packs) = crate::audio::default_packs_dir().and_then(|d| sr_formats::vpp::PackSet::open_dir(&d).ok()) else {
        log::warn!("mvoice119: no packfiles");
        while let Ok(c) = rx.recv() { let (c, tag) = match c { Req::Line(c, _, _, _, tag) => (c, tag), Req::Persona(_, _, _, s, _, tag) => (s, tag) }; let _ = tx.send((c, None, None, None, 1.0, tag)); }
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
        let (cue, g167, tag) = match req { Req::Line(cue, _, g, _, tag) => (cue, g, tag), Req::Persona(_, _, _, c, g, tag) => { if tx.send((c, None, None, None, g, tag)).is_err() { return; } continue } };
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
        if tx.send((cue, clip, None, None, g167, tag)).is_err() { return; }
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
    let mut said188: HashMap<String, (usize, usize)> = HashMap::new(); // talk188: cue -> (line, variant) said last
    while let Ok(req) = rx.recv() {
        let (cue, g, res, tag) = match req {
            Req::Line(cue, _, g, sub_ok, tag) => {
                let r = cue.split('|').map(|c| crate::voice167::resolve(table.as_ref(), &voc, &|u| foley.contains(u), c)).find(|r| *r != crate::voice167::Res::None).unwrap_or(crate::voice167::Res::None);
                let r = match r { crate::voice167::Res::Voice(v, t) => crate::voice167::Res::Voice(v, t.filter(|_| sub_ok)), r => r };
                (cue, g, r, tag)
            }
            Req::Persona(persona, preset, id, sit, g, tag) => {
                let key = if persona.trim().is_empty() {
                    let ch = chars.get_or_insert_with(|| packs.read("character.xtbl").map(|b| crate::ped_audio::parse_characters(&String::from_utf8_lossy(&b))).unwrap_or_default());
                    crate::ped_audio::persona_of(ch, &preset, id)
                } else { crate::voice167::key(&persona) };
                let label = format!("{key} '{sit}'");
                if let Some(ov) = crate::voice167::override_for(&key, &[sit.as_str()]) {
                    let r = crate::voice167::resolve(table.as_ref(), &voc, &|u| foley.contains(u), &ov);
                    log::info!("voice167: persona {label} -> mission override {ov}");
                    (label, g, r, tag)
                } else {
                    let v = table.as_ref().map(|t| crate::voice167::persona_lines(t, &voc, &key, &sit)).unwrap_or_default();
                    (label, g, if v.is_empty() { crate::voice167::Res::None } else { crate::voice167::Res::Voice(v, None) }, tag)
                }
            }
        };
        let done: Done = match res {
            crate::voice167::Res::Foley(f) => (cue, None, None, Some(f), g, tag),
            crate::voice167::Res::None => (cue, None, None, None, g, tag),
            crate::voice167::Res::Voice(v, text) => {
                let key188 = cue.split('|').next().unwrap_or("").to_ascii_uppercase();
                let last188 = said188.get(&key188).copied();
                let line188 = pick188(v.len(), last188.map(|l| l.0), rnd());
                let (bank, real) = v[line188].clone();
                let clip = (|| {
                    if !stores.contains_key(&bank) {
                        match crate::audio::load_bank(&packs, &bank) {
                            Ok(s) => { stores.insert(bank.clone(), s); }
                            Err(e) => { log::warn!("mvoice119: bank {bank}: {e:#}"); return None; }
                        }
                    }
                    let st = stores.get_mut(&bank)?;
                    let n = st.variant_count(&bank, &real).max(1);
                    let i = pick188(n, last188.filter(|l| l.0 == line188).map(|l| l.1), rnd() / 7);
                    said188.insert(key188.clone(), (line188, i));
                    let gain = st.cue_gain(&bank, &real);
                    match st.load_variant(&bank, &real, i) {
                        Ok(c) => { log::info!("voice167: {cue} -> {bank}/{real}#{i} ({} table variants)", v.len()); Some((c, gain)) }
                        Err(e) => { log::warn!("mvoice119: {bank}/{real}: {e}"); None }
                    }
                })();
                // retail subtitle = US_Strings[<cue>] (VERIFIED sub_8251EC20), table text as fallback
                let sub = text.map(|t| match strings.get(&real) { Some(sv) => { let (a, ms) = crate::cutscene::subs::split_value(sv); (a, ms) } None => (t, None) });
                (cue, clip, sub, None, g, tag)
            }
        };
        if tx.send(done).is_err() { return; }
    }
}

#[cfg(test)]
mod talk188_tests {
    use super::*;
    fn story(d: &mut Desk<&'static str>, name: &'static str, now: f64) -> i64 {
        let h = d.reserve(now);
        assert_eq!(d.offer((Kind::Story, h), name, now).0, Verdict::Wait);
        h
    }
    fn run(d: &mut Desk<&'static str>, secs: f64, now: f64) -> Option<&'static str> {
        let (tag, name) = d.pop(now)?;
        d.started(tag, secs, now);
        Some(name)
    }
    #[test]
    fn talk188_one_line_at_a_time() {
        let mut d = Desk::default();
        let (a, b) = (story(&mut d, "troy", 0.0), story(&mut d, "julius", 0.0));
        assert_eq!(run(&mut d, 6.0, 0.1), Some("troy"));
        assert!(d.playing(a, 6.0) && d.playing(b, 6.0));
        assert_eq!(run(&mut d, 3.0, 3.0), None, "troy still speaks");
        assert!(!d.playing(a, 6.2) && d.playing(b, 6.2));
        assert_eq!(run(&mut d, 3.0, 6.2), None, "short gap");
        assert_eq!(run(&mut d, 3.0, 6.4), Some("julius"));
        assert!(!d.playing(b, 9.5));
    }
    #[test]
    fn talk188_crash_comment_cuts_the_line() {
        let mut d = Desk::default();
        let a = story(&mut d, "a", 0.0);
        run(&mut d, 10.0, 0.0);
        let b = story(&mut d, "b", 1.0);
        assert_eq!(d.offer((Kind::Comment, 0), "watch it", 2.0), (Verdict::Play(true), Some("watch it")));
        d.started((Kind::Comment, 0), 3.0, 2.0);
        assert!(d.playing(a, 4.9), "the script waits for the comment");
        assert!(!d.playing(a, 5.3), "then goes on, the cut line is gone");
        assert_eq!(run(&mut d, 1.0, 4.0), None);
        assert_eq!(run(&mut d, 1.0, 5.3), Some("b"));
        assert!(d.playing(b, 6.0));
    }
    #[test]
    fn talk188_phone_call_is_never_cut() {
        let mut d = Desk::default();
        assert_eq!(d.offer((Kind::Call, 0), "call", 0.0).0, Verdict::Wait);
        assert_eq!(run(&mut d, 10.0, 0.0), Some("call"));
        assert_eq!(d.offer((Kind::Comment, 0), "c", 1.0).0, Verdict::Drop);
        assert_eq!(d.active(5.0), Some(Kind::Call));
    }
    #[test]
    fn talk188_barks_keep_quiet() {
        let mut d = Desk::default();
        assert!(d.bark_ok(0.0, 12.0));
        assert_eq!(d.offer((Kind::Bark, 0), "nice", 0.0).0, Verdict::Play(false));
        d.started((Kind::Bark, 0), 2.0, 0.0);
        assert!(!d.bark_ok(5.0, 12.0) && d.bark_ok(7.5, 5.0) && d.bark_ok(14.5, 12.0));
        let h = d.reserve(15.0);
        assert!(!d.bark_ok(15.0, 5.0), "a script line is being decoded");
        d.offer((Kind::Story, h), "line", 15.1);
        assert_eq!(d.offer((Kind::Bark, 0), "nice", 15.1).0, Verdict::Drop);
        assert_eq!(d.offer((Kind::Other, 0), "foe", 15.1).0, Verdict::Drop);
    }
    #[test]
    fn talk188_nothing_hangs_the_script() {
        let mut d: Desk<&str> = Desk::default();
        let a = d.reserve(0.0);
        assert!(d.playing(a, 29.0) && !d.playing(a, 31.0), "never decoded");
        let b = d.reserve(40.0);
        d.no_clip((Kind::Story, b), 40.5);
        assert!(d.playing(b, 42.0) && !d.playing(b, 42.6), "missing cue / sound effect: the old 2.5 s");
        assert!(!d.playing(0, 0.0) && !d.playing(-1, 0.0));
    }
    #[test]
    fn talk188_stop_and_mission_end() {
        let mut d = Desk::default();
        let a = story(&mut d, "a", 0.0);
        run(&mut d, 5.0, 0.0);
        let b = story(&mut d, "b", 0.0);
        assert!(!d.stop(b, 1.0) && d.wait.is_empty());
        assert!(d.stop(a, 1.0) && !d.playing(a, 1.0));
        let c = d.reserve(2.0);
        d.flush();
        assert_eq!(d.offer((Kind::Story, c), "late", 2.5).0, Verdict::Drop);
    }
    #[test]
    fn talk188_tags_and_picks() {
        assert_eq!(split188(&tag188(Some(7), "voice")), (7, "voice"));
        assert_eq!(split188(&tag188(None, "cell167:3:1.5")), (0, "cell167:3:1.5"));
        for r in 0..50 { for last in 0..5 { assert_ne!(pick188(5, Some(last), r), last); } }
        assert_eq!(pick188(1, Some(0), 3), 0);
    }
}
