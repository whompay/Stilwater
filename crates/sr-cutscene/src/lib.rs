// SPDX-License-Identifier: Apache-2.0
//! Saints Row 1 `.cts` scene manifests.
//!
//! A `.cts` file is a big-endian-independent, UTF-8-compatible text file.  It
//! is not the binary camera file.  The verified retail layout is a sequence of
//! section headings and directives:
//!
//! ```text
//! #Navpoints
//! $Navpoint: "name"
//! $Type: "ground"
//! $Pos: <x y z>
//! $Orient: [I]
//! +Slate_Name: "slate"
//! #Cutscene
//! $Cutscene: "area"
//! $Start nav: "navpoint"
//! $Box size: min_x min_y min_z max_x max_y max_z
//! ```
//!
//! `#` starts a section, `$` starts a named field, and `+` starts an
//! attribute/flag.  Empty `+Flag` directives are true.  Quoted strings,
//! whitespace-separated numbers, `<...>` vectors, and bracketed tokens are
//! retained as [`Value`] variants.  Unknown sections and fields are retained;
//! this is important because the same file family also describes ordinary
//! world/ambient data.
//!
//! Verified `.cts` content in the shipped corpus:
//!
//! * `#Navpoints` contains named positions, one-angle-or-identity orientation
//!   tokens, slate membership, and chunk links.
//! * `#Cutscene` contains a trigger name, a start-navpoint link, and a six
//!   number bounding box when the manifest describes a cutscene area.
//! * `#Vehicles` and `#Humans` contain object/character placement records;
//!   their `$Start nav` fields link back to `#Navpoints`.  A few human records
//!   are actually props or vehicles, so the parser calls them characters and
//!   preserves their declared type rather than reclassifying them.
//! * Ambient/audio sections contain emitter timing (`$Min ToD`, `$Max ToD`),
//!   volume, and `+File` sound-file names.
//!
//! The following are deliberately *not* decoded here because they are not in
//! `.cts`: camera keyframes and shot intervals are in the paired
//! `.csc_xbox2`; actor animation filenames and cutscene audio playback are
//! selected by generated Lua and/or `cutscene.xtbl`.  [`CtsFile::asset_links`]
//! exposes explicit links that do occur in a text manifest, while preserving
//! the absence of those external links as an empty result.

use glam::Vec3;
use std::fmt;
use thiserror::Error;

/// Errors returned by [`parse`].
#[derive(Debug, Error)]
pub enum Error {
    #[error("CTS line {line}: {message}")]
    Syntax { line: usize, message: String },
}

pub type Result<T> = std::result::Result<T, Error>;

/// Parsed `.cts` document, retaining every recognized directive in order.
#[derive(Clone, Debug, Default)]
pub struct CtsFile {
    /// Sections in source order, including the usually empty `#Cameras` and
    /// terminating `#End` sections.
    pub sections: Vec<Section>,
}

