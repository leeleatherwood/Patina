//! Definition files: everything Patina knows about specific hardware that can be data.
//!
//! A definitions directory (`defs/` in the repository) holds TOML files in eight folders; a
//! file's name (without `.toml`) is its id:
//!
//! | Folder | Describes |
//! |---|---|
//! | `tables/` | standard tables: what a calibration table is, for any controller (a file holds a group) |
//! | `messages/` | a message set: CAN messages, bit layouts, scaling, evidence per signal |
//! | `controllers/` | a controller: kind, message set, simulated behaviour, capability profile, calibration map |
//! | `engines/` | an engine's mechanical data (idle, redline, torque curve) |
//! | `transmissions/` | a transmission's ratios, torque limit, controller, simulator shift calibration |
//! | `vehicles/` | a build: chassis data plus which engine, ECM and transmission it has |
//! | `patches/` | byte edits to one software version's image, with the bytes each expects and the checksums to fix |
//! | `dtcs/` | trouble codes and what they mean: the generic ones, or one make's own |
//!
//! A project (`patina_defs::place`) may have a `defs/` of its own with the same eight folders:
//! definitions of that person's build, or imported from sources whose terms do not allow
//! sharing them. [`Library::load_default`] loads the active project's over the library; an id
//! defined in both is an error, and [`Library::in_project`] tells which came from the project.
//!
//! Every fact group carries an evidence grade. Unknown keys are errors, so typos fail
//! loudly. Code that needs to *execute* something vendor-specific (a simulated controller,
//! a flash method) is named here by a string (`behavior = "nissan-legacy-ecm"`) and
//! implemented in a vendor crate.

mod calibration;
mod dtc;
pub mod edit;
mod flash;
mod patch;
pub mod place;
mod schema;

use std::{
    collections::BTreeMap,
    env, fmt, fs,
    path::{Path, PathBuf},
};

use patina_core::{Evidence, GearCoding, MessageSet};

pub use calibration::{
    AxisSource, CalibrationMap, Checksum, Endian, IMPORT_TOOLS, IdFormat, ImageId, Import, MappedAxis, MappedTable, Order, Placement, Scaling, StandardTable,
    Storage, checksum_width,
};
pub use dtc::DtcSet;
pub use flash::FlashDef;
pub use patch::{Edit, PatchDef};
pub use schema::{
    Chassis, ControllerDef, Converter, CutGate, EngineDef, Identity, Monitor, MonitorAction, ObdAddress, Plausibility, Profile, ShiftCalibration,
    ShiftElements, ShiftSolenoids, SimBus, SimNode, TransmissionDef, VehicleDef, VehicleSim,
};

/// Where a fact group comes from.
#[derive(Debug, Clone, PartialEq)]
pub struct Provenance {
    pub evidence: Evidence,
    pub note: String,
}

/// Something with an id and a display name.
pub trait Named {
    fn id(&self) -> &str;
    fn name(&self) -> &str;
}

/// Problems found while loading a definitions directory (all of them, not just the first).
#[derive(Debug, Clone, PartialEq)]
pub struct DefsError {
    pub problems: Vec<String>,
}

impl fmt::Display for DefsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "{} problem(s) in the definitions:", self.problems.len())?;
        for p in &self.problems {
            writeln!(f, "  - {p}")?;
        }
        Ok(())
    }
}

impl std::error::Error for DefsError {}

impl DefsError {
    fn one(msg: impl Into<String>) -> Self {
        Self { problems: vec![msg.into()] }
    }
}

/// Which folder a file belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A catalogue of standard tables.
    Table,
    MessageSet,
    Controller,
    Engine,
    Transmission,
    Vehicle,
    Patch,
    /// A set of trouble-code meanings.
    DtcSet,
}

impl Kind {
    /// In loading order: controllers refer to standard tables.
    pub const ALL: [Kind; 8] = [Kind::Table, Kind::MessageSet, Kind::Controller, Kind::Engine, Kind::Transmission, Kind::Vehicle, Kind::Patch, Kind::DtcSet];

