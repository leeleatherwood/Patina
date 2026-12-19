//! Tune projects (site/src/concepts/tune-projects.md): one folder per vehicle, a git repository underneath.
//!
//! ```text
//! patina.toml            name, vehicle, and per controller slot its definition
//! <slot>/stock.bin       the verified original image: read-only, never rewritten
//! <slot>/stock.toml      its SHA-256, size, calibration ID, definition and how it was read
//! <slot>/definition/     the definition it was read with, when that came with the read (an
//!                        interface converting another tool's definitions): controller.toml,
//!                        tables.toml. It takes the place of the library's for this project.
//! <slot>/tables/<id>.toml  standard tables at this version, one row per line
//! journal.jsonl          the session's events
//! flashes.toml           every flash (kept on its own ref, shared by all variants)
//! ```
//!
//! People see versions, variants, compare and flash history; git stays underneath. Patina never
//! pushes. Tables reach the session as `<slot>:<standard id>` (`ecm:spark.base`).

mod files;
mod git;

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use gix::ObjectId;
use patina_cal::{Build, Registry, read_id, sha256_hex};
use patina_defs::{CalibrationMap, ControllerDef, Library, OwnDefinition, StandardTable};
use patina_session::Table;
use serde::{Deserialize, Serialize};

use git::Git;

pub const MANIFEST: &str = "patina.toml";
pub const JOURNAL: &str = "journal.jsonl";
pub const FLASHES: &str = "flashes.toml";
/// The live session journal's folder inside a project; not versioned, each save copies the
/// session into `journal.jsonl`.
pub const SESSION_DIR: &str = patina_defs::place::STATE_DIR;
/// Where flash records are kept, apart from the variants.
const FLASH_REF: &str = "refs/patina/flashes";
/// The trailer that marks a commit as something other than a saved version.
const RECORD_TRAILER: &str = "Patina-Record:";

/// `patina.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub vehicle: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    #[serde(rename = "controller")]
    pub controllers: Vec<SlotEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlotEntry {
    /// The folder and the prefix of its tables' ids: `ecm`, `tcu`.
    pub slot: String,
    /// The controller definition's id.
    pub definition: String,
}

/// `<slot>/stock.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StockRecord {
    pub sha256: String,
    pub size: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub calibration_id: String,
    pub definition: String,
    /// How it was read: tool, interface, and that two reads matched.
    pub read: String,
    pub when: String,
}

/// One controller to start a project with.
pub struct NewController<'a> {
    pub slot: &'a str,
    pub definition: &'a str,
    /// The definition, when it came with the read rather than from the library; its id must be
    /// `definition`.
    pub own: Option<&'a OwnDefinition>,
    pub image: &'a [u8],
    pub how_read: &'a str,
}

/// A saved version.
#[derive(Debug, Clone, PartialEq)]
pub struct Version {
    /// The commit id, in hex.
    pub id: String,
    /// 0 for stock, counting saves along this variant.
    pub number: usize,
    pub summary: String,
    pub message: String,
    pub when: String,
    pub seconds: i64,
}

impl Version {
    pub fn short(&self) -> &str {
        &self.id[..7]
    }
}

/// One entry of `flashes.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlashRecord {
    /// The version's id.
    pub version: String,
    pub slot: String,
    pub definition: String,
    /// The SHA-256 of the image written.
    pub sha256: String,
    pub when: String,
    pub result: FlashResult,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// How a flash ended. In `flashes.toml`: `ok`, or what went wrong.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum FlashResult {
    /// Written and read back: the controller holds the image.
    Written,
    /// Stopped after the controller was changed: what went wrong.
    Failed(String),
}

impl From<String> for FlashResult {
    fn from(s: String) -> Self {
        if s == "ok" { FlashResult::Written } else { FlashResult::Failed(s) }
    }
}

