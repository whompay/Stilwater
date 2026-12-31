// SPDX-License-Identifier: Apache-2.0
//! `Table` (one parsed `.xtbl`) and `TableSet` (lazy, cached loading by name
//! from the packfiles).
//!
//! xtbl layout (verified on all shipped files):
//! ```text
//! <root>
//!   <NoSave/>                      optional (mission object lists)
//!   <Table>
//!     <RecordType> <Name>..</Name> fields.. <_Editor><Category>..</Category></_Editor> </RecordType>
//!     ...
//!   </Table>
//!   <TableTemplates>..</TableTemplates>     editor templates
//!   <TableDescription>..</TableDescription> schema: Name/Type/Element tree
//!   <EntryCategories>..</EntryCategories>   editor folders
//! </root>
//! ```
//! Every record has a `<Name>` except a handful of singleton tables
//! (e.g. `gameplay_constants`, `globals`); records keep file order.

use crate::xml::{Element, Encoding, XmlError, parse_bytes};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Debug, thiserror::Error)]
pub enum TableError {
    #[error("{file}: {source}")]
    Xml { file: String, source: XmlError },
    #[error("{0}: no <Table> element")]
    NoTable(String),
    #[error("table not found: {0}")]
    NotFound(String),
    #[error("packfile: {0}")]
    Pack(String),
}

pub type Result<T> = std::result::Result<T, TableError>;

/// One parsed xtbl file.
#[derive(Clone, Debug)]
pub struct Table {
    /// File name as found in the packfile, e.g. `vehicles.xtbl`.
    pub file: String,
    pub encoding: Encoding,
    /// The whole document (`<root>`).
    pub root: Element,
    /// Index of `<Table>` among `root.children`.
    table_idx: usize,
    /// Lower-cased `<Name>` -> record index (first wins).
    by_name: HashMap<String, usize>,
}

impl Table {
    pub fn parse(file: &str, bytes: &[u8]) -> Result<Self> {
        let (root, encoding) = parse_bytes(bytes).map_err(|source| TableError::Xml { file: file.into(), source })?;
        let table_idx = root
            .children
            .iter()
            .position(|c| c.name.eq_ignore_ascii_case("Table"))
            .ok_or_else(|| TableError::NoTable(file.into()))?;
        let mut by_name = HashMap::new();
        for (i, r) in root.children[table_idx].children.iter().enumerate() {
            if let Some(n) = r.text_at("Name") {
                by_name.entry(n.to_ascii_lowercase()).or_insert(i);
            }
        }
        Ok(Self { file: file.into(), encoding, root, table_idx, by_name })
    }

    /// The `<Table>` element.
    pub fn table(&self) -> &Element {
        &self.root.children[self.table_idx]
    }

    /// All records in file order.
    pub fn records(&self) -> &[Element] {
        &self.table().children
    }

    /// Record by `<Name>` (case-insensitive).
    pub fn get(&self, name: &str) -> Option<&Element> {
        self.by_name.get(&name.to_ascii_lowercase()).map(|&i| &self.records()[i])
    }

    /// Record names in file order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.records().iter().filter_map(|r| r.text_at("Name"))
    }

    /// Most common record element name (e.g. `Vehicle`).
    pub fn record_type(&self) -> Option<&str> {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for r in self.records() {
            *counts.entry(r.name.as_str()).or_default() += 1;
        }
        counts.into_iter().max_by_key(|(_, c)| *c).map(|(n, _)| n)
    }

    /// `<TableDescription>` schema, if present.
    pub fn description(&self) -> Option<&Element> {
        self.root.child_ci("TableDescription")
    }
}

/// Loads tables by name from a source of file bytes, caching parsed tables.
pub struct TableSet {
    source: Box<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>,
    cache: Mutex<HashMap<String, Arc<Table>>>,
}

impl TableSet {
    /// Any byte source: `name -> bytes` (name includes `.xtbl`).
    pub fn new(source: impl Fn(&str) -> Option<Vec<u8>> + Send + Sync + 'static) -> Self {
        Self { source: Box::new(source), cache: Mutex::new(HashMap::new()) }
    }

    /// Back the set with every packfile (`misc`, `misc2`, `variants`, ...).
    /// When a name exists in several archives, the first archive in
    /// filename order wins (`misc` before `misc2` before `variants`).
    pub fn from_packset(packs: Arc<sr_formats::vpp::PackSet>) -> Self {
        Self::new(move |n| packs.read(n).ok())
    }

    /// `$SR1_PACKFILES` (or `./packfiles`).
    pub fn open_default() -> Result<Self> {
        let p = sr_formats::vpp::PackSet::open_default().map_err(|e| TableError::Pack(e.to_string()))?;
        Ok(Self::from_packset(Arc::new(p)))
    }

    /// Load (or fetch cached) a table. `.xtbl` is appended if missing.
    pub fn get(&self, name: &str) -> Result<Arc<Table>> {
        let file = if name.to_ascii_lowercase().ends_with(".xtbl") { name.to_string() } else { format!("{name}.xtbl") };
        let key = file.to_ascii_lowercase();
        if let Some(t) = self.cache.lock().unwrap().get(&key) {
            return Ok(t.clone());
        }
        let bytes = (self.source)(&file).ok_or_else(|| TableError::NotFound(file.clone()))?;
        let t = Arc::new(Table::parse(&file, &bytes)?);
        self.cache.lock().unwrap().insert(key, t.clone());
        Ok(t)
    }
}
