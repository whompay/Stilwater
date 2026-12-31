// SPDX-License-Identifier: Apache-2.0
//! Types used by the script-native catalogue.

/// The value category at the Lua/native boundary.
///
/// Object references are strings in the shipped scripts (`#PLAYER#`, placed
/// names, and spawned names). `Handle` is reserved for scheduler or native
/// operation handles returned as Lua numbers. `Number` is the Lua numeric ABI;
/// `Integer` means the generated wrapper converts the value to an integer
/// before dispatch.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum ValueType {
    Any,
    Boolean,
    Number,
    Integer,
    String,
    StringOrNil,
    Table,
    Handle,
    Callback,
}

impl ValueType {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Any => "any",
            Self::Boolean => "bool",
            Self::Number => "number",
            Self::Integer => "integer",
            Self::String => "string",
            Self::StringOrNil => "string|nil",
            Self::Table => "table",
            Self::Handle => "handle",
            Self::Callback => "callback name",
        }
    }
}

/// One positional native argument.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ParamSpec {
    pub name: &'static str,
    pub ty: ValueType,
    pub optional: bool,
}

impl ParamSpec {
    pub const fn new(name: &'static str, ty: ValueType, optional: bool) -> Self {
        Self { name, ty, optional }
    }
}

/// One Lua result. An empty result slice means the native returns no values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReturnSpec {
    pub name: &'static str,
    pub ty: ValueType,
}

impl ReturnSpec {
    pub const fn new(name: &'static str, ty: ValueType) -> Self {
        Self { name, ty }
    }
}

/// Engine subsystem touched by a native.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Subsystem {
    Script,
    Scheduling,
    Streaming,
    World,
    Character,
    Ai,
    Mission,
    Trigger,
    Vehicle,
    Audio,
    Camera,
    Hud,
    Rendering,
    Lighting,
    Notoriety,
    Inventory,
    Phone,
    Cutscene,
    Activity,
    Debug,
}

impl Subsystem {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Script => "script",
            Self::Scheduling => "scheduling",
            Self::Streaming => "streaming",
            Self::World => "world",
            Self::Character => "character",
            Self::Ai => "AI",
            Self::Mission => "mission",
            Self::Trigger => "trigger",
            Self::Vehicle => "vehicle",
            Self::Audio => "audio",
            Self::Camera => "camera",
            Self::Hud => "HUD",
            Self::Rendering => "rendering",
            Self::Lighting => "lighting",
            Self::Notoriety => "notoriety",
            Self::Inventory => "inventory",
            Self::Phone => "phone",
            Self::Cutscene => "cutscene",
            Self::Activity => "activity",
            Self::Debug => "debug",
        }
    }
}

/// Confidence in the complete contract, not merely in the native name.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Confidence {
    /// Registrar, generated wrapper and script call sites agree.
    Verified,
    /// Name and call sites identify the operation, but one or more optional
    /// arguments or internal state transitions remain inferred.
    Guessed,
}

/// Static description of one registered Lua native.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeSpec {
    pub name: &'static str,
    pub address: u32,
    pub call_frequency: u32,
    pub args: &'static [ParamSpec],
    pub returns: &'static [ReturnSpec],
    pub subsystem: Subsystem,
    pub semantics: &'static str,
    pub confidence: Confidence,
}

impl NativeSpec {
    pub const fn verified(&self) -> bool {
        matches!(self.confidence, Confidence::Verified)
    }
}