impl CtsFile {
    /// Find a section case-insensitively, ignoring surrounding whitespace.
    pub fn section(&self, name: &str) -> Option<&Section> {
        self.sections
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(name))
    }

    /// Return the typed scene/placement portion of this manifest.
    #[must_use]
    pub fn scene(&self) -> Scene {
        let navpoints = self
            .objects_named("Navpoint")
            .into_iter()
            .filter_map(Navpoint::from_object)
            .collect();
        let cutscenes = self
            .objects_named("Cutscene")
            .into_iter()
            .filter_map(Cutscene::from_object)
            .collect();
        let vehicles = self
            .objects_named("Vehicle")
            .into_iter()
            .filter_map(Vehicle::from_object)
            .collect();
        let characters = self
            .objects_named("Human")
            .into_iter()
            .filter_map(Character::from_object)
            .collect();
        let audio_emitters = self
            .objects_named("Emitter")
            .into_iter()
            .filter_map(AudioEmitter::from_object)
            .collect();
        let objects = ["Object", "Effect", "Mover", "Item", "Prop"]
            .into_iter()
            .flat_map(|kind| self.objects_named(kind))
            .collect();
        let shots = ["Shot", "CameraShot", "Track"]
            .into_iter()
            .flat_map(|kind| self.objects_named(kind))
            .filter_map(Shot::from_object)
            .collect();
        let camera_markers = self
            .section("Cameras")
            .map(|section| section.objects_named("Camera"))
            .unwrap_or_default()
            .into_iter()
            .filter_map(CameraMarker::from_object)
            .collect();
        Scene {
            navpoints,
            cutscenes,
            vehicles,
            characters,
            audio_emitters,
            objects,
            shots,
            camera_markers,
            asset_links: self.asset_links(),
        }
    }

    /// Find explicit text references that look like camera, animation, or
    /// audio assets.  This does not infer the paired `.csc_xbox2` or Lua file.
    #[must_use]
    pub fn asset_links(&self) -> Vec<AssetLink> {
        self.sections
            .iter()
            .flat_map(|section| {
                section.entries.iter().filter_map(move |entry| {
                    let target = entry.value.as_text()?.to_owned();
                    let key = normalize(&entry.key);
                    let target_lower = target.to_ascii_lowercase();
                    let kind = if key.contains("anim") || key.contains("action") {
                        LinkKind::Animation
                    } else if key.contains("camera") {
                        LinkKind::Camera
                    } else if key.contains("audio")
                        || key.contains("sound")
                        || key.contains("voice")
                        || key.contains("music")
                        || (key == "file" && is_audio_name(&target_lower))
                    {
                        LinkKind::Audio
                    } else {
                        return None;
                    };
                    Some(AssetLink {
                        kind,
                        target,
                        section: section.name.clone(),
                        key: entry.key.clone(),
                        line: entry.line,
                    })
                })
            })
            .collect()
    }

    /// Return all objects whose header directive is `$name`, across sections.
    pub fn objects_named(&self, name: &str) -> Vec<Object> {
        self.sections
            .iter()
            .flat_map(|s| s.objects_named(name))
            .collect()
    }
}

/// One `#Section` and its directives.
#[derive(Clone, Debug, Default)]
pub struct Section {
    pub name: String,
    pub entries: Vec<Directive>,
}

impl Section {
    /// Return objects with the requested header in this section.
    pub fn objects_named(&self, name: &str) -> Vec<Object> {
        let mut starts = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.prefix == '$' && e.key.eq_ignore_ascii_case(name))
            .map(|(i, _)| i)
            .peekable();
        let mut result = Vec::new();
        while let Some(start) = starts.next() {
            let header = &self.entries[start];
            let end = starts.peek().copied().unwrap_or(self.entries.len());
            let mut fields = Vec::new();
            let mut attributes = Vec::new();
            for entry in &self.entries[start + 1..end] {
                if entry.prefix == '+' {
                    attributes.push(entry.clone());
                } else {
                    fields.push(entry.clone());
                }
            }
            result.push(Object {
                kind: header.key.clone(),
                name: header.value.as_text().map(str::to_owned),
                line: header.line,
                fields,
                attributes,
            });
        }
        result
    }
}

/// One `$Field: value` or `+Attribute: value` directive.
#[derive(Clone, Debug)]
pub struct Directive {
    pub prefix: char,
    pub key: String,
    pub value: Value,
    pub line: usize,
    /// Number of leading whitespace characters.  It is useful to distinguish
    /// a nested emitter/field from a top-level object in callers that need the
    /// original text hierarchy.
    pub indent: usize,
    /// Following physical lines that start with no `#`/`$`/`+` prefix (for
    /// example the second waypoint of a `$Path:` list), trimmed, in order.
    pub continuation: Vec<String>,
}

/// Values used by CTS directives.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    String(String),
    Number(f32),
    Vector(Vec<f32>),
    Token(String),
    Bool(bool),
    Empty,
    Raw(String),
}

