//! Standard tables (`defs/tables/`) and controllers' calibration maps (`[calibration]` in a
//! controller file).
//!
//! A standard table says what a table *is*, for any controller: an id such as `spark.base`,
//! a name, a category and the quantities of its values and axes. A calibration map says where
//! one controller keeps each of them in its image and how they are stored. `patina-cal` turns
//! the two into standard tables and back.

use std::{collections::BTreeMap, str::FromStr};

use patina_core::{Quantity, Unit};
use serde::Deserialize;

use crate::{Provenance, TableError};

use crate::schema::parse;

fn quantities(list: &[String], what: &str) -> Result<Vec<Quantity>, String> {
    if list.is_empty() {
        return Err(format!("{what}: list at least one quantity"));
    }
    list.iter().map(|q| q.parse::<Quantity>().map_err(|e| format!("{what}: {e}"))).collect()
}

// ---- Standard tables -----------------------------------------------------------------------

/// What a table is, independent of any controller.
#[derive(Debug, Clone, PartialEq)]
pub struct StandardTable {
    /// `spark.base`, `fuel.injector.dead_time`, `trans.shift.up.1-2`; vendor-scoped ids
    /// (`nissan.…`) for tables no other controller is known to have yet.
    pub id: String,
    pub name: String,
    /// Where it sits in a calibration's tree ("Spark", "Transmission / Shift").
    pub category: String,
    /// What the values may measure; the first is preferred.
    pub values: Vec<Quantity>,
    /// What the columns may measure.
    pub x: Vec<Quantity>,
    /// What the rows may measure; `None` for one-dimensional tables.
    pub y: Option<Vec<Quantity>>,
    pub note: String,
    /// Tables of other tools' definitions known to be this one (`[[table.import]]`).
    pub import: Vec<Import>,
}

/// A table of another tool's definitions that is a standard table, with what its values and
/// axes measure there.
#[derive(Debug, Clone, PartialEq)]
pub struct Import {
    /// The tool: one of [`IMPORT_TOOLS`].
    pub tool: String,
    /// RomRaider: the table's name. TunerPro: words its title contains (case ignored).
    pub name: String,
    pub values: Quantity,
    pub x: Quantity,
    pub y: Option<Quantity>,
    pub provenance: crate::Provenance,
}

