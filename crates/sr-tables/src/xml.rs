// SPDX-License-Identifier: Apache-2.0
//! Tolerant XML -> element tree for `.xtbl` files.
//!
//! Facts about the shipped files (verified over every `.xtbl` in misc,
//! misc2 and variants):
//! - No `<?xml?>` declaration; the root element is `<root>`.
//! - Most files are ASCII/UTF-8 with CRLF line ends. 41 localisation /
//!   customisation tables (`*_text.xtbl`, `Cust*.xtbl`, `StoreExports`,
//!   `MultiStats`, ...) are UTF-16 LE with a `FF FE` BOM.
//! - A few files contain non-UTF-8 bytes; they are decoded as Windows-1252
//!   (Latin-1 fallback for the bytes 0x80..0x9F not in the table).
//! - Attributes are never used for data; everything is element text.
//! - Text is indented with tabs; we trim leading/trailing whitespace of text.
//! - Editor-only metadata sits in `<_Editor>` blocks inside records and in
//!   `<TableTemplates>`, `<TableDescription>` and `<EntryCategories>` next to
//!   `<Table>`; we keep them in the tree (callers can skip `_Editor`).
//!
//! The parser tolerates mismatched/unmatched end tags (closes up to the
//! matching open element, ignores strays) and unknown entities (kept as-is).

use quick_xml::Reader;
use quick_xml::events::Event;

/// One XML element. Text is the concatenation of all direct text/CDATA
/// content, whitespace-trimmed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Element {
    pub name: String,
    pub text: String,
    pub children: Vec<Element>,
}

impl Element {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), ..Default::default() }
    }

    /// First direct child with this name (case-sensitive, like the game's
    /// editor; use [`Element::child_ci`] for case-insensitive).
    pub fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.name == name)
    }

    pub fn child_ci(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.name.eq_ignore_ascii_case(name))
    }

    /// All direct children with this name.
    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }

    /// Walk a `/`-separated path of child names, e.g. `"Model/Filename"`.
    pub fn path(&self, path: &str) -> Option<&Element> {
        let mut e = self;
        for part in path.split('/').filter(|p| !p.is_empty()) {
            e = e.child_ci(part)?;
        }
        Some(e)
    }

    /// Text at a path, `None` if missing or empty.
    pub fn text_at(&self, path: &str) -> Option<&str> {
        self.path(path).map(|e| e.text.as_str()).filter(|t| !t.is_empty())
    }

    pub fn f32_at(&self, path: &str) -> Option<f32> {
        parse_f32(self.text_at(path)?)
    }

    pub fn i64_at(&self, path: &str) -> Option<i64> {
        let t = self.text_at(path)?;
        t.parse().ok().or_else(|| parse_f32(t).map(|f| f as i64))
    }

    pub fn bool_at(&self, path: &str) -> Option<bool> {
        parse_bool(self.text_at(path)?)
    }

    /// Texts of all `item` children under `list`, e.g. `("Flags", "Flag")`.
    pub fn list_at(&self, list: &str, item: &str) -> Vec<String> {
        self.path(list)
            .map(|l| l.children.iter().filter(|c| c.name.eq_ignore_ascii_case(item)).map(|c| c.text.clone()).collect())
            .unwrap_or_default()
    }

    /// Depth-first count of elements in this subtree (including self).
    pub fn count(&self) -> usize {
        1 + self.children.iter().map(Element::count).sum::<usize>()
    }
}

/// Numbers in xtbl use forms like `.3`, `-0.0`, `1.`, `1e-3`, sometimes
/// with a trailing `f` or surrounding spaces.
pub fn parse_f32(t: &str) -> Option<f32> {
    let t = t.trim().trim_end_matches(['f', 'F']);
    t.parse::<f32>().ok()
}

pub fn parse_bool(t: &str) -> Option<bool> {
    match t.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "1" | "on" => Some(true),
        "false" | "no" | "0" | "off" => Some(false),
        _ => None,
    }
}

#[derive(Debug, thiserror::Error)]
pub enum XmlError {
    #[error("xml syntax at byte {pos}: {msg}")]
    Syntax { pos: u64, msg: String },
    #[error("no root element")]
    Empty,
}

/// How the file bytes were decoded (for statistics).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    Windows1252,
}

/// Decode raw bytes to a string, detecting BOMs and falling back to
/// Windows-1252 for invalid UTF-8.
pub fn decode_text(bytes: &[u8]) -> (String, Encoding) {
    if let Some(b) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return (String::from_utf16_lossy(&u), Encoding::Utf16Le);
    }
    if let Some(b) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        return (String::from_utf16_lossy(&u), Encoding::Utf16Be);
    }
    if let Some(b) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return match std::str::from_utf8(b) {
            Ok(s) => (s.to_owned(), Encoding::Utf8Bom),
            Err(_) => (cp1252(b), Encoding::Windows1252),
        };
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => (s.to_owned(), Encoding::Utf8),
        Err(_) => (cp1252(bytes), Encoding::Windows1252),
    }
}

