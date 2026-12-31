// SPDX-License-Identifier: Apache-2.0
//! play150 MUSIC150 (#236 'music store has no stock'): Scratch That. VERIFIED retail data: music_store.xtbl = 8 genres
//! (DisplayName string key) with tracks (name, artist, .wma file, Cost $20, Locked); US_Strings "Scratch That sells songs that
//! can be placed in your custom playlists", MP3_CUSTOM_PLAYLIST_TITLE = CUSTOM, MUSIC_STORE_LOCKED = LOCKED (the six
//! 'Unlockable' songs come from the CD collectibles).
//! Ours: the genres are the store tabs, a bought song is owned (saved in SaveGame::unlocked_items "music150:<file>") and plays on
//! an extra car radio station CUSTOM (sfx_radio.rs). GUESSED: every bought song is on the one custom list, in order of purchase
//! (retail has a playlist editor in the pause-menu audio player). STILWATER_MUSIC150=0 = old (empty store, no station).

use std::sync::Mutex;

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MUSIC150").map_or(true, |v| v.trim() != "0"))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    /// US_Strings key of the genre (MUSIC_HIPHOP ...).
    pub genre: String,
    pub name: String,
    pub artist: String,
    /// File without extension, upper case = the XACT music cue.
    pub cue: String,
    pub cost: i64,
    pub locked: bool,
}

const PREFIX: &str = "music150:";
/// Cues of the bought songs, in order of purchase.
static OWNED: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// (cue, "NAME - ARTIST") of the whole stock, for the radio line.
static TITLES: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

fn tag<'a>(b: &'a str, t: &str) -> Option<&'a str> {
    let (o, c) = (format!("<{t}>"), format!("</{t}>"));
    let s = b.find(&o)? + o.len();
    Some(b[s..s + b[s..].find(&c)?].trim())
}
fn unescape(s: &str) -> String { s.replace("&apos;", "'").replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&") }

/// play180: the whole stock (for the pause-menu audio player: genre / name / artist by cue).
static STOCK: Mutex<Vec<Track>> = Mutex::new(Vec::new());
pub fn track(cue: &str) -> Option<Track> { STOCK.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|t| t.cue == cue).cloned() }
pub fn stock_index(cue: &str) -> usize { STOCK.lock().unwrap_or_else(|e| e.into_inner()).iter().position(|t| t.cue == cue).unwrap_or(usize::MAX) }
pub fn stock_at(i: usize) -> Option<Track> { STOCK.lock().unwrap_or_else(|e| e.into_inner()).get(i).cloned() }
pub fn have_stock() -> bool { !STOCK.lock().unwrap_or_else(|e| e.into_inner()).is_empty() }

pub fn parse(xml: &str) -> Vec<Track> {
    let x = &xml[..xml.find("<TableTemplates>").unwrap_or(xml.len())];
    let mut out = Vec::new();
    for g in x.split("<Genre>").skip(1) {
        let genre = tag(g, "DisplayName").unwrap_or("MUSIC_STORE_UNKNOWN").to_ascii_uppercase();
        for t in g.split("<Track>").skip(1) {
            let Some(f) = tag(t, "Filename").filter(|f| !f.is_empty()) else { continue };
            let f = unescape(f);
            let cue = f.rsplit_once('.').map_or(f.as_str(), |x| x.0).trim().to_ascii_uppercase();
            out.push(Track {
                genre: genre.clone(), name: unescape(tag(t, "Track_Name").or_else(|| tag(t, "BuyName")).unwrap_or("?")), artist: unescape(tag(t, "Artist").unwrap_or("")), cue,
                cost: tag(t, "Cost").and_then(|c| c.parse::<f32>().ok()).unwrap_or(20.0) as i64, locked: tag(t, "Locked").is_some_and(|l| l.eq_ignore_ascii_case("true")),
            });
        }
    }
    *TITLES.lock().unwrap_or_else(|e| e.into_inner()) = out.iter().map(|t| (t.cue.clone(), if t.artist.is_empty() { t.name.clone() } else { format!("{} - {}", t.name, t.artist) })).collect();
    if !out.is_empty() { *STOCK.lock().unwrap_or_else(|e| e.into_inner()) = out.clone(); } // play180
    out
}

pub fn title(cue: &str) -> Option<String> { TITLES.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|t| t.0 == cue).map(|t| t.1.clone()) }
pub fn owned() -> Vec<String> { if on() { OWNED.lock().unwrap_or_else(|e| e.into_inner()).clone() } else { Vec::new() } }
pub fn owns(cue: &str) -> bool { OWNED.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|c| c == cue) }
pub fn add(cue: &str) {
    let mut o = OWNED.lock().unwrap_or_else(|e| e.into_inner());
    if !o.iter().any(|c| c == cue) { o.push(cue.to_owned()); drop(o); crate::mp3player180::song_added(cue); } // play180
}

pub fn to_save(g: &mut crate::savefile::SaveGame) {
    g.unlocked_items.retain(|s| !s.starts_with(PREFIX));
    g.unlocked_items.extend(OWNED.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|c| format!("{PREFIX}{c}")));
    crate::mp3player180::to_save(&mut g.unlocked_items); // play180
}
pub fn from_save(g: &crate::savefile::SaveGame) {
    let v: Vec<String> = g.unlocked_items.iter().filter_map(|s| s.strip_prefix(PREFIX)).map(str::to_owned).collect();
    if !v.is_empty() { log::info!("music150: {} bought songs from the save", v.len()); }
    *OWNED.lock().unwrap_or_else(|e| e.into_inner()) = v.clone();
    crate::mp3player180::from_save(&g.unlocked_items, &v); // play180
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn music150_stock_save_and_cues() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let packs = sr_formats::vpp::PackSet::open_dir(&dir).unwrap();
        let t = parse(&String::from_utf8_lossy(&packs.read("music_store.xtbl").unwrap()));
        assert!(t.len() > 200 && t.iter().filter(|x| x.locked).count() == 6);
        assert!(t.iter().filter(|x| !x.locked).all(|x| x.cost == 20));
        // every song of the stock is a cue of a retail music bank
        let mut cues = std::collections::HashSet::new();
        for (_, e) in packs.by_extension("xsb") {
            if !e.name.starts_with("Music") { continue; }
            let Ok(b) = packs.read(&e.name) else { continue };
            if let Ok(x) = sr_xact::SoundBank::parse(&b) { for c in x.list_cues() { cues.insert(c.name.to_ascii_uppercase()); } }
        }
        let missing: Vec<&str> = t.iter().filter(|x| !cues.contains(&x.cue)).map(|x| x.cue.as_str()).collect();
        println!("music150: {} tracks, {} music cues, {} tracks without a cue: {missing:?}", t.len(), cues.len(), missing.len());
        assert!(missing.len() * 10 < t.len(), "most songs playable");
        // save round trip
        let _one = crate::mp3player180::TEST.lock().unwrap_or_else(|e| e.into_inner()); // play180: the player is shared by the tests
        let old = owned();
        let mut g = crate::savefile::SaveGame::default();
        g.unlocked_items.push("map55_hood:x".into());
        add(&t[10].cue);
        to_save(&mut g);
        to_save(&mut g);
        let back = crate::savefile::decode(&crate::savefile::encode(&g).unwrap()).unwrap();
        from_save(&crate::savefile::SaveGame::default());
        assert!(!owns(&t[10].cue));
        from_save(&back);
        assert!(owns(&t[10].cue) && back.unlocked_items.iter().filter(|s| !s.starts_with(crate::mp3player180::PREFIX)).count() == 2 + old.len());
    }
}