    /// The folder its files are in (`"vehicles"`).
    pub fn folder(self) -> &'static str {
        match self {
            Kind::Table => "tables",
            Kind::MessageSet => "messages",
            Kind::Controller => "controllers",
            Kind::Engine => "engines",
            Kind::Transmission => "transmissions",
            Kind::Vehicle => "vehicles",
            Kind::Patch => "patches",
            Kind::DtcSet => "dtcs",
        }
    }

    /// What a count of them is called in a summary (`"trouble-code sets"`).
    pub fn label(self) -> &'static str {
        match self {
            Kind::Table => "standard tables",
            Kind::MessageSet => "message sets",
            Kind::Controller => "controllers",
            Kind::Engine => "engines",
            Kind::Transmission => "transmissions",
            Kind::Vehicle => "vehicles",
            Kind::Patch => "patches",
            Kind::DtcSet => "trouble-code sets",
        }
    }
}

/// A controller definition that travels with what it describes rather than living in the
/// definitions directory: one converted from another tool's definitions when an image was read
/// through it. A tune project keeps it beside the stock image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnDefinition {
    /// The controller definition's id.
    pub id: String,
    /// The controller definition, as TOML.
    pub controller: String,
    /// The standard tables it needs that are not in the library, as a catalogue (TOML); may be
    /// empty.
    pub tables: String,
}

/// Why a definition does not load, or a stock image does not check: the calibration table at
/// fault when the failure is one table's, so a caller can leave that table out and try again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableError {
    /// The id of the table at fault, when the failure is one table's.
    pub table: Option<String>,
    /// What is wrong, as said to a person.
    pub message: String,
}

impl std::fmt::Display for TableError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for TableError {}

/// A failure that is no one table's.
impl From<String> for TableError {
    fn from(message: String) -> Self {
        TableError { table: None, message }
    }
}

impl From<TableError> for String {
    fn from(e: TableError) -> String {
        e.message
    }
}

/// Every definition in a directory, cross-checked.
#[derive(Debug, Clone, Default)]
pub struct Library {
    root: PathBuf,
    /// The project whose `defs/` was loaded over the library, if any.
    project: Option<PathBuf>,
    /// `folder/id` of every definition that came from the project (tables by their file).
    from_project: std::collections::BTreeSet<String>,
    /// Standard tables by id.
    tables: BTreeMap<String, StandardTable>,
    message_sets: BTreeMap<String, MessageSet>,
    controllers: BTreeMap<String, ControllerDef>,
    engines: BTreeMap<String, EngineDef>,
    transmissions: BTreeMap<String, TransmissionDef>,
    vehicles: BTreeMap<String, VehicleDef>,
    patches: BTreeMap<String, PatchDef>,
    /// Trouble-code sets by id.
    dtcs: BTreeMap<String, DtcSet>,
}

/// Find a definition by id or name (case-insensitive).
fn lookup<'a, T: Named>(map: &'a BTreeMap<String, T>, key: &str) -> Option<&'a T> {
    map.get(key).or_else(|| map.values().find(|d| d.id().eq_ignore_ascii_case(key) || d.name().eq_ignore_ascii_case(key)))
}