/// The tools whose definitions Patina imports.
pub const IMPORT_TOOLS: [&str; 2] = ["romraider", "tunerpro"];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCatalogue {
    #[serde(rename = "table")]
    tables: Vec<RawStandardTable>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStandardTable {
    id: String,
    name: String,
    category: String,
    values: Vec<String>,
    x: Vec<String>,
    y: Option<Vec<String>>,
    #[serde(default)]
    note: String,
    #[serde(default)]
    import: Vec<RawImport>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawImport {
    tool: String,
    name: String,
    values: String,
    x: String,
    y: Option<String>,
    evidence: String,
    #[serde(default)]
    note: String,
}

fn valid_table_id(id: &str) -> bool {
    !id.is_empty() && id.split('.').all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-'))
}

/// Parse one catalogue file (`defs/tables/<group>.toml`).
pub(crate) fn parse_catalogue(text: &str) -> Result<Vec<StandardTable>, String> {
    let raw: RawCatalogue = parse(text)?;
    let mut out = Vec::new();
    for t in raw.tables {
        if !valid_table_id(&t.id) {
            return Err(format!("table id '{}': use lowercase dotted words (letters, digits, _ and -)", t.id));
        }
        let values = quantities(&t.values, &format!("{} values", t.id))?;
        let x = quantities(&t.x, &format!("{} x", t.id))?;
        let y = t.y.as_deref().map(|y| quantities(y, &format!("{} y", t.id))).transpose()?;
        let mut import = Vec::new();
        for i in t.import {
            let what = format!("{} import '{}'", t.id, i.name);
            if !IMPORT_TOOLS.contains(&i.tool.as_str()) {
                return Err(format!("{what}: tool '{}' (known: {})", i.tool, IMPORT_TOOLS.join(", ")));
            }
            let one = |q: &str, allowed: &[Quantity], axis: &str| -> Result<Quantity, String> {
                let q = q.parse::<Quantity>().map_err(|e| format!("{what} {axis}: {e}"))?;
                if allowed.contains(&q) { Ok(q) } else { Err(format!("{what}: {axis} '{q:?}' is not one the table allows")) }
            };
            let iy = match (&i.y, &y) {
                (Some(q), Some(allowed)) => Some(one(q, allowed, "y")?),
                (None, None) => None,
                _ => return Err(format!("{what}: y must be given exactly when the table has rows")),
            };
            import.push(Import {
                values: one(&i.values, &values, "values")?,
                x: one(&i.x, &x, "x")?,
                y: iy,
                provenance: crate::Provenance { evidence: i.evidence.parse()?, note: i.note },
                tool: i.tool,
                name: i.name,
            });
        }
        out.push(StandardTable { values, x, y, id: t.id, name: t.name, category: t.category, note: t.note, import });
    }
    Ok(out)
}

// ---- Calibration maps ----------------------------------------------------------------------

/// How a number is stored in an image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Storage {
    U8,
    I8,
    U16,
    I16,
    U32,
    I32,
    F32,
}

impl Storage {
    pub fn size(self) -> u64 {
        match self {
            Storage::U8 | Storage::I8 => 1,
            Storage::U16 | Storage::I16 => 2,
            Storage::U32 | Storage::I32 | Storage::F32 => 4,
        }
    }

    pub fn is_float(self) -> bool {
        self == Storage::F32
    }

    /// A signed integer.
    pub fn is_signed(self) -> bool {
        matches!(self, Storage::I8 | Storage::I16 | Storage::I32)
    }

    /// Its name in a definition: `u8`, `i16`, `f32`.
    pub fn name(self) -> &'static str {
        match self {
            Storage::U8 => "u8",
            Storage::I8 => "i8",
            Storage::U16 => "u16",
            Storage::I16 => "i16",
            Storage::U32 => "u32",
            Storage::I32 => "i32",
            Storage::F32 => "f32",
        }
    }

    /// The storage of a `bits`-wide number.
    pub fn of(bits: u32, signed: bool, float: bool) -> Result<Storage, String> {
        Ok(match (bits, signed, float) {
            (32, _, true) => Storage::F32,
            (b, _, true) => return Err(format!("{b}-bit floating point is not supported")),
            (8, false, _) => Storage::U8,
            (8, true, _) => Storage::I8,
            (16, false, _) => Storage::U16,
            (16, true, _) => Storage::I16,
            (32, false, _) => Storage::U32,
            (32, true, _) => Storage::I32,
            (b, _, _) => return Err(format!("{b}-bit numbers are not supported")),
        })
    }

    /// The smallest and largest raw value (integers only).
    pub fn raw_range(self) -> (f64, f64) {
        match self {
            Storage::U8 => (0.0, u8::MAX as f64),
            Storage::I8 => (i8::MIN as f64, i8::MAX as f64),
            Storage::U16 => (0.0, u16::MAX as f64),
            Storage::I16 => (i16::MIN as f64, i16::MAX as f64),
            Storage::U32 => (0.0, u32::MAX as f64),
            Storage::I32 => (i32::MIN as f64, i32::MAX as f64),
            Storage::F32 => (f32::MIN as f64, f32::MAX as f64),
        }
    }
}

impl FromStr for Storage {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        const ALL: [Storage; 7] = [Storage::U8, Storage::I8, Storage::U16, Storage::I16, Storage::U32, Storage::I32, Storage::F32];
        ALL.into_iter().find(|t| t.name() == s).ok_or_else(|| format!("storage '{s}': use u8, i8, u16, i16, u32, i32 or f32"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Endian {
    Big,
    Little,
}

/// How a two-dimensional table's cells follow each other in the image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// Row after row (all columns of the first row first).
    Rows,
    /// Column after column.
    Columns,
}

/// From a stored number to the canonical unit: `raw × scale + offset` (or, when
/// `reciprocal`, `scale / raw + offset`) gives a value in `unit`, which is then converted to
/// the quantity's canonical unit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scaling {
    pub scale: f64,
    pub offset: f64,
    pub unit: Unit,
    pub reciprocal: bool,
}

impl Scaling {
    pub fn linear(scale: f64, offset: f64, unit: Unit) -> Self {
        Self { scale, offset, unit, reciprocal: false }
    }

