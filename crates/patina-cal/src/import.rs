//! What the interfaces that convert another tool's definitions into Patina's share (RomRaider,
//! TunerPro): TOML text and ids, the axes, tables and catalogue entries a converted calibration
//! map writes, its checksums and their order, the overlap check that keeps two converted
//! tables off the same bytes, the other tool's scaling expressions ([`expr`]), the units
//! lexicon ([`units`]), and finding and keeping the definition files.

pub mod expr;
pub mod units;

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use patina_core::Quantity;
use patina_defs::{Checksum, Storage, checksum_width};

use expr::{Form, num};

/// `nissan`, `target_afr_map_16x16`.
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_matches('_').to_string()
}

/// A TOML string.
pub fn q(s: &str) -> String {
    toml::Value::String(s.to_string()).to_string()
}

/// A standard table's entry in a generated catalogue.
#[derive(Debug, Clone, PartialEq)]
pub struct CatEntry {
    pub id: String,
    pub name: String,
    pub category: String,
    pub values: Quantity,
    pub x: Quantity,
    pub y: Option<Quantity>,
    pub note: String,
}

impl CatEntry {
    pub fn same_shape(&self, o: &CatEntry) -> bool {
        self.values == o.values && self.x == o.x && self.y == o.y
    }

    pub fn toml(&self) -> String {
        let mut s = String::new();
        let _ = writeln!(s);
        let _ = writeln!(s, "[[table]]");
        let _ = writeln!(s, "id = {}", q(&self.id));
        let _ = writeln!(s, "name = {}", q(&self.name));
        let _ = writeln!(s, "category = {}", q(&self.category));
        let _ = writeln!(s, "values = [{}]", q(self.values.name()));
        let _ = writeln!(s, "x = [{}]", q(self.x.name()));
        if let Some(y) = self.y {
            let _ = writeln!(s, "y = [{}]", q(y.name()));
        }
        if !self.note.is_empty() {
            let _ = writeln!(s, "note = {}", q(&self.note));
        }
        s
    }
}

#[derive(Debug, Clone)]
pub enum AxisSrc {
    Fixed(Vec<f64>),
    Stored { at: u64, storage: Storage, count: usize, form: Form },
}

#[derive(Debug, Clone)]
pub struct Axis {
    pub quantity: Quantity,
    pub unit: Option<&'static str>,
    pub name: String,
    pub src: AxisSrc,
}

impl Axis {
    /// The same axis as quantity `q`, when its unit means the same there (a percentage of
    /// cylinder filling is an engine load).
    pub fn retag(self, q: Quantity) -> Option<Axis> {
        if self.quantity == q {
            return Some(self);
        }
        let fits = match self.unit {
            Some(u) => q.unit(u).is_some(),
            None => self.quantity.canonical().symbol == q.canonical().symbol && !q.canonical().symbol.is_empty(),
        };
        fits.then_some(Axis { quantity: q, ..self })
    }

    pub fn span(&self) -> Option<Span> {
        match &self.src {
            AxisSrc::Fixed(_) => None,
            AxisSrc::Stored { at, storage, count, .. } => Some(Span { s: *at, e: at + *count as u64 * storage.size(), mask: None, axis: true }),
        }
    }

    pub fn toml(&self) -> String {
        let mut parts = vec![format!("quantity = {}", q(self.quantity.name()))];
        if !self.name.is_empty() {
            parts.push(format!("name = {}", q(&self.name)));
        }
        if let Some(u) = self.unit {
            parts.push(format!("unit = {}", q(u)));
        }
        match &self.src {
            AxisSrc::Fixed(b) => {
                let list: Vec<String> = b.iter().map(|v| num(*v)).collect();
                parts.push(format!("breakpoints = [{}]", list.join(", ")));
            }
            AxisSrc::Stored { at, storage, count, form } => {
                parts.push(format!("at = {at:#x}"));
                parts.push(format!("storage = \"{}\"", storage.name()));
                parts.push(format!("count = {count}"));
                parts.extend(expr::keys(*form));
            }
        }
        format!("{{ {} }}", parts.join(", "))
    }
}