impl Library {
    /// The definitions directory to use: `$PATINA_DEFS`, else the nearest `defs/` found by
    /// walking up from the current directory, then from the executable's directory.
    pub fn discover() -> Result<PathBuf, DefsError> {
        if let Some(dir) = env::var_os("PATINA_DEFS") {
            let p = PathBuf::from(dir);
            return if p.is_dir() { Ok(p) } else { Err(DefsError::one(format!("PATINA_DEFS points to {}, which is not a directory", p.display()))) };
        }
        let starts = [env::current_dir().ok(), env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf))];
        for start in starts.into_iter().flatten() {
            for dir in start.ancestors() {
                let candidate = dir.join("defs");
                if candidate.join("messages").is_dir() || candidate.join("controllers").is_dir() {
                    return Ok(candidate);
                }
            }
        }
        Err(DefsError::one(
            "no definitions directory found: run from inside the Patina repository or set \
             PATINA_DEFS",
        ))
    }

    /// The definitions directory it was loaded from.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The project whose `defs/` was loaded over the library, if any.
    pub fn project(&self) -> Option<&Path> {
        self.project.as_deref()
    }

    /// `folder/id` of every definition that came from the project (tables by their file).
    pub fn from_project(&self) -> &std::collections::BTreeSet<String> {
        &self.from_project
    }

    /// Standard tables by id.
    pub fn tables(&self) -> &BTreeMap<String, StandardTable> {
        &self.tables
    }

    /// Message sets by id.
    pub fn message_sets(&self) -> &BTreeMap<String, MessageSet> {
        &self.message_sets
    }

    /// Controllers by id.
    pub fn controllers(&self) -> &BTreeMap<String, ControllerDef> {
        &self.controllers
    }

    /// Engines by id.
    pub fn engines(&self) -> &BTreeMap<String, EngineDef> {
        &self.engines
    }

    /// Transmissions by id.
    pub fn transmissions(&self) -> &BTreeMap<String, TransmissionDef> {
        &self.transmissions
    }

    /// Vehicles by id.
    pub fn vehicles(&self) -> &BTreeMap<String, VehicleDef> {
        &self.vehicles
    }

    /// Patches by id.
    pub fn patches(&self) -> &BTreeMap<String, PatchDef> {
        &self.patches
    }

    /// Trouble-code sets by id.
    pub fn dtcs(&self) -> &BTreeMap<String, DtcSet> {
        &self.dtcs
    }

    /// The controller with id `id`, to change (a test's variation on a loaded definition).
    pub fn controller_mut(&mut self, id: &str) -> Option<&mut ControllerDef> {
        self.controllers.get_mut(id)
    }

    /// The vehicle with id `id`, to change (a test's variation on a loaded definition).
    pub fn vehicle_mut(&mut self, id: &str) -> Option<&mut VehicleDef> {
        self.vehicles.get_mut(id)
    }

    /// Take a definition out: the reverse of [`Library::add`] (a standard table by its own id).
    /// Whether it was there.
    pub fn remove(&mut self, kind: Kind, id: &str) -> bool {
        match kind {
            Kind::Table => self.tables.remove(id).is_some(),
            Kind::MessageSet => self.message_sets.remove(id).is_some(),
            Kind::Controller => self.controllers.remove(id).is_some(),
            Kind::Engine => self.engines.remove(id).is_some(),
            Kind::Transmission => self.transmissions.remove(id).is_some(),
            Kind::Vehicle => self.vehicles.remove(id).is_some(),
            Kind::Patch => self.patches.remove(id).is_some(),
            Kind::DtcSet => self.dtcs.remove(id).is_some(),
        }
    }

    /// Discover and load.
    pub fn load_default() -> Result<Self, DefsError> {
        let project = place::project(None).map_err(DefsError::one)?;
        Self::load_with(Self::discover()?, project.as_deref())
    }

    /// Whether a definition came from the project: `folder` as in [`Kind::folder`]
    /// (`"vehicles"`), `id` its file name.
    pub fn in_project(&self, folder: &str, id: &str) -> bool {
        self.from_project.contains(&format!("{folder}/{id}"))
    }

    /// Load and cross-check every definition under `root`.
    pub fn load(root: impl AsRef<Path>) -> Result<Self, DefsError> {
        Self::load_with(root, None)
    }

    /// Load and cross-check every definition under `root`, and those in `project`'s `defs/`
    /// (when it has one) over them.
    pub fn load_with(root: impl AsRef<Path>, project: Option<&Path>) -> Result<Self, DefsError> {
        let root = root.as_ref().to_path_buf();
        if !root.is_dir() {
            return Err(DefsError::one(format!("{} is not a directory", root.display())));
        }
        let mut lib = Library { root: root.clone(), project: project.map(Path::to_path_buf), ..Library::default() };
        let mut problems = Vec::new();
        let mut layers = vec![(root.clone(), String::new(), false)];
        if let Some(p) = project {
            let name = p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned());
            layers.push((p.join("defs"), format!("{name}/defs/"), true));
        }

        for kind in Kind::ALL {
            let folder = kind.folder();
            for (base, prefix, is_project) in &layers {
                let Ok(entries) = fs::read_dir(base.join(folder)) else {
                    continue;
                };
                let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "toml")).collect();
                paths.sort();
                for path in paths {
                    let id = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                    let shown = format!("{prefix}{folder}/{id}.toml");
                    if kind != Kind::Table && lib.has(kind, &id) {
                        problems.push(format!("{shown}: '{id}' is defined twice"));
                        continue;
                    }
                    match fs::read_to_string(&path) {
                        Ok(text) => {
                            if let Err(e) = lib.add(kind, &id, &text) {
                                problems.push(format!("{shown}: {e}"));
                            } else if *is_project {
                                lib.from_project.insert(format!("{folder}/{id}"));
                            }
                        }
                        Err(e) => problems.push(format!("{shown}: {e}")),
                    }
                }
            }
        }

        problems.extend(lib.cross_check());
        if problems.is_empty() { Ok(lib) } else { Err(DefsError { problems }) }
    }

    fn has(&self, kind: Kind, id: &str) -> bool {
        match kind {
            Kind::Table => false,
            Kind::MessageSet => self.message_sets.contains_key(id),
            Kind::Controller => self.controllers.contains_key(id),
            Kind::Engine => self.engines.contains_key(id),
            Kind::Transmission => self.transmissions.contains_key(id),
            Kind::Vehicle => self.vehicles.contains_key(id),
            Kind::Patch => self.patches.contains_key(id),
            Kind::DtcSet => self.dtcs.contains_key(id),
        }
    }

    /// How many of a kind it holds (standard tables one by one, not their catalogues).
    pub fn count(&self, kind: Kind) -> usize {
        match kind {
            Kind::Table => self.tables.len(),
            Kind::MessageSet => self.message_sets.len(),
            Kind::Controller => self.controllers.len(),
            Kind::Engine => self.engines.len(),
            Kind::Transmission => self.transmissions.len(),
            Kind::Vehicle => self.vehicles.len(),
            Kind::Patch => self.patches.len(),
            Kind::DtcSet => self.dtcs.len(),
        }
    }

    /// Parse one file's text into the library (used by `load`, and by tests and tools that
    /// build a library in memory).
    pub fn add(&mut self, kind: Kind, id: &str, text: &str) -> Result<(), String> {
        let id_owned = id.to_string();
        match kind {
            Kind::Table => {
                for t in calibration::parse_catalogue(text)? {
                    if self.tables.contains_key(&t.id) {
                        return Err(format!("standard table '{}' is defined twice", t.id));
                    }
                    self.tables.insert(t.id.clone(), t);
                }
            }
            Kind::MessageSet => {
                self.message_sets.insert(id_owned, schema::parse_message_set(id, text)?);
            }
            Kind::Controller => {
                self.controllers.insert(id_owned, schema::parse_controller(id, text, &self.tables)?);
            }
            Kind::Engine => {
                self.engines.insert(id_owned, schema::parse_engine(id, text)?);
            }
            Kind::Transmission => {
                self.transmissions.insert(id_owned, schema::parse_transmission(id, text)?);
            }
            Kind::Vehicle => {
                self.vehicles.insert(id_owned, schema::parse_vehicle(id, text)?);
            }
            Kind::Patch => {
                self.patches.insert(id_owned, patch::parse_patch(id, text)?);
            }
            Kind::DtcSet => {
                self.dtcs.insert(id_owned, dtc::parse_dtc_set(id, text)?);
            }
        }
        Ok(())
    }

    /// This library with definitions carried by a project or a read added. Their tables and
    /// controllers take the place of any with the same id: what the image was read with is what
    /// describes it.
    pub fn with_own(&self, own: &[OwnDefinition]) -> Result<Library, TableError> {
        let mut lib = self.clone();
        for o in own {
            if !o.tables.trim().is_empty() {
                for t in calibration::parse_catalogue(&o.tables).map_err(|e| format!("{} tables: {e}", o.id))? {
                    lib.tables.insert(t.id.clone(), t);
                }
            }
        }
        for o in own {
            let c = schema::parse_controller(&o.id, &o.controller, &lib.tables).map_err(|e| TableError { message: format!("{}: {}", o.id, e.message), ..e })?;
            lib.controllers.insert(o.id.clone(), c);
        }
        Ok(lib)
    }

    /// References between definitions that do not resolve. A reference is an id: a name is
    /// refused here, with the id it stands for, because the code that follows a reference
    /// matches ids.
    pub fn cross_check(&self) -> Vec<String> {
        let mut p = Vec::new();
        let missing = |what: &str, key: &str, found: Option<&str>| match found {
            Some(id) => format!("{what} '{key}' is the name of '{id}': refer to it by its id"),
            None => format!("{what} '{key}' not found"),
        };
        for (id, c) in &self.controllers {
            let Some(ms) = &c.message_set else { continue };
            match self.message_sets.get(ms) {
                None => p.push(format!("controllers/{id}: message set '{ms}' not found")),
                Some(set) => {
                    for m in &c.profile.monitors {
                        for name in &m.messages {
                            if set.by_name(name).is_none() {
                                p.push(format!("controllers/{id}: monitored message '{name}' is not in {ms}"));
                            }
                        }
                    }
                }
            }
        }
        for (id, t) in &self.transmissions {
            if let Some(c) = &t.controller {
                match self.controllers.get(c) {
                    None => p.push(format!("transmissions/{id}: {}", missing("controller", c, self.controller(c).map(|x| x.id.as_str())))),
                    Some(ctl) if ctl.kind != "tcu" => p.push(format!("transmissions/{id}: controller '{c}' is a {}, not a tcu", ctl.kind)),
                    _ => {}
                }
            }
        }
        for (id, v) in &self.vehicles {
            if !self.engines.contains_key(&v.engine) {
                p.push(format!("vehicles/{id}: {}", missing("engine", &v.engine, self.engine(&v.engine).map(|x| x.id.as_str()))));
            }
            if !self.transmissions.contains_key(&v.transmission) {
                p.push(format!("vehicles/{id}: {}", missing("transmission", &v.transmission, self.transmission(&v.transmission).map(|x| x.id.as_str()))));
            }
            match self.controllers.get(&v.ecm) {
                None => p.push(format!("vehicles/{id}: {}", missing("ECM", &v.ecm, self.controller(&v.ecm).map(|x| x.id.as_str())))),
                // A powertrain controller (pcm) is the engine's controller too.
                Some(c) if c.kind != "ecm" && c.kind != "pcm" => p.push(format!("vehicles/{id}: '{}' is a {}, not an ecm or pcm", v.ecm, c.kind)),
                _ => {}
            }
        }
        for (id, x) in &self.patches {
            match self.controllers.get(&x.controller) {
                None => p.push(format!("patches/{id}: {}", missing("controller", &x.controller, self.controller(&x.controller).map(|c| c.id.as_str())))),
                Some(c) => {
                    if let Some(map) = &c.calibration {
                        if map.size != x.size {
                            p.push(format!("patches/{id}: size {:#x}, the controller's images are {:#x}", x.size, map.size));
                        }
                    }
                }
            }
        }
        p
    }

    pub fn engine(&self, key: &str) -> Option<&EngineDef> {
        lookup(&self.engines, key)
    }

    pub fn transmission(&self, key: &str) -> Option<&TransmissionDef> {
        lookup(&self.transmissions, key)
    }

    pub fn controller(&self, key: &str) -> Option<&ControllerDef> {
        lookup(&self.controllers, key)
    }

    pub fn vehicle(&self, key: &str) -> Option<&VehicleDef> {
        lookup(&self.vehicles, key)
    }

    pub fn patch(&self, key: &str) -> Option<&PatchDef> {
        lookup(&self.patches, key)
    }

    pub fn standard_table(&self, id: &str) -> Option<&StandardTable> {
        self.tables.get(id)
    }

    pub fn message_set(&self, key: &str) -> Option<&MessageSet> {
        self.message_sets.get(key)
    }

    /// What a trouble code (`P0603`) means: its generic meaning, else each make's own meaning
    /// as "Make: meaning"; "" when no set in `dtcs/` has it.
    pub fn describe_dtc(&self, code: &str) -> String {
        dtc::describe(self.dtcs.values(), code)
    }

    /// Counts per kind, for summaries.
    pub fn counts(&self) -> [(&'static str, usize); 8] {
        Kind::ALL.map(|k| (k.label(), self.count(k)))
    }
}

impl ControllerDef {
    /// Its gear coding, if its profile has one.
    pub fn gear_coding(&self) -> Option<&GearCoding> {
        self.profile.gear_coding.as_ref().map(|(g, _)| g)
    }
}