    pub fn to_canonical(&self, raw: f64) -> f64 {
        let v = if self.reciprocal { self.scale / raw + self.offset } else { raw * self.scale + self.offset };
        self.unit.to_canonical(v)
    }

    /// The raw number for a canonical value, not yet rounded.
    pub fn to_raw(&self, v: f64) -> f64 {
        let u = self.unit.from_canonical(v);
        if self.reciprocal { self.scale / (u - self.offset) } else { (u - self.offset) / self.scale }
    }

    /// The canonical values one raw step apart: `canonical = raw × a + b`, or
    /// `canonical = a / raw + b` when the third member is true.
    pub fn grid(&self) -> (f64, f64, bool) {
        let (us, uo) = (self.unit.scale, self.unit.offset);
        (us * self.scale, us * self.offset + uo, self.reciprocal)
    }
}

/// A run of numbers in the image.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub at: u64,
    pub storage: Storage,
    pub scaling: Scaling,
    /// The bits of each stored number that hold the value (shifted down to bit 0); the others
    /// belong to something else and are kept. Integer storage only.
    pub mask: Option<u64>,
}

impl Placement {
    /// The smallest and largest raw number a cell can hold.
    pub fn raw_range(&self) -> (f64, f64) {
        let (mut lo, hi) = match self.mask {
            Some(m) => (0.0, (m >> m.trailing_zeros()) as f64),
            None => self.storage.raw_range(),
        };
        if self.scaling.reciprocal {
            // Zero would be infinite.
            lo = lo.max(1.0);
        }
        (lo, hi)
    }