fn cp1252(b: &[u8]) -> String {
    const HI: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž', '\u{8F}', '\u{90}', '‘', '’',
        '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}', 'ž', 'Ÿ',
    ];
    b.iter()
        .map(|&c| if (0x80..0xA0).contains(&c) { HI[(c - 0x80) as usize] } else { c as char })
        .collect()
}

/// Parse raw file bytes into the root element.
pub fn parse_bytes(bytes: &[u8]) -> Result<(Element, Encoding), XmlError> {
    let (s, enc) = decode_text(bytes);
    Ok((parse_str(&s)?, enc))
}

/// Parse an XML string into its root element.
pub fn parse_str(s: &str) -> Result<Element, XmlError> {
    let mut r = Reader::from_str(s);
    {
        let c = r.config_mut();
        c.check_end_names = false;
        c.allow_unmatched_ends = true;
        c.check_comments = false;
        c.allow_dangling_amp = true;
    }
    // Stack of open elements; index 0 is a synthetic document node.
    let mut stack: Vec<Element> = vec![Element::new("#document")];
    let mut texts: Vec<String> = vec![String::new()];
    let close = |stack: &mut Vec<Element>, texts: &mut Vec<String>| {
        let mut e = stack.pop().expect("non-empty");
        let t = texts.pop().unwrap_or_default();
        e.text = t.trim().to_owned();
        stack.last_mut().expect("document").children.push(e);
    };
    loop {
        let ev = r.read_event().map_err(|e| XmlError::Syntax { pos: r.buffer_position(), msg: e.to_string() })?;
        match ev {
            Event::Start(b) => {
                let name = String::from_utf8_lossy(b.name().as_ref()).into_owned();
                stack.push(Element::new(name));
                texts.push(String::new());
            }
            Event::Empty(b) => {
                let name = String::from_utf8_lossy(b.name().as_ref()).into_owned();
                stack.last_mut().expect("document").children.push(Element::new(name));
            }
            Event::End(b) => {
                let name = b.name();
                let name = String::from_utf8_lossy(name.as_ref());
                // Close up to the matching open element; ignore stray ends.
                if let Some(pos) = stack.iter().rposition(|e| e.name == name)
                    && pos > 0
                {
                    while stack.len() > pos {
                        close(&mut stack, &mut texts);
                    }
                }
            }
            Event::Text(t) => {
                let d = t.decode().map(|c| c.into_owned()).unwrap_or_else(|_| String::from_utf8_lossy(&t).into_owned());
                texts.last_mut().expect("text").push_str(&d);
            }
            Event::CData(t) => {
                texts.last_mut().expect("text").push_str(&String::from_utf8_lossy(&t));
            }
            Event::GeneralRef(rf) => {
                let txt = texts.last_mut().expect("text");
                if let Ok(Some(ch)) = rf.resolve_char_ref() {
                    txt.push(ch);
                } else {
                    let n = String::from_utf8_lossy(&rf).into_owned();
                    match n.as_str() {
                        "amp" => txt.push('&'),
                        "lt" => txt.push('<'),
                        "gt" => txt.push('>'),
                        "quot" => txt.push('"'),
                        "apos" => txt.push('\''),
                        _ => {
                            txt.push('&');
                            txt.push_str(&n);
                            txt.push(';');
                        }
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    while stack.len() > 1 {
        close(&mut stack, &mut texts);
    }
    let mut doc = stack.pop().expect("document");
    if doc.children.is_empty() {
        return Err(XmlError::Empty);
    }
    if doc.children.len() == 1 {
        return Ok(doc.children.pop().expect("one"));
    }
    // Several top-level elements: wrap them in a synthetic root.
    doc.name = "root".into();
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tolerant() {
        let e = parse_str("<root><Table><A><Name> x &amp; y </Name><B>1</C></A></Table></root>").unwrap();
        let a = e.path("Table/A").unwrap();
        assert_eq!(a.text_at("Name"), Some("x & y"));
        assert_eq!(a.text_at("B"), Some("1"));
    }

    #[test]
    fn utf16() {
        let s = "<root><a>é</a></root>";
        let mut b = vec![0xFF, 0xFE];
        for u in s.encode_utf16() {
            b.extend_from_slice(&u.to_le_bytes());
        }
        let (e, enc) = parse_bytes(&b).unwrap();
        assert_eq!(enc, Encoding::Utf16Le);
        assert_eq!(e.text_at("a"), Some("é"));
    }
}