impl From<FlashResult> for String {
    fn from(r: FlashResult) -> String {
        match r {
            FlashResult::Written => "ok".into(),
            FlashResult::Failed(why) => why,
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
struct FlashFile {
    #[serde(rename = "flash", default)]
    flashes: Vec<FlashRecord>,
}

/// How one table differs between two versions.
#[derive(Debug, Clone, PartialEq)]
pub struct TableChange {
    /// The session id (`ecm:spark.base`).
    pub table: String,
    pub name: String,
    pub cells: usize,
    /// The largest change, signed, in the table's unit.
    pub largest: f64,
}

struct Slot {
    entry: SlotEntry,
    record: StockRecord,
    stock: Vec<u8>,
    def: ControllerDef,
    map: CalibrationMap,
    /// The stock image decoded: standard ids, the definition's names and limits.
    base: Vec<Table>,
}

pub struct Project {
    root: PathBuf,
    git: Git,
    manifest: Manifest,
    slots: Vec<Slot>,
    standard: BTreeMap<String, StandardTable>,
}

fn now() -> String {
    gix::date::Time::now_local_or_utc().format_or_unix(gix::date::time::format::ISO8601)
}

fn io(path: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{}: {e}", path.display())
}

fn valid_slot(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// `ecm:spark.base` from slot and standard id.
pub fn session_id(slot: &str, table: &str) -> String {
    format!("{slot}:{table}")
}

/// The slot and standard id of a session id.
pub fn split_id(id: &str) -> Option<(&str, &str)> {
    id.split_once(':')
}

fn own_paths(slot: &str) -> (String, String) {
    (format!("{slot}/definition/controller.toml"), format!("{slot}/definition/tables.toml"))
}

fn table_path(slot: &str, table: &str) -> String {
    format!("{slot}/tables/{table}.toml")
}

impl Project {
    /// Start a project in `dir` (which must not exist or be empty) from verified stock reads.
    /// Each image must match its definition exactly (see `patina_cal::Registry::check_stock`).
    pub fn create(dir: &Path, name: &str, vehicle: &str, controllers: &[NewController], lib: &Library, reg: &Registry) -> Result<Self, String> {
        if dir.exists() && std::fs::read_dir(dir).map_err(io(dir))?.next().is_some() {
            return Err(format!("{} is not empty", dir.display()));
        }
        if controllers.is_empty() {
            return Err("a project needs at least one controller".into());
        }
        let mut manifest = Manifest { name: name.into(), vehicle: vehicle.into(), note: String::new(), controllers: Vec::new() };
        let own: Vec<OwnDefinition> = controllers.iter().filter_map(|c| c.own.cloned()).collect();
        if let Some(c) = controllers.iter().find(|c| c.own.is_some_and(|o| o.id != c.definition)) {
            return Err(format!("{}: the definition carried with the read is not '{}'", c.slot, c.definition));
        }
        let lib = &lib.with_own(&own)?;
        let mut files = Vec::new();
        for c in controllers {
            if !valid_slot(c.slot) {
                return Err(format!("controller slot '{}': use lowercase letters, digits and -", c.slot));
            }
            if manifest.controllers.iter().any(|s| s.slot == c.slot) {
                return Err(format!("controller slot '{}' twice", c.slot));
            }
            let def = lib.controller(c.definition).ok_or_else(|| format!("no controller definition '{}'", c.definition))?;
            let map = def.calibration.as_ref().ok_or_else(|| format!("{} has no calibration map: Patina cannot read its tables yet", def.name))?;
            let base = reg.check_stock(lib.tables(), map, c.image).map_err(|e| format!("{} stock image: {e}", c.slot))?;
            let record = StockRecord {
                sha256: sha256_hex(c.image),
                size: c.image.len() as u64,
                calibration_id: read_id(map, c.image).unwrap_or_default(),
                definition: def.id.clone(),
                read: c.how_read.into(),
                when: now(),
            };
            files.push((format!("{}/stock.bin", c.slot), c.image.to_vec()));
            if let Some(o) = c.own {
                let (controller, tables) = own_paths(c.slot);
                files.push((controller, o.controller.clone().into_bytes()));
                files.push((tables, o.tables.clone().into_bytes()));
            }
            files.push((format!("{}/stock.toml", c.slot), toml::to_string(&record).map_err(|e| e.to_string())?.into_bytes()));
            for t in &base {
                files.push((table_path(c.slot, &t.id), files::write(t).into_bytes()));
            }
            manifest.controllers.push(SlotEntry { slot: c.slot.into(), definition: def.id.clone() });
        }
        files.push((MANIFEST.into(), toml::to_string(&manifest).map_err(|e| e.to_string())?.into_bytes()));
        files.push((JOURNAL.into(), Vec::new()));

        std::fs::create_dir_all(dir).map_err(io(dir))?;
        let git = Git::init(dir)?;
        write_files(dir, &files)?;
        for c in controllers {
            let p = dir.join(c.slot).join("stock.bin");
            let mut perm = std::fs::metadata(&p).map_err(io(&p))?.permissions();
            perm.set_readonly(true);
            std::fs::set_permissions(&p, perm).map_err(io(&p))?;
        }
        // Flash records live beside the variants, not in them.
        let exclude = dir.join(".git").join("info").join("exclude");
        if let Some(parent) = exclude.parent() {
            std::fs::create_dir_all(parent).map_err(io(parent))?;
        }
        std::fs::write(&exclude, format!("# Kept on {FLASH_REF} by Patina\n/{FLASHES}\n# The live session, saved into {JOURNAL}\n/{SESSION_DIR}/\n"))
            .map_err(io(&exclude))?;
        git.commit(None, &files, "Stock\n\nThe original calibration, as read.", false)?;
        drop(git);
        Self::open(dir, lib, reg)
    }

    /// Open a project, checking every stock image against its record and definition.
    pub fn open(dir: &Path, lib: &Library, reg: &Registry) -> Result<Self, String> {
        let git = Git::open(dir)?;
        let head = git.head().ok_or("the project has no saved version")?;
        let text = git.read(head, MANIFEST)?.ok_or("no patina.toml in the project")?;
        let manifest: Manifest = toml::from_str(&String::from_utf8_lossy(&text)).map_err(|e| format!("patina.toml: {e}"))?;
        let mut own = Vec::new();
        for entry in &manifest.controllers {
            let (controller, tables) = own_paths(&entry.slot);
            if let Some(c) = git.read(head, &controller)? {
                own.push(OwnDefinition {
                    id: entry.definition.clone(),
                    controller: String::from_utf8_lossy(&c).into_owned(),
                    tables: git.read(head, &tables)?.map(|t| String::from_utf8_lossy(&t).into_owned()).unwrap_or_default(),
                });
            }
        }
        let lib = &lib.with_own(&own).map_err(|e| format!("the definition kept in the project: {e}"))?;
        let mut slots = Vec::new();
        for entry in &manifest.controllers {
            let s = &entry.slot;
            let stock = git.read(head, &format!("{s}/stock.bin"))?.ok_or_else(|| format!("{s}: no stock image"))?;
            let rec = git.read(head, &format!("{s}/stock.toml"))?.ok_or_else(|| format!("{s}: no stock record"))?;
            let record: StockRecord = toml::from_str(&String::from_utf8_lossy(&rec)).map_err(|e| format!("{s}/stock.toml: {e}"))?;
            if sha256_hex(&stock) != record.sha256 {
                return Err(format!("{s}: the stock image does not match its record: it has been changed"));
            }
            let def = lib.controller(&entry.definition).ok_or_else(|| format!("{s}: no controller definition '{}'", entry.definition))?;
            let map = def.calibration.clone().ok_or_else(|| format!("{s}: {} has no calibration map", def.name))?;
            let base = reg.check_stock(lib.tables(), &map, &stock).map_err(|e| format!("{s} stock image: {e}"))?;
            slots.push(Slot { entry: entry.clone(), record, stock, def: def.clone(), map, base });
        }
        Ok(Self { root: dir.to_path_buf(), git, manifest, slots, standard: lib.tables().clone() })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The controller slots, in order.
    pub fn slots(&self) -> Vec<&SlotEntry> {
        self.slots.iter().map(|s| &s.entry).collect()
    }

    /// The definition a slot's image was read with (the project's own copy, when it carries one).
    pub fn definition(&self, slot: &str) -> Option<&ControllerDef> {
        self.slots.iter().find(|s| s.entry.slot == slot).map(|s| &s.def)
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn stock_record(&self, slot: &str) -> Option<&StockRecord> {
        self.slots.iter().find(|s| s.entry.slot == slot).map(|s| &s.record)
    }

    fn slot(&self, slot: &str) -> Result<&Slot, String> {
        self.slots.iter().find(|s| s.entry.slot == slot).ok_or_else(|| format!("no controller '{slot}' in this project"))
    }

    fn commit_id(&self, version: Option<&str>) -> Result<ObjectId, String> {
        match version {
            None => self.git.head().ok_or_else(|| "nothing saved yet".into()),
            Some(v) => self.git.resolve(v),
        }
    }

    /// The tables at `version` (the latest when `None`), with session ids.
    pub fn tables(&self, version: Option<&str>) -> Result<Vec<Table>, String> {
        let commit = self.commit_id(version)?;
        let several = self.slots.len() > 1;
        let mut out = Vec::new();
        for s in &self.slots {
            for base in &s.base {
                let path = table_path(&s.entry.slot, &base.id);
                let mut t = match self.git.read(commit, &path)? {
                    Some(bytes) => files::read(&String::from_utf8_lossy(&bytes), base).map_err(|e| format!("{path}: {e}"))?,
                    None => base.clone(),
                };
                t.id = session_id(&s.entry.slot, &base.id);
                if several {
                    t.category = format!("{} / {}", s.entry.slot.to_uppercase(), t.category);
                }
                out.push(t);
            }
        }
        Ok(out)
    }

    /// Saved versions on the current variant, newest first; the last is stock.
    pub fn versions(&self) -> Result<Vec<Version>, String> {
        let log: Vec<_> = self.git.log()?.into_iter().filter(|c| !c.message.contains(RECORD_TRAILER)).collect();
        let n = log.len();
        Ok(log
            .into_iter()
            .enumerate()
            .map(|(i, c)| Version {
                id: c.id.to_string(),
                number: n - 1 - i,
                summary: c.message.lines().next().unwrap_or("").to_string(),
                message: c.message.trim_end().to_string(),
                when: c.when,
                seconds: c.seconds,
            })
            .collect())
    }

    /// How `tables` (session ids) differ from `version` (the latest when `None`).
    pub fn changes(&self, tables: &[Table], version: Option<&str>) -> Result<Vec<TableChange>, String> {
        Ok(diff(&self.tables(version)?, tables))
    }

    /// How version `b` differs from version `a`.
    pub fn compare(&self, a: &str, b: &str) -> Result<Vec<TableChange>, String> {
        Ok(diff(&self.tables(Some(a))?, &self.tables(Some(b))?))
    }

    /// Save `tables` (session ids; tables left out keep their values) and the journal as a new
    /// version. With an empty message the changes describe it. `None` when nothing changed.
    pub fn save(&mut self, tables: &[Table], journal: Option<&str>, message: &str) -> Result<Option<Version>, String> {
        let current = self.tables(None)?;
        let mut files = Vec::new();
        let mut next = Vec::new();
        for t in tables {
            let (slot, id) = split_id(&t.id).ok_or_else(|| format!("{}: not a project table", t.id))?;
            let s = self.slot(slot)?;
            let base = s.base.iter().find(|b| b.id == id).ok_or_else(|| format!("{}: not in this controller's map", t.id))?;
            // Through the file format, so what is saved is exactly what will be read back.
            let mut std = t.clone();
            std.id = id.into();
            let text = files::write(&std);
            let mut back = files::read(&text, base).map_err(|e| format!("{}: {e}", t.id))?;
            if back.values != std.values.iter().map(|v| base.snap(*v)).collect::<Vec<_>>() {
                return Err(format!("{}: the values do not survive being written down", t.id));
            }
            back.id = t.id.clone();
            files.push((table_path(slot, id), text.into_bytes()));
            next.push(back);
        }
        if let Some(j) = journal {
            files.push((JOURNAL.into(), j.as_bytes().to_vec()));
        }
        let changes = diff(&current, &next);
        let message = if message.trim().is_empty() { describe_changes(&changes) } else { message.trim().to_string() };
        if self.git.commit(None, &files, &message, false)?.is_none() {
            return Ok(None);
        }
        write_files(&self.root, &files)?;
        Ok(self.versions()?.into_iter().next())
    }

    /// Replace the definition `slot` keeps in the project (correcting a name, adding a table,
    /// fixing a scaling) and save that as a version. The new definition must describe the
    /// stock image (checks, round trip) and keep every table the project has, and every saved
    /// version on this variant must still read with it; the tables' values are unchanged.
    pub fn set_definition(
        &mut self,
        lib: &Library,
        reg: &Registry,
        slot: &str,
        controller: &str,
        tables: &str,
        message: &str,
    ) -> Result<Option<Version>, String> {
        let s = self.slot(slot)?;
        let own = OwnDefinition { id: s.entry.definition.clone(), controller: controller.into(), tables: tables.into() };
        let lib2 = lib.with_own(std::slice::from_ref(&own)).map_err(|e| format!("the new definition: {e}"))?;
        let def = lib2.controller(&own.id).ok_or("the new definition did not load")?;
        let map = def.calibration.as_ref().ok_or("the new definition has no calibration map")?;
        let base = reg.check_stock(lib2.tables(), map, &s.stock).map_err(|e| format!("the new definition, on the stock image: {e}"))?;
        for old in &s.base {
            if !base.iter().any(|b| b.id == old.id) {
                return Err(format!("the new definition drops table {}, which the project has", old.id));
            }
        }
        for v in self.versions()? {
            let commit = self.commit_id(Some(&v.id))?;
            for b in &base {
                let path = table_path(slot, &b.id);
                if let Some(bytes) = self.git.read(commit, &path)? {
                    files::read(&String::from_utf8_lossy(&bytes), b)
                        .map_err(|e| format!("version {} ({}), {path}, with the new definition: {e}", v.number, v.short()))?;
                }
            }
        }
        let (c, t) = own_paths(slot);
        let files = vec![(c, controller.as_bytes().to_vec()), (t, tables.as_bytes().to_vec())];
        let message = if message.trim().is_empty() { "Definition changed" } else { message.trim() };
        if self.git.commit(None, &files, message, false)?.is_none() {
            return Ok(None);
        }
        write_files(&self.root, &files)?;
        *self = Self::open(&self.root.clone(), lib, reg)?;
        Ok(self.versions()?.into_iter().next())
    }

    /// The image `version` would flash to `slot`: stock plus that version's tables, checked
    /// (see `patina_cal::Registry::build`).
    pub fn build(&self, reg: &Registry, version: &str, slot: &str) -> Result<Build, String> {
        let s = self.slot(slot)?;
        let prefix = format!("{slot}:");
        let tables: Vec<Table> = self
            .tables(Some(version))?
            .into_iter()
            .filter_map(|mut t| {
                t.id = t.id.strip_prefix(&prefix)?.to_string();
                Some(t)
            })
            .collect();
        reg.build(&self.standard, &s.map, &s.stock, &tables)
    }

    /// Which saved version an image read back from a controller is, if any.
    pub fn identify(&self, reg: &Registry, slot: &str, image: &[u8]) -> Result<Option<Version>, String> {
        let hash = sha256_hex(image);
        for v in self.versions()? {
            if self.build(reg, &v.id, slot).is_ok_and(|b| b.sha256 == hash) {
                return Ok(Some(v));
            }
        }
        Ok(None)
    }

    pub fn flashes(&self) -> Result<Vec<FlashRecord>, String> {
        let Some(bytes) = self.git.read_ref(FLASH_REF, FLASHES)? else {
            return Ok(Vec::new());
        };
        let f: FlashFile = toml::from_str(&String::from_utf8_lossy(&bytes)).map_err(|e| format!("{FLASHES}: {e}"))?;
        Ok(f.flashes)
    }

    /// Add a flash to the history every variant shares.
    pub fn record_flash(&mut self, record: FlashRecord) -> Result<(), String> {
        let mut all = self.flashes()?;
        all.push(record);
        let text = toml::to_string(&FlashFile { flashes: all }).map_err(|e| e.to_string())?;
        let files = vec![(FLASHES.to_string(), text.into_bytes())];
        self.git.commit(Some(FLASH_REF), &files, &format!("Flash\n\n{RECORD_TRAILER} flash"), true)?;
        write_files(&self.root, &files)
    }

    /// The variant being worked on.
    pub fn variant(&self) -> String {
        self.git.branch().unwrap_or_else(|| "main".into())
    }

    pub fn variants(&self) -> Result<Vec<String>, String> {
        self.git.branches()
    }

    /// Start a variant from the latest version and switch to it.
    pub fn new_variant(&mut self, name: &str) -> Result<(), String> {
        if name.is_empty() || name.chars().any(|c| c.is_whitespace() || "~^:?*[\\".contains(c)) {
            return Err(format!("variant name '{name}': use letters, digits, - and _"));
        }
        self.git.create_branch(name)?;
        self.switch_variant(name)
    }

    /// Switch to another variant; the folder's files follow. Unsaved changes are the
    /// caller's to save first.
    pub fn switch_variant(&mut self, name: &str) -> Result<(), String> {
        let files = self.git.switch_branch(name)?;
        let files: Vec<_> = files.into_iter().filter(|(p, _)| !p.ends_with("stock.bin")).collect();
        write_files(&self.root, &files)
    }
}

fn write_files(root: &Path, files: &[(String, Vec<u8>)]) -> Result<(), String> {
    for (rel, bytes) in files {
        let p = root.join(rel);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).map_err(io(parent))?;
        }
        if std::fs::read(&p).is_ok_and(|have| &have == bytes) {
            continue;
        }
        std::fs::write(&p, bytes).map_err(io(&p))?;
    }
    Ok(())
}

fn diff(old: &[Table], new: &[Table]) -> Vec<TableChange> {
    let mut out = Vec::new();
    for n in new {
        let Some(o) = old.iter().find(|o| o.id == n.id) else {
            continue;
        };
        let mut cells = 0;
        let mut largest: f64 = 0.0;
        for (a, b) in o.values.iter().zip(&n.values) {
            if a != b {
                cells += 1;
                if (b - a).abs() > largest.abs() {
                    largest = b - a;
                }
            }
        }
        if cells > 0 {
            out.push(TableChange { table: n.id.clone(), name: n.name.clone(), cells, largest });
        }
    }
    out
}

/// A version's description from its changes: "Base spark advance: 3 cells".
/// Start a project in `dir` with one controller, from its image as read (`how`): the definition
/// `definition` (from the library, or `own`, the one that came with the read), in the slot
/// `slot`, by default its controller's kind (`ecm`, `tcu`).
#[allow(clippy::too_many_arguments)]
pub fn start_from_read(
    dir: &Path,
    name: &str,
    vehicle: &str,
    definition: &str,
    own: Option<&OwnDefinition>,
    slot: Option<&str>,
    image: &[u8],
    how: &str,
    lib: &Library,
    reg: &Registry,
) -> Result<Project, String> {
    let kind = lib.with_own(own.map(std::slice::from_ref).unwrap_or_default())?.controller(definition).map(|d| d.kind.to_lowercase());
    let slot = match slot {
        Some(s) => s.to_string(),
        None => kind.map(|k| k.chars().filter(char::is_ascii_alphanumeric).collect::<String>()).filter(|k| !k.is_empty()).unwrap_or_else(|| "ecm".into()),
    };
    Project::create(dir, name, vehicle, &[NewController { slot: &slot, definition, own, image, how_read: how }], lib, reg)
}

pub fn describe_changes(changes: &[TableChange]) -> String {
    if changes.is_empty() {
        return "No table changes".into();
    }
    let parts: Vec<String> = changes.iter().map(|c| format!("{}: {} cell{}", c.name, c.cells, if c.cells == 1 { "" } else { "s" })).collect();
    if parts.len() <= 2 { parts.join("; ") } else { format!("{} tables changed\n\n{}", parts.len(), parts.join("\n")) }
}