    /// The bits of one stored number's bytes that belong to this placement, in image order.
    pub fn byte_masks(&self, endian: Endian) -> Vec<u8> {
        let n = self.storage.size() as usize;
        let m = self.mask.unwrap_or(u64::MAX);
        let mut out: Vec<u8> = (0..n).map(|i| ((m >> (8 * (n - 1 - i))) & 0xFF) as u8).collect();
        if endian == Endian::Little {
            out.reverse();
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum AxisSource {
    /// Breakpoints fixed in the controller's code, given in canonical units.
    Fixed(Vec<f64>),
    /// Breakpoints stored in the image.
    Stored { place: Placement, count: usize },
}

#[derive(Debug, Clone, PartialEq)]
pub struct MappedAxis {
    pub quantity: Quantity,
    /// What the controller calls it, when the quantity's name says too little ("Cylinder
    /// filling efficiency" rather than "Engine load").
    pub name: Option<String>,
    pub source: AxisSource,
}

impl MappedAxis {
    pub fn len(&self) -> usize {
        match &self.source {
            AxisSource::Fixed(b) => b.len(),
            AxisSource::Stored { count, .. } => *count,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The bytes this axis occupies, if stored.
    pub fn span(&self) -> Option<(u64, u64)> {
        match &self.source {
            AxisSource::Fixed(_) => None,
            AxisSource::Stored { place, count } => Some((place.at, place.at + place.storage.size() * *count as u64)),
        }
    }
}

/// One table in a controller's image.
#[derive(Debug, Clone, PartialEq)]
pub struct MappedTable {
    /// The standard table's id.
    pub table: String,
    /// A name for this controller's version, when the standard name does not fit.
    pub name: Option<String>,
    /// What the values measure (one of the standard table's value quantities).
    pub quantity: Quantity,
    pub values: Placement,
    pub order: Order,
    pub x: MappedAxis,
    pub y: Option<MappedAxis>,
    /// Limits for editing, in the canonical unit, set by a person. The storage's own range
    /// always applies too.
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub provenance: Provenance,
}

impl MappedTable {
    pub fn cols(&self) -> usize {
        self.x.len()
    }

    pub fn rows(&self) -> usize {
        self.y.as_ref().map_or(1, MappedAxis::len)
    }

    /// The bytes the values occupy.
    pub fn span(&self) -> (u64, u64) {
        let n = (self.rows() * self.cols()) as u64;
        (self.values.at, self.values.at + n * self.values.storage.size())
    }
}

/// How to recognise an image: a calibration ID at a fixed place.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageId {
    pub at: u64,
    pub len: u64,
    pub format: IdFormat,
    /// Known IDs as text: the ASCII, or the number in decimal.
    pub known: Vec<String>,
}

/// How a calibration ID is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IdFormat {
    /// ASCII text (Nissan: `"ZJ05B"`); trailing NUL, 0xFF and spaces are not part of it.
    #[default]
    Ascii,
    /// An unsigned integer in the image's byte order, read as decimal (GM's operating system
    /// and calibration numbers: `12587603`).
    Number,
}

/// A checksum: a named algorithm over a range, stored at `at`.
#[derive(Debug, Clone, PartialEq)]
pub struct Checksum {
    pub algorithm: String,
    /// Bytes covered: `[start, end)`.
    pub range: (u64, u64),
    pub at: u64,
    /// Ranges inside `range` left out of the computation, as if they were not there (other
    /// checksums stored inside the range). The checksum's own place, when inside the range,
    /// is always left out.
    pub skip: Vec<(u64, u64)>,
    /// Algorithm-specific settings, passed through.
    pub params: toml::Table,
}

impl Checksum {
    /// The bytes it occupies.
    pub fn slot(&self) -> (u64, u64) {
        (self.at, self.at + checksum_width(&self.algorithm))
    }

    /// Every range left out of the computation, its own place included, in order and merged.
    pub fn left_out(&self) -> Vec<(u64, u64)> {
        let mut v = self.skip.clone();
        let s = self.slot();
        if s.0 >= self.range.0 && s.1 <= self.range.1 {
            v.push(s);
        }
        v.sort();
        let mut out: Vec<(u64, u64)> = Vec::new();
        for r in v {
            match out.last_mut() {
                Some(l) if r.0 <= l.1 => l.1 = l.1.max(r.1),
                _ => out.push(r),
            }
        }
        out
    }
}

/// Everything needed to read standard tables out of a controller's image and write them back.
#[derive(Debug, Clone, PartialEq)]
pub struct CalibrationMap {
    /// A codec `patina_cal::Registry` knows by this name; `None` for the generic one.
    pub codec: Option<String>,
    pub size: u64,
    pub endian: Endian,
    pub id: Option<ImageId>,
    /// Bytes every image of this controller has at fixed places (GM: `4A FC` closing the boot
    /// block and the image), checked before the ID when identifying an image.
    pub signature: Vec<(u64, Vec<u8>)>,
    pub tables: Vec<MappedTable>,
    pub checksums: Vec<Checksum>,
    pub provenance: Provenance,
}

impl CalibrationMap {
    pub fn table(&self, id: &str) -> Option<&MappedTable> {
        self.tables.iter().find(|t| t.table == id)
    }

    /// Every byte the map lets a build change, with the bits it may change: table values
    /// (only their masks' bits, for masked ones), stored axes and checksums.
    pub fn writable(&self) -> BTreeMap<u64, u8> {
        let mut out = BTreeMap::new();
        let mut all = |s: (u64, u64)| {
            for i in s.0..s.1 {
                out.insert(i, 0xFF);
            }
        };
        for t in &self.tables {
            t.x.span().into_iter().for_each(&mut all);
            t.y.as_ref().and_then(MappedAxis::span).into_iter().for_each(&mut all);
        }
        for c in &self.checksums {
            all(c.slot());
        }
        for t in &self.tables {
            let masks = t.values.byte_masks(self.endian);
            let (start, end) = t.span();
            for (k, i) in (start..end).enumerate() {
                *out.entry(i).or_insert(0) |= masks[k % masks.len()];
            }
        }
        out
    }
}

/// Bytes a checksum occupies, from its algorithm's name (`sum16` → 2). Vendor algorithms
/// state it with a trailing number too.
pub fn checksum_width(algorithm: &str) -> u64 {
    let digits: String = algorithm.chars().rev().take_while(char::is_ascii_digit).collect();
    let bits: u64 = digits.chars().rev().collect::<String>().parse().unwrap_or(32);
    bits.div_ceil(8)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawCalibration {
    codec: Option<String>,
    size: u64,
    endian: String,
    id: Option<RawImageId>,
    #[serde(default)]
    signature: Vec<RawSignature>,
    #[serde(rename = "table", default)]
    tables: Vec<RawMappedTable>,
    #[serde(rename = "checksum", default)]
    checksums: Vec<RawChecksum>,
    evidence: String,
    #[serde(default)]
    note: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawImageId {
    at: u64,
    len: u64,
    #[serde(default)]
    format: IdFormat,
    #[serde(default)]
    known: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSignature {
    at: u64,
    /// Hex digits: `"4afc"`.
    bytes: String,
}

// No `deny_unknown_fields` here: the algorithm's own settings are the remaining keys.
#[derive(Deserialize)]
pub(crate) struct RawChecksum {
    algorithm: String,
    range: [u64; 2],
    at: u64,
    #[serde(default)]
    skip: Vec<[u64; 2]>,
    #[serde(flatten)]
    params: toml::Table,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMappedTable {
    table: String,
    name: Option<String>,
    quantity: Option<String>,
    at: u64,
    storage: String,
    #[serde(default = "one")]
    scale: f64,
    #[serde(default)]
    offset: f64,
    unit: Option<String>,
    #[serde(default)]
    reciprocal: bool,
    mask: Option<u64>,
    #[serde(default = "rows")]
    order: String,
    x: RawAxis,
    y: Option<RawAxis>,
    min: Option<f64>,
    max: Option<f64>,
    evidence: String,
    #[serde(default)]
    note: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAxis {
    quantity: String,
    name: Option<String>,
    /// Fixed breakpoints, in `unit`.
    breakpoints: Option<Vec<f64>>,
    at: Option<u64>,
    storage: Option<String>,
    count: Option<usize>,
    #[serde(default = "one")]
    scale: f64,
    #[serde(default)]
    offset: f64,
    unit: Option<String>,
    #[serde(default)]
    reciprocal: bool,
}

fn one() -> f64 {
    1.0
}

fn rows() -> String {
    "rows".into()
}

fn unit(q: Quantity, id: Option<&str>, what: &str) -> Result<Unit, String> {
    match id {
        None => Ok(q.canonical()),
        Some(u) => q.unit(u).ok_or_else(|| {
            let known: Vec<_> = q.units().iter().map(|u| u.id).collect();
            format!("{what}: unit '{u}' is not a unit of {q} (use {})", known.join(", "))
        }),
    }
}

fn scaling(scale: f64, offset: f64, unit: Unit, reciprocal: bool, what: &str) -> Result<Scaling, String> {
    if !(scale.is_finite() && scale != 0.0 && offset.is_finite()) {
        return Err(format!("{what}: scale must be a non-zero number"));
    }
    Ok(Scaling { scale, offset, unit, reciprocal })
}

fn placement(at: u64, storage: &str, scaling: Scaling, mask: Option<u64>, what: &str) -> Result<Placement, String> {
    let storage: Storage = storage.parse().map_err(|e| format!("{what}: {e}"))?;
    if scaling.reciprocal && !matches!(storage, Storage::U8 | Storage::U16 | Storage::U32) {
        return Err(format!("{what}: reciprocal scaling needs unsigned integer storage"));
    }
    if let Some(m) = mask {
        let bits = storage.size() * 8;
        if storage.is_float() || m == 0 || (bits < 64 && m >> bits != 0) {
            return Err(format!("{what}: mask {m:#x} must be non-zero and fit in {storage:?}"));
        }
        if !matches!(storage, Storage::U8 | Storage::U16 | Storage::U32) {
            return Err(format!("{what}: a mask needs unsigned integer storage"));
        }
    }
    Ok(Placement { at, storage, scaling, mask })
}

fn axis(raw: RawAxis, allowed: &[Quantity], what: &str) -> Result<MappedAxis, String> {
    let quantity: Quantity = raw.quantity.parse().map_err(|e| format!("{what}: {e}"))?;
    if !allowed.contains(&quantity) {
        let names: Vec<_> = allowed.iter().map(|q| q.name()).collect();
        return Err(format!("{what}: {quantity} is not one of {}", names.join(", ")));
    }
    let u = unit(quantity, raw.unit.as_deref(), what)?;
    let source = match (raw.breakpoints, raw.at, raw.storage, raw.count) {
        (Some(b), None, None, None) => {
            if b.is_empty() {
                return Err(format!("{what}: no breakpoints"));
            }
            if raw.reciprocal {
                return Err(format!("{what}: fixed breakpoints cannot be reciprocal"));
            }
            AxisSource::Fixed(b.iter().map(|v| u.to_canonical(*v * raw.scale + raw.offset)).collect())
        }
        (None, Some(at), Some(storage), Some(count)) => {
            if count == 0 {
                return Err(format!("{what}: count must be at least 1"));
            }
            AxisSource::Stored { place: placement(at, &storage, scaling(raw.scale, raw.offset, u, raw.reciprocal, what)?, None, what)?, count }
        }
        _ => {
            return Err(format!("{what}: give either breakpoints, or at + storage + count"));
        }
    };
    Ok(MappedAxis { quantity, name: raw.name, source })
}

/// A place in the image a calibration map writes: a table's values or axis, or a checksum.
struct Span {
    start: u64,
    end: u64,
    label: String,
    table: Option<String>,
    axis: bool,
    mask: Option<u64>,
}

fn overlaps(a: (u64, u64), b: (u64, u64)) -> bool {
    a.0 < b.1 && b.0 < a.1
}

/// One `[[calibration.table]]`, checked against the standard table it maps and the tables
/// mapped before it.
fn mapped_table(t: RawMappedTable, catalogue: &BTreeMap<String, StandardTable>, done: &[MappedTable]) -> Result<MappedTable, String> {
    let what = format!("calibration table {}", t.table);
    let Some(std) = catalogue.get(&t.table) else {
        return Err(format!("{what}: no standard table with that id in defs/tables"));
    };
    if done.iter().any(|m| m.table == t.table) {
        return Err(format!("{what}: mapped twice"));
    }
    let quantity = match &t.quantity {
        None => std.values[0],
        Some(q) => {
            let q: Quantity = q.parse().map_err(|e| format!("{what}: {e}"))?;
            if !std.values.contains(&q) {
                return Err(format!("{what}: values cannot be {q} for this table"));
            }
            q
        }
    };
    let u = unit(quantity, t.unit.as_deref(), &what)?;
    let order = match t.order.as_str() {
        "rows" => Order::Rows,
        "columns" => Order::Columns,
        other => return Err(format!("{what}: order '{other}': use rows or columns")),
    };
    let x = axis(t.x, &std.x, &format!("{what} x"))?;
    let y = match (t.y, &std.y) {
        (Some(y), Some(allowed)) => Some(axis(y, allowed, &format!("{what} y"))?),
        (None, None) => None,
        (Some(_), None) => return Err(format!("{what}: this standard table has no y axis")),
        (None, Some(_)) => return Err(format!("{what}: this standard table needs a y axis")),
    };
    if let (Some(lo), Some(hi)) = (t.min, t.max) {
        if lo > hi {
            return Err(format!("{what}: min is above max"));
        }
    }
    Ok(MappedTable {
        table: t.table,
        name: t.name,
        quantity,
        values: placement(t.at, &t.storage, scaling(t.scale, t.offset, u, t.reciprocal, &what)?, t.mask, &what)?,
        order,
        x,
        y,
        min: t.min,
        max: t.max,
        provenance: Provenance { evidence: t.evidence.parse()?, note: t.note },
    })
}

/// A controller's `[calibration]`: a failure that is one table's names it.
pub(crate) fn calibration(raw: RawCalibration, catalogue: &BTreeMap<String, StandardTable>) -> Result<CalibrationMap, TableError> {
    let endian = match raw.endian.as_str() {
        "big" => Endian::Big,
        "little" => Endian::Little,
        other => return Err(format!("calibration endian '{other}': use big or little").into()),
    };
    let provenance = Provenance { evidence: raw.evidence.parse()?, note: raw.note };
    let mut tables = Vec::new();
    for t in raw.tables {
        let table = t.table.clone();
        tables.push(mapped_table(t, catalogue, &tables).map_err(|message| TableError { table: Some(table), message })?);
    }
    let checksums = parse_checksums(raw.checksums)?;
    let id = match raw.id {
        Some(i) => {
            if i.len == 0 {
                return Err("calibration id: len must be at least 1".to_string().into());
            }
            match i.format {
                IdFormat::Ascii => {
                    if i.known.iter().any(|k| k.len() as u64 > i.len || !k.is_ascii()) {
                        return Err("calibration id: known ids must be ASCII and fit in len".to_string().into());
                    }
                }
                IdFormat::Number => {
                    if i.len > 8 {
                        return Err("calibration id: a number is at most 8 bytes".to_string().into());
                    }
                    let max = if i.len == 8 { u64::MAX } else { (1u64 << (8 * i.len)) - 1 };
                    if i.known.iter().any(|k| k.parse::<u64>().map_or(true, |n| n > max)) {
                        return Err("calibration id: known ids must be decimal numbers that fit in len".to_string().into());
                    }
                }
            }
            Some(ImageId { at: i.at, len: i.len, format: i.format, known: i.known })
        }
        None => None,
    };
    let mut signature = Vec::new();
    for s in raw.signature {
        let hex: String = s.bytes.chars().filter(|c| !c.is_whitespace()).collect();
        let bytes: Option<Vec<u8>> = (hex.len() % 2 == 0 && !hex.is_empty())
            .then(|| (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok()).collect())
            .flatten();
        let bytes = bytes.ok_or_else(|| format!("signature at {:#x}: bytes must be hex digits, two per byte", s.at))?;
        if s.at + bytes.len() as u64 > raw.size {
            return Err(format!("signature at {:#x}: past the end of the image", s.at).into());
        }
        signature.push((s.at, bytes));
    }
    let map = CalibrationMap { codec: raw.codec, size: raw.size, endian, id, signature, tables, checksums, provenance };
    // Everything inside the image, and nothing written twice.
    let mut spans: Vec<Span> = Vec::new();
    for t in &map.tables {
        let of = |label: String, (start, end): (u64, u64), axis: bool, mask: Option<u64>| Span { start, end, label, table: Some(t.table.clone()), axis, mask };
        spans.push(of(format!("table {}", t.table), t.span(), false, t.values.mask));
        if let Some(s) = t.x.span() {
            spans.push(of(format!("table {} x axis", t.table), s, true, None));
        }
        if let Some(s) = t.y.as_ref().and_then(MappedAxis::span) {
            spans.push(of(format!("table {} y axis", t.table), s, true, None));
        }
    }
    for c in &map.checksums {
        let (start, end) = c.slot();
        spans.push(Span { start, end, label: format!("checksum at {:#x}", c.at), table: None, axis: false, mask: None });
        if c.range.1 > map.size {
            return Err(format!("checksum at {:#x}: range ends past the image ({} bytes)", c.at, map.size).into());
        }
    }
    if let Some(i) = &map.id {
        if i.at + i.len > map.size {
            return Err(TableError::from("calibration id: past the end of the image".to_string()));
        }
    }
    for (i, a) in spans.iter().enumerate() {
        if a.end > map.size {
            return Err(TableError { table: a.table.clone(), message: format!("{}: ends past the image ({} bytes)", a.label, map.size) });
        }
        if let Some(b) = spans[i + 1..].iter().find(|b| overlaps((a.start, a.end), (b.start, b.end))) {
            let same = a.start == b.start && a.end == b.end;
            // Two tables may share an axis: the same placement and length.
            if same && a.axis && b.axis {
                continue;
            }
            // Or the same numbers, each holding different bits.
            if let (Some(ma), Some(mb)) = (a.mask, b.mask) {
                if same && ma & mb == 0 {
                    continue;
                }
            }
            // The later table is the one at fault (a checksum is not a table).
            return Err(TableError { table: b.table.clone().or_else(|| a.table.clone()), message: format!("{} overlaps {}", a.label, b.label) });
        }
    }
    Ok(map)
}

/// Checksum entries (`[[calibration.checksum]]`, or a patch's `[[checksum]]`), checked one by
/// one; their ranges against the image's size are checked by the caller.
pub(crate) fn parse_checksums(raw: Vec<RawChecksum>) -> Result<Vec<Checksum>, String> {
    let mut checksums = Vec::new();
    for c in raw {
        let what = format!("checksum at {:#x}", c.at);
        if c.range[0] >= c.range[1] {
            return Err(format!("{what}: empty range"));
        }
        let width = checksum_width(&c.algorithm);
        let (slot, range) = ((c.at, c.at + width), (c.range[0], c.range[1]));
        let inside = slot.0 >= range.0 && slot.1 <= range.1;
        if overlaps(slot, range) && !inside {
            return Err(format!("{what}: it straddles the edge of the range it covers"));
        }
        let mut skip = Vec::new();
        for [s, e] in c.skip {
            if s >= e || s < range.0 || e > range.1 {
                return Err(format!("{what}: skip [{s:#x}, {e:#x}) must be a non-empty part of the range"));
            }
            skip.push((s, e));
        }
        checksums.push(Checksum { algorithm: c.algorithm, range, at: c.at, skip, params: c.params });
    }
    Ok(checksums)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_and_widths() {
        assert!(valid_table_id("trans.shift.up.1-2"));
        assert!(valid_table_id("nissan.idle_target"));
        assert!(!valid_table_id("Spark.Base"));
        assert!(!valid_table_id("spark..base"));
        assert_eq!(checksum_width("sum16"), 2);
        assert_eq!(checksum_width("crc32"), 4);
        assert_eq!(checksum_width("sum8"), 1);
    }

    #[test]
    fn masks_and_left_out_ranges() {
        let p = Placement { at: 0x10, storage: Storage::U16, scaling: Scaling::linear(1.0, 0.0, Quantity::Count.canonical()), mask: Some(0x0FF0) };
        assert_eq!(p.raw_range(), (0.0, 255.0));
        assert_eq!(p.byte_masks(Endian::Big), vec![0x0F, 0xF0]);
        assert_eq!(p.byte_masks(Endian::Little), vec![0xF0, 0x0F]);
        let c = Checksum { algorithm: "sum32".into(), range: (0, 0x100), at: 0x20, skip: vec![(0x24, 0x28), (0x40, 0x44)], params: toml::Table::new() };
        assert_eq!(c.left_out(), vec![(0x20, 0x28), (0x40, 0x44)]);
    }

    #[test]
    fn scaling_converts_units() {
        let s = Scaling::linear(1.0, -40.0, Quantity::Temperature.unit("degF").unwrap());
        assert!((s.to_canonical(252.0) - 100.0).abs() < 1e-9, "212 °F");
        assert!((s.to_raw(100.0) - 252.0).abs() < 1e-9);
        // Target AFR stored as 1881.6 / raw: raw 128 is 14.7 AFR, lambda 1.
        let r = Scaling { reciprocal: true, ..Scaling::linear(1881.6, 0.0, Quantity::Lambda.unit("AFR").unwrap()) };
        assert!((r.to_canonical(128.0) - 1.0).abs() < 1e-12);
        assert!((r.to_raw(0.8) - 160.0).abs() < 1e-9);
        let (a, b, reciprocal) = r.grid();
        assert!((a - 128.0).abs() < 1e-9 && b == 0.0 && reciprocal);
    }
}