impl Axis {
    #[allow(clippy::len_without_is_empty)] // an axis always has a breakpoint
    pub fn len(&self) -> usize {
        match &self.src {
            AxisSrc::Fixed(b) => b.len(),
            AxisSrc::Stored { count, .. } => *count,
        }
    }
}

/// Bytes something occupies, for finding overlaps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    pub s: u64,
    pub e: u64,
    pub mask: Option<u64>,
    pub axis: bool,
}

impl Span {
    pub fn clashes(&self, o: &Span) -> bool {
        if !(self.s < o.e && o.s < self.e) {
            return false;
        }
        let same = self.s == o.s && self.e == o.e;
        // A shared axis, or the same numbers holding different bits.
        let shared_axis = same && self.axis && o.axis;
        let disjoint_bits = same && matches!((self.mask, o.mask), (Some(a), Some(b)) if a & b == 0);
        !(shared_axis || disjoint_bits)
    }
}

/// An axis's name without the unit Patina now shows itself (`Engine speed (rpm)` → `Engine
/// speed`); a plain number keeps its whole name.
pub fn axis_name(name: &str, q: Quantity) -> String {
    let n = name.trim();
    if q == Quantity::Number {
        return n.to_string();
    }
    match n.rsplit_once('(') {
        Some((head, _)) if !head.trim().is_empty() => head.trim().to_string(),
        _ => n.to_string(),
    }
}

/// A table converted and ready to write into a calibration map, with `source`, what the
/// importer keeps of where it came from.
#[derive(Debug, Clone)]
pub struct MappedTable<S> {
    pub source: S,
    pub id: String,
    /// The definition's name for a table mapped to a standard table.
    pub name: Option<String>,
    pub standard: bool,
    pub dims: u8,
    pub at: u64,
    pub storage: Storage,
    pub form: Form,
    pub unit: Option<&'static str>,
    pub quantity: Quantity,
    pub mask: Option<u64>,
    pub columns: bool,
    pub x: Axis,
    pub y: Option<Axis>,
    pub cat: CatEntry,
}

impl<S> MappedTable<S> {
    /// The bytes it occupies: its values, and its stored axes.
    pub fn spans(&self) -> Vec<Span> {
        let cells = self.x.len() * self.y.as_ref().map_or(1, Axis::len);
        let mut v = vec![Span { s: self.at, e: self.at + cells as u64 * self.storage.size(), mask: self.mask, axis: false }];
        v.extend(self.x.span());
        v.extend(self.y.as_ref().and_then(Axis::span));
        v
    }

    /// Its `[[calibration.table]]` entry, graded W (web-unverified), with `note` saying where it came from.
    pub fn toml(&self, note: &str) -> String {
        let mut s = String::new();
        let _ = writeln!(s, "[[calibration.table]]");
        let _ = writeln!(s, "table = {}", q(&self.id));
        if let Some(n) = &self.name {
            let _ = writeln!(s, "name = {}", q(n));
        }
        let _ = writeln!(s, "quantity = {}", q(self.quantity.name()));
        let _ = writeln!(s, "at = {:#x}", self.at);
        let _ = writeln!(s, "storage = \"{}\"", self.storage.name());
        for k in expr::keys(self.form) {
            let _ = writeln!(s, "{k}");
        }
        if let Some(u) = self.unit {
            let _ = writeln!(s, "unit = {}", q(u));
        }
        if let Some(m) = self.mask {
            let _ = writeln!(s, "mask = {m:#x}");
        }
        if self.columns && self.y.is_some() {
            let _ = writeln!(s, "order = \"columns\"");
        }
        let _ = writeln!(s, "x = {}", self.x.toml());
        if let Some(y) = &self.y {
            let _ = writeln!(s, "y = {}", y.toml());
        }
        let _ = writeln!(s, "evidence = \"W\"");
        let _ = writeln!(s, "note = {}", q(note));
        s
    }
}