impl Value {
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::String(v) | Self::Token(v) | Self::Raw(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_number(&self) -> Option<f32> {
        match self {
            Self::Number(v) => Some(*v),
            _ => None,
        }
    }

    pub fn as_vector(&self) -> Option<&[f32]> {
        match self {
            Self::Vector(v) => Some(v),
            _ => None,
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::String(v) => write!(f, "\"{v}\""),
            Self::Number(v) => write!(f, "{v}"),
            Self::Vector(v) => write!(f, "<{v:?}>"),
            Self::Token(v) | Self::Raw(v) => f.write_str(v),
            Self::Bool(v) => write!(f, "{v}"),
            Self::Empty => Ok(()),
        }
    }
}

/// A top-level object and the directives following it up to the next object
/// of the same kind.  Nested directives remain in `fields` in source order.
#[derive(Clone, Debug)]
pub struct Object {
    pub kind: String,
    pub name: Option<String>,
    pub line: usize,
    pub fields: Vec<Directive>,
    pub attributes: Vec<Directive>,
}

impl Object {
    pub fn field(&self, key: &str) -> Option<&Directive> {
        self.fields.iter().find(|f| f.key.eq_ignore_ascii_case(key))
    }

    pub fn attribute(&self, key: &str) -> Option<&Directive> {
        self.attributes
            .iter()
            .find(|f| f.key.eq_ignore_ascii_case(key))
    }

    fn text(&self, key: &str) -> Option<String> {
        self.field(key)
            .and_then(|f| f.value.as_text())
            .map(str::to_owned)
    }

    fn number(&self, key: &str) -> Option<f32> {
        self.field(key).and_then(|f| f.value.as_number())
    }

