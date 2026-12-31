// SPDX-License-Identifier: Apache-2.0
//! cutscene10: cutscene subtitles. Retail data stores the cue start in
//! `cutscene.xtbl` and the display duration, in milliseconds, after the
//! literal `\\n` separator in the matching `US_Strings.txt` value.
//! For tss_intro, both fields are present for all 22 cues. The retail end is
//! `min(start + duration_ms / 1000, next_start)`; the final cue ends at its
//! own duration. `Hint` is only a text fallback when the string is absent.

/// One subtitle line: [start, end) in cutscene seconds.
#[derive(Clone, Debug)]
pub struct Subtitle {
    pub start: f32,
    pub end: f32,
    pub text: String,
}

fn tag<'a>(s: &'a str, t: &str) -> Option<&'a str> {
    let a = s.find(&format!("<{t}>"))? + t.len() + 2;
    let b = s[a..].find(&format!("</{t}>"))? + a;
    Some(s[a..b].trim())
}

/// `(start, id, hint)` for cutscene `stem` (e.g. `tss_intro`).
pub fn parse_xtbl(xtbl: &str, stem: &str) -> Vec<(f32, String, String)> {
    let mut out = Vec::new();
    let needle = format!("<name>{}</name>", stem.to_ascii_lowercase());
    let lower = xtbl.to_ascii_lowercase();
    let Some(p) = lower.find(&needle) else { return out };
    let rest = &xtbl[p + needle.len()..];
    let rl = &lower[p + needle.len()..];
    let end = [rl.find("</cutscene>"), rl.find("<name>")]
        .into_iter()
        .flatten()
        .min()
        .unwrap_or(rest.len());
    let body = &rest[..end];
    let Some(sp) = body.find("<Subtitles>") else { return out };
    for blk in body[sp..].split("<Subtitle>").skip(1) {
        let (Some(id), Some(st)) = (tag(blk, "DisplayText"), tag(blk, "StartTime")) else { continue };
        let Ok(st) = st.parse::<f32>() else { continue };
        out.push((st, id.to_owned(), tag(blk, "Hint").unwrap_or("").to_owned()));
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

/// `<Soundtracks><Soundtrack><Audio>` cue names of cutscene `stem`.
pub fn soundtracks(xtbl: &str, stem: &str) -> Vec<String> {
    let needle = format!("<name>{}</name>", stem.to_ascii_lowercase());
    let lower = xtbl.to_ascii_lowercase();
    let Some(p) = lower.find(&needle) else { return Vec::new() };
    let rl = &lower[p..];
    let end = rl.find("</cutscene>").unwrap_or(rl.len());
    let body = &xtbl[p..p + end];
    body.split("<Audio>")
        .skip(1)
        .filter_map(|b| b.split("</Audio>").next())
        .map(|a| a.trim().to_owned())
        .filter(|a| !a.is_empty())
        .collect()
}

/// Split a `US_Strings` value into `(text, duration_seconds)`. The suffix is
/// retail subtitle/audio duration in milliseconds, not a guessed word-rate.
pub fn split_value(v: &str) -> (String, Option<f32>) {
    let v = v.trim();
    if let Some(i) = v.rfind("\\n") {
        if let Ok(ms) = v[i + 2..].trim().parse::<f32>() {
            return (v[..i].replace("\\n", " ").trim().to_owned(), Some(ms / 1000.0));
        }
    }
    (v.replace("\\n", " "), None)
}

pub fn build(xtbl: &str, strings: &crate::mission::defs::Strings, stem: &str) -> Vec<Subtitle> {
    let raw = parse_xtbl(xtbl, stem);
    let mut out = Vec::new();
    for (i, (st, id, hint)) in raw.iter().enumerate() {
        let (text, dur) = match strings.get(id) {
            Some(v) => split_value(v),
            None => (hint.clone(), None),
        };
        let next = raw.get(i + 1).map(|n| n.0);
        // s10-tss_subs: no synthetic 4 s duration. Missing retail metadata
        // remains visible until the next cue, which is the only data-backed
        // boundary available; tss_intro never takes this fallback.
        let end = match (dur, next) {
            (Some(d), Some(n)) => (st + d).min(n),
            (Some(d), None) => st + d,
            (None, Some(n)) => n,
            (None, None) => *st,
        };
        // avs18: one sentence group at a time (coord18: the whole 4-line paragraph stayed up for the full
        // speech). Long cues are split at sentence ends into chunks of <= SUB_CHUNK chars, each shown for a
        // share of the cue time proportional to its length (speech rate is ~constant within a cue).
        let text = crate::mission::defs::strip_markup(&text);
        let chunks = split_sentences(&text, SUB_CHUNK);
        let total: usize = chunks.iter().map(|c| c.chars().count().max(1)).sum();
        let mut t0 = *st;
        for (k, c) in chunks.iter().enumerate() {
            let t1 = if k + 1 == chunks.len() { end } else { t0 + (end - st) * c.chars().count().max(1) as f32 / total as f32 };
            out.push(Subtitle { start: t0, end: t1, text: c.clone() });
            t0 = t1;
        }
    }
    out
}

/// avs18: max characters per on-screen subtitle chunk (about two lines at 1280x720).
const SUB_CHUNK: usize = 100;

/// avs18: split `text` at sentence ends (. ! ? followed by a space) and greedily merge consecutive
/// sentences while the chunk stays <= `max` chars. Short text is returned whole.
pub fn split_sentences(text: &str, max: usize) -> Vec<String> {
    if text.chars().count() <= max {
        return vec![text.to_owned()];
    }
    let mut sentences: Vec<String> = Vec::new();
    let mut cur = String::new();
    let cs: Vec<char> = text.chars().collect();
    for (i, &ch) in cs.iter().enumerate() {
        cur.push(ch);
        let end = matches!(ch, '.' | '!' | '?') && cs.get(i + 1).is_none_or(|n| n.is_whitespace()) && !cs.get(i + 1).is_some_and(|n| matches!(n, '.' | '!' | '?'));
        if end {
            let t = cur.trim().to_owned();
            if !t.is_empty() { sentences.push(t); }
            cur.clear();
        }
    }
    let t = cur.trim().to_owned();
    if !t.is_empty() { sentences.push(t); }
    let mut out: Vec<String> = Vec::new();
    for snt in sentences {
        match out.last_mut() {
            Some(l) if l.chars().count() + 1 + snt.chars().count() <= max => { l.push(' '); l.push_str(&snt); }
            _ => out.push(snt),
        }
    }
    out
}

pub fn at(subs: &[Subtitle], t: f32) -> Option<&str> {
    subs.iter().find(|s| t >= s.start && t < s.end).map(|s| s.text.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_long_cue_into_sentences() {
        let t = "Let's get down to business. If we're serious about takin' back the Row, we gotta let them know. Now you break it down. Shit.";
        let c = split_sentences(t, 100);
        assert!(c.len() >= 2, "{c:?}");
        assert!(c.iter().all(|x| x.chars().count() <= 100));
        assert_eq!(c.join(" "), t);
        assert_eq!(split_sentences("Short one.", 100), vec!["Short one.".to_string()]);
    }

    #[test]
    fn xtbl_and_value() {
        let x = "<Cutscene><Name>tss_intro</Name><Subtitles><Subtitle><DisplayText>VOC_A</DisplayText><StartTime>0.5</StartTime><Hint>h</Hint></Subtitle></Subtitles></Cutscene><Cutscene><Name>b</Name>";
        let r = parse_xtbl(x, "tss_intro");
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].0, 0.5);
        assert_eq!(split_value("Watches!\\n7500"), ("Watches!".to_owned(), Some(7.5)));
    }

    #[test]
    fn retail_duration_is_clamped_to_next_cue() {
        let x = "<Cutscene><Name>tss_intro</Name><Subtitles><Subtitle><DisplayText>A</DisplayText><StartTime>0.5</StartTime></Subtitle><Subtitle><DisplayText>B</DisplayText><StartTime>2.0</StartTime></Subtitle></Subtitles></Cutscene>";
        let strings = crate::mission::defs::Strings::parse(
            b"A=a\\n3000\nB=b\\n500\n",
        );
        let got = build(x, &strings, "tss_intro");
        assert_eq!(got[0].end, 2.0);
        assert_eq!(got[1].end, 2.5);
    }
}