/// A checksum's `[[calibration.checksum]]` entry, after `comment` lines when given.
pub fn checksum_toml(c: &Checksum, comment: Option<&str>) -> String {
    let mut t = String::new();
    for line in comment.into_iter().flat_map(str::lines) {
        let _ = writeln!(t, "# {line}");
    }
    let _ = writeln!(t, "[[calibration.checksum]]");
    let _ = writeln!(t, "algorithm = \"{}\"", c.algorithm);
    let _ = writeln!(t, "range = [{:#x}, {:#x}]", c.range.0, c.range.1);
    let _ = writeln!(t, "at = {:#x}", c.at);
    if !c.skip.is_empty() {
        let list: Vec<String> = c.skip.iter().map(|(s, e)| format!("[{s:#x}, {e:#x}]")).collect();
        let _ = writeln!(t, "skip = [{}]", list.join(", "));
    }
    for (k, v) in &c.params {
        if !(k == "store" && v.as_str() == Some("value")) {
            let _ = writeln!(t, "{k} = {v}");
        }
    }
    t
}

/// The order to compute `list` in: each checksum after every checksum stored inside what it
/// sums (and not left out of it). An error when two each cover the other.
pub fn checksum_order(list: &[Checksum]) -> Result<Vec<usize>, String> {
    let inside = |c: &Checksum, o: &Checksum| {
        let (s, e) = (o.at, o.at + checksum_width(&o.algorithm));
        s >= c.range.0 && e <= c.range.1 && !c.left_out().iter().any(|(a, b)| s >= *a && e <= *b)
    };
    let mut order = Vec::new();
    let mut rest: Vec<usize> = (0..list.len()).collect();
    while !rest.is_empty() {
        let ready = (0..rest.len()).find(|&i| rest.iter().all(|&j| j == rest[i] || !inside(&list[rest[i]], &list[j])));
        match ready {
            Some(i) => order.push(rest.remove(i)),
            None => return Err("its checksums each cover the other".into()),
        }
    }
    Ok(order)
}

/// Every file under `dir` (or `dir` itself, a file) with extension `ext` (any case), sorted.
pub fn walk(dir: &Path, ext: &str) -> Result<Vec<PathBuf>, String> {
    fn collect(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) -> io::Result<()> {
        for e in fs::read_dir(dir)? {
            let p = e?.path();
            if p.is_dir() {
                collect(&p, ext, out)?;
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case(ext)) {
                out.push(p);
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    if dir.is_dir() {
        collect(dir, ext, &mut files).map_err(|e| format!("{}: {e}", dir.display()))?;
    } else {
        files.push(dir.to_path_buf());
    }
    files.sort();
    Ok(files)
}

/// The definitions last loaded from a folder, kept while the folder stays the same.
pub struct FolderCache<T> {
    /// What the folder holds, to name it when none is chosen ("RomRaider definitions").
    what: &'static str,
    last: Mutex<Option<(PathBuf, Arc<T>)>>,
}

impl<T> FolderCache<T> {
    pub const fn new(what: &'static str) -> Self {
        FolderCache { what, last: Mutex::new(None) }
    }

    /// The definitions in `setting`'s folder: kept, or `load`ed now.
    pub fn get(&self, setting: &str, load: impl FnOnce(&Path) -> Result<T, String>) -> Result<Arc<T>, String> {
        if setting.trim().is_empty() {
            return Err(format!("choose the folder of {} first", self.what));
        }
        let folder = PathBuf::from(setting.trim());
        let mut last = self.last.lock().map_err(|_| "the definitions cache is broken")?;
        if let Some((_, d)) = last.as_ref().filter(|(p, _)| *p == folder) {
            return Ok(d.clone());
        }
        let d = Arc::new(load(&folder)?);
        *last = Some((folder, d.clone()));
        Ok(d)
    }
}