    fn vector(&self, key: &str) -> Option<&[f32]> {
        self.field(key).and_then(|f| f.value.as_vector())
    }
}

/// A navpoint placement record.
#[derive(Clone, Debug)]
pub struct Navpoint {
    pub name: String,
    pub kind: Option<String>,
    pub position: Option<Vec3>,
    pub orientation: Option<Orientation>,
    pub slate_name: Option<String>,
    pub uses_slate: Option<String>,
    pub extra: Object,
}

impl Navpoint {
    fn from_object(object: Object) -> Option<Self> {
        let name = object.name.clone()?;
        let position = object
            .vector("Pos")
            .and_then(|v| (v.len() == 3).then(|| Vec3::new(v[0], v[1], v[2])));
        let orientation = object
            .text("Orient")
            .map(|token| Orientation::from_token(&token));
        Some(Self {
            name,
            kind: object.text("Type"),
            position,
            orientation,
            slate_name: object
                .attribute("Slate_Name")
                .and_then(|f| f.value.as_text())
                .map(str::to_owned),
            uses_slate: object
                .attribute("Uses_Slate")
                .and_then(|f| f.value.as_text())
                .map(str::to_owned),
            extra: object,
        })
    }
}

/// The source token used by `$Orient`, retaining the uncertain non-identity
/// interpretation instead of silently treating it as a quaternion.
#[derive(Clone, Debug, PartialEq)]
pub struct Orientation {
    pub token: String,
    pub angle: Option<f32>,
    pub is_identity: bool,
}

impl Orientation {
    fn from_token(token: &str) -> Self {
        let inner = token
            .strip_prefix('[')
            .and_then(|v| v.strip_suffix(']'))
            .unwrap_or(token)
            .trim();
        let angle = inner.parse::<f32>().ok().filter(|v| v.is_finite());
        Self {
            token: token.to_owned(),
            angle,
            is_identity: inner.eq_ignore_ascii_case("I"),
        }
    }
}

/// A cutscene trigger/area record from `#Cutscene`.
#[derive(Clone, Debug)]
pub struct Cutscene {
    pub name: String,
    pub start_nav: Option<String>,
    pub bounds: Option<Bounds>,
    pub extra: Object,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bounds {
    pub min: Vec3,
    pub max: Vec3,
}

impl Cutscene {
    fn from_object(object: Object) -> Option<Self> {
        let name = object.name.clone()?;
        let bounds = object.vector("Box size").and_then(|v| {
            (v.len() == 6).then(|| Bounds {
                min: Vec3::new(v[0], v[1], v[2]),
                max: Vec3::new(v[3], v[4], v[5]),
            })
        });
        Some(Self {
            name,
            start_nav: object.text("Start nav"),
            bounds,
            extra: object,
        })
    }
}

/// A vehicle placement record from `#Vehicles`.
#[derive(Clone, Debug)]
pub struct Vehicle {
    pub name: String,
    pub vehicle_type: Option<String>,
    pub start_nav: Option<String>,
    pub stream_distance: Option<f32>,
    pub variant: Option<String>,
    pub extra: Object,
}

impl Vehicle {
    fn from_object(object: Object) -> Option<Self> {
        Some(Self {
            name: object.name.clone()?,
            vehicle_type: object.text("Vehicle Type"),
            start_nav: object.text("Start nav"),
            stream_distance: object.number("Stream Distance"),
            variant: object
                .attribute("Variant")
                .and_then(|f| f.value.as_text())
                .map(str::to_owned),
            extra: object,
        })
    }
}

/// A character/prop placement record from `#Humans`.
#[derive(Clone, Debug)]
pub struct Character {
    pub name: String,
    pub character_type: Option<String>,
    pub start_nav: Option<String>,
    pub variant: Option<String>,
    pub extra: Object,
}

impl Character {
    fn from_object(object: Object) -> Option<Self> {
        Some(Self {
            name: object.name.clone()?,
            character_type: object.text("Char type"),
            start_nav: object.text("Start nav"),
            variant: object
                .attribute("Variant")
                .and_then(|f| f.value.as_text())
                .map(str::to_owned),
            extra: object,
        })
    }
}

/// One nested `$Emitter` record.
#[derive(Clone, Debug)]
pub struct AudioEmitter {
    pub name: String,
    pub volume: Option<f32>,
    pub min_delay: Option<f32>,
    pub max_delay: Option<f32>,
    pub min_tod: Option<f32>,
    pub max_tod: Option<f32>,
    pub fade_in: Option<f32>,
    pub fade_out: Option<f32>,
    pub play_type: Option<String>,
    pub files: Vec<String>,
    pub extra: Object,
}

impl AudioEmitter {
    fn from_object(object: Object) -> Option<Self> {
        let files = object
            .attributes
            .iter()
            .filter(|field| field.key.eq_ignore_ascii_case("File"))
            .filter_map(|field| field.value.as_text().map(str::to_owned))
            .collect();
        Some(Self {
            name: object.name.clone()?,
            volume: object.number("Volume"),
            min_delay: object.number("Min Delay"),
            max_delay: object.number("Max Delay"),
            min_tod: object.number("Min ToD"),
            max_tod: object.number("Max ToD"),
            fade_in: object.number("ToD Fade In"),
            fade_out: object.number("ToD Fade Out"),
            play_type: object.text("Play Type"),
            files,
            extra: object,
        })
    }
}

/// A possible text-defined shot/track record.  Retail `.cts` normally has no
/// such records; the type exists so newer manifests remain representable.
#[derive(Clone, Debug)]
pub struct Shot {
    pub name: String,
    pub start: Option<f32>,
    pub end: Option<f32>,
    pub duration: Option<f32>,
    pub extra: Object,
}

impl Shot {
    fn from_object(object: Object) -> Option<Self> {
        Some(Self {
            name: object.name.clone()?,
            start: object
                .number("Start")
                .or_else(|| object.number("Start time")),
            end: object.number("End").or_else(|| object.number("End time")),
            duration: object.number("Duration"),
            extra: object,
        })
    }
}

#[derive(Clone, Debug)]
pub struct CameraMarker {
    pub name: String,
    pub extra: Object,
}

impl CameraMarker {
    fn from_object(object: Object) -> Option<Self> {
        Some(Self {
            name: object.name.clone()?,
            extra: object,
        })
    }
}

/// Typed view of the scene data found in a `.cts` manifest.
#[derive(Clone, Debug, Default)]
pub struct Scene {
    pub navpoints: Vec<Navpoint>,
    pub cutscenes: Vec<Cutscene>,
    pub vehicles: Vec<Vehicle>,
    pub characters: Vec<Character>,
    pub audio_emitters: Vec<AudioEmitter>,
    pub objects: Vec<Object>,
    pub shots: Vec<Shot>,
    pub camera_markers: Vec<CameraMarker>,
    pub asset_links: Vec<AssetLink>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkKind {
    Camera,
    Animation,
    Audio,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetLink {
    pub kind: LinkKind,
    pub target: String,
    pub section: String,
    pub key: String,
    pub line: usize,
}

/// Parse one `.cts` text file.
pub fn parse(data: &[u8]) -> Result<CtsFile> {
    // Retail files are CRLF ASCII; one (phasefive_night_ambients.cts) has
    // Windows-1252 bytes, so decode bytewise (Latin-1) instead of failing.
    let text: String = data.iter().map(|&b| char::from(b)).collect();
    let mut file = CtsFile::default();
    let mut current: Option<Section> = None;

    for (line_index, physical_line) in text.lines().enumerate() {
        let line = line_index + 1;
        let segments = split_directives(physical_line);
        if segments.is_empty() {
            let body = strip_comment(physical_line).trim();
            if !body.is_empty() {
                if let Some(last) = current.as_mut().and_then(|s| s.entries.last_mut()) {
                    last.continuation.push(body.to_owned());
                }
            }
            continue;
        }
        for segment in segments {
            let trimmed = segment.trim();
            if trimmed.is_empty() {
                continue;
            }
            let indent = segment.len() - segment.trim_start().len();
            let Some(prefix) = trimmed.chars().next() else {
                continue;
            };
            match prefix {
                '#' => {
                    let name = trimmed[1..].trim();
                    if name.is_empty() || name.chars().all(|c| c == '-') {
                        continue;
                    }
                    if let Some(section) = current.take() {
                        file.sections.push(section);
                    }
                    current = Some(Section {
                        name: name.to_owned(),
                        entries: Vec::new(),
                    });
                }
                '$' | '+' => {
                    let section = current.get_or_insert_with(|| Section::default());
                    let body = trimmed[1..].trim();
                    let (key, raw_value) = match body.find(':') {
                        Some(colon) => (body[..colon].trim(), body[colon + 1..].trim()),
                        None => (body.trim(), ""),
                    };
                    if key.is_empty() {
                        return Err(Error::Syntax {
                            line,
                            message: "empty directive name".into(),
                        });
                    }
                    section.entries.push(Directive {
                        prefix,
                        key: key.to_owned(),
                        value: parse_value(raw_value, line)?,
                        line,
                        indent,
                        continuation: Vec::new(),
                    });
                }
                _ => {}
            }
        }
    }
    if let Some(section) = current {
        file.sections.push(section);
    }
    Ok(file)
}

fn parse_value(raw: &str, line: usize) -> Result<Value> {
    if raw.is_empty() {
        return Ok(Value::Empty);
    }
    if raw.eq_ignore_ascii_case("true") {
        return Ok(Value::Bool(true));
    }
    if raw.eq_ignore_ascii_case("false") {
        return Ok(Value::Bool(false));
    }
    if raw.starts_with('"') {
        // A single quoted string; anything else (`"a" 3.5`, `"a" END`) is
        // kept verbatim as Raw.
        if let Some(inner) = raw.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
            if !inner.contains('"') {
                return Ok(Value::String(inner.to_owned()));
            }
        }
        return Ok(Value::Raw(raw.to_owned()));
    }
    if raw.starts_with('<') {
        // `<x y z>`; some files separate components with commas.  Anything
        // malformed is kept verbatim.
        if let Some(inner) = raw.strip_prefix('<').and_then(|v| v.strip_suffix('>')) {
            let values: Option<Vec<f32>> = inner
                .split(|c: char| c.is_ascii_whitespace() || c == ',')
                .filter(|t| !t.is_empty())
                .map(|t| t.parse::<f32>().ok().filter(|v| v.is_finite()))
                .collect();
            if let Some(values) = values {
                return Ok(Value::Vector(values));
            }
        }
        return Ok(Value::Raw(raw.to_owned()));
    }
    if raw.starts_with('[') {
        let Some(inner) = raw.strip_prefix('[').and_then(|v| v.strip_suffix(']')) else {
            return Err(Error::Syntax {
                line,
                message: "unterminated bracket token".into(),
            });
        };
        return Ok(Value::Token(inner.trim().to_owned()));
    }
    let parts: Vec<&str> = raw.split_whitespace().collect();
    if parts.len() > 1 {
        let mut values = Vec::with_capacity(parts.len());
        for token in parts {
            let Ok(value) = token.parse::<f32>() else {
                values.clear();
                break;
            };
            if !value.is_finite() {
                return Err(Error::Syntax {
                    line,
                    message: "non-finite number".into(),
                });
            }
            values.push(value);
        }
        if !values.is_empty() {
            return Ok(Value::Vector(values));
        }
    }
    if let Ok(value) = raw.parse::<f32>() {
        if !value.is_finite() {
            return Err(Error::Syntax {
                line,
                message: "non-finite number".into(),
            });
        }
        return Ok(Value::Number(value));
    }
    Ok(Value::Raw(raw.to_owned()))
}

fn strip_comment(line: &str) -> &str {
    let mut clean_end = line.len();
    let mut quoted = false;
    let mut escaped = false;
    for (index, ch) in line.char_indices() {
        if ch == '"' && !escaped {
            quoted = !quoted;
        }
        if !quoted && ch == '/' && line[index..].starts_with("//") {
            clean_end = index;
            break;
        }
        escaped = ch == '\\' && !escaped;
        if ch != '\\' {
            escaped = false;
        }
    }
    &line[..clean_end]
}

fn split_directives(line: &str) -> Vec<&str> {
    let line = strip_comment(line);
    let mut starts = Vec::new();
    let mut quoted = false;
    let mut escaped = false;
    for (index, ch) in line.char_indices() {
        if ch == '"' && !escaped {
            quoted = !quoted;
        }
        if !quoted
            && matches!(ch, '#' | '$' | '+')
            && (index == 0 || is_directive_boundary(line.as_bytes()[index - 1]))
        {
            starts.push(index);
        }
        escaped = ch == '\\' && !escaped;
        if ch != '\\' {
            escaped = false;
        }
    }
    starts
        .iter()
        .copied()
        .enumerate()
        .map(|(i, start)| {
            let end = starts.get(i + 1).copied().unwrap_or(line.len());
            &line[start..end]
        })
        .collect()
}

fn is_directive_boundary(byte: u8) -> bool {
    byte.is_ascii_whitespace() || matches!(byte, b'"' | b'>' | b']')
}

fn normalize(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_ascii_whitespace() && *c != '_')
        .flat_map(char::to_lowercase)
        .collect()
}

fn is_audio_name(value: &str) -> bool {
    [".wav", ".xma", ".xwb", ".bnk", ".sound", ".voice"]
        .iter()
        .any(|suffix| value.ends_with(suffix))
}

/// Parse all `.cts` entries when the project packfile directory is supplied.
/// This is intentionally skipped when `SR1_PACKFILES` is absent so a normal
/// offline crate test does not require the game installation.
#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn typed_scene_keeps_cutscene_placement_and_audio_timing() {
        let data = br#"
#Navpoints
$Navpoint: "slate_1"
$Pos: <1 2 3>
$Orient: [I]
+Slate_Name: "slate"
#Cutscene
$Cutscene: "area"
$Start nav: "slate_1"
$Box size: -1 -2 -3 4 5 6
#Humans
$Human: "actor"
$Char type: "type"
$Start nav: "slate_1"
#Ambients
$Emitter: "voice"
$Volume: 0.5
$Min ToD: 0
$Max ToD: 601
+File: "line.wav"
#End
"#;
        let scene = parse(data).expect("representative CTS").scene();
        assert_eq!(scene.navpoints.len(), 1);
        assert_eq!(
            scene.cutscenes[0].bounds.as_ref().expect("bounds").max,
            glam::Vec3::new(4.0, 5.0, 6.0)
        );
        assert_eq!(scene.characters[0].start_nav.as_deref(), Some("slate_1"));
        assert_eq!(scene.audio_emitters[0].files, vec!["line.wav"]);
        assert_eq!(scene.asset_links[0].kind, super::LinkKind::Audio);
    }
}
