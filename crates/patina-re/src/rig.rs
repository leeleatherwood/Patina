//! A rig: what it takes to run a controller image the way a car runs it — the board around
//! the chip, the engine it is wired to, and what its software needs — built from definitions.
//!
//! Code knows families, data knows members: a controller definition's `[sim]` section names
//! the chip (`cpu`), describes the board (`[sim.board]`, a [`Board`]), the wiring from the
//! controller to the engine (`[sim.wiring]`: which timer input each wheel drives, the injector
//! and coil outputs, the sensors' analog inputs and curves, the throttle motor's outputs) and
//! the software it runs (`[[sim.software]]`: the bytes that identify an image, RAM held for a
//! run, named RAM values to show). The engine definition's `[sim]` section holds the engine
//! itself: its wheels (named, unwired), firing order, mechanics and throttle body.
//!
//! An image finds its rig by signature ([`identify`]), as interfaces find their definitions.
//!
//! Two chips are emulated: the SH7058 (its board a [`Board`], run by [`Sim`]) and the MC68336
//! family's CPU32 (GM P01 / P59: its board a [`Board32`], run by [`Rig32`], through
//! [`Rig::start32`]). The data says which by `cpu`, and [`Rig::load`] refuses chips it has no
//! emulator for.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use patina_defs::{ControllerDef, Library};
use serde::{Deserialize, Serialize};

use crate::Image;
use crate::cpu32::board::{Board32, Rig32};
use crate::plant::drivetrain::DrivetrainSpec;
use crate::plant::engine::{Controls, Engine, EngineSpec};
use crate::sh::sh7058::board::{Board, CPU_HZ, Sim};
use crate::sh::sh7058::chip::{IO_BASE, RAM_BASE, Sh7058};

/// The chips there is an emulator for, as a controller definition's `[sim] cpu` names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Chip {
    /// Renesas SH7058 (SH-2E), on a [`Board`].
    Sh7058,
    /// Motorola MC68336 (CPU32), on a [`Board32`].
    Mc68336,
}

impl Chip {
    pub const ALL: [Chip; 2] = [Chip::Sh7058, Chip::Mc68336];

    /// Its name in a definition: `sh7058`, `mc68336`.
    pub fn name(self) -> &'static str {
        match self {
            Chip::Sh7058 => "sh7058",
            Chip::Mc68336 => "mc68336",
        }
    }

    /// The chip a definition names, if there is an emulator for it.
    fn from_name(name: &str) -> Option<Chip> {
        Chip::ALL.into_iter().find(|c| c.name() == name)
    }
}

impl std::fmt::Display for Chip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// What controller `controller`'s `[sim]` gets wrong, found by loading it for each of its
/// software (problems: it would not run), and what it leaves out that its engine has
/// (warnings: the simulator runs without that part). Nothing is run. A controller with no
/// `[sim]` has neither.
pub fn check(lib: &Library, controller: &str) -> (Vec<String>, Vec<String>) {
    let (mut problems, mut warnings) = (Vec::new(), Vec::new());
    let Some(c) = lib.controller(controller) else {
        return (vec![format!("no controller definition '{controller}'")], warnings);
    };
    let s = match controller_sim(c) {
        None => return (problems, warnings),
        Some(Err(e)) => return (vec![e], warnings),
        Some(Ok(s)) => s,
    };
    let runs = std::iter::once(None).chain(s.software.iter().map(|x| Some(x.name.as_str())));
    for software in runs {
        if let Err(e) = Rig::load(lib, &c.id, software)
            && !problems.contains(&e)
        {
            problems.push(e);
        }
    }
    if let Some((e, t)) = s.engine.as_deref().and_then(|e| lib.engine(e)).and_then(|e| e.sim.as_ref().map(|t| (e, t))) {
        for (part, wire, then) in [
            ("throttle_body", "throttle_motor", "without its electronic throttle"),
            ("cam_phaser", "phasers", "with its cams fixed"),
            ("evap", "evap", "with its EVAP valves at rest"),
        ] {
            if t.contains_key(part) && !s.wiring.contains_key(wire) {
                warnings.push(format!("{}: engine '{}' has [sim.{part}] and [sim.wiring] no {wire}: it runs {then}", c.id, e.id));
            }
        }
    }
    if s.vehicle.is_some() && Chip::from_name(&s.cpu) != Some(Chip::Mc68336) {
        warnings.push(format!("{}: [sim] vehicle is read only for an mc68336 board; this one is {}", c.id, s.cpu));
    }
    (problems, warnings)
}

/// RAM held at a value for a run ([`crate::sh::emu::Machine::pin_byte`]): a state the
/// controller's own logic would otherwise leave elsewhere. Never a change to the image.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hold {
    pub address: u32,
    /// The bits forced (default all).
    #[serde(default = "all_bits")]
    pub mask: u8,
    pub value: u8,
    pub evidence: String,
    #[serde(default)]
    pub note: String,
}

fn all_bits() -> u8 {
    0xff
}

/// Where software keeps its fault records and which trouble code each reports: record `n` is
/// `record_size` bytes at `records + n × record_size` in RAM (`count` of them, 0 = no fault
/// stored or pending); its code is the 16-bit word at `code_at` in entry `n` of the code
/// table, `code_size` bytes an entry from `codes` in the image (SAE form: the top two bits
/// P / C / B / U).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Faults {
    pub records: u32,
    pub record_size: u8,
    pub count: u32,
    pub codes: u32,
    pub code_size: u32,
    pub code_at: u32,
    pub evidence: String,
    #[serde(default)]
    pub note: String,
}

impl Faults {
    /// Record `n`'s trouble code ("P0455"), from the image's code table.
    pub fn code(&self, image: &[u8], n: u32) -> Option<String> {
        let at = (self.codes + n * self.code_size + self.code_at) as usize;
        let w = u16::from_be_bytes([*image.get(at)?, *image.get(at + 1)?]);
        Some(patina_core::dtc::text(w))
    }

    /// Record `n`'s raw value, from memory read a byte at a time.
    pub fn record(&self, n: u32, peek: impl Fn(u32) -> Option<u8>) -> Option<u32> {
        let base = self.records + n * u32::from(self.record_size);
        (0..u32::from(self.record_size)).try_fold(0u32, |v, k| Some(v << 8 | u32::from(peek(base + k)?)))
    }
}

/// A RAM value worth showing, as `raw × scale + offset` in `unit` (or one bit of it).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RamValue {
    pub name: String,
    pub address: u32,
    /// Bytes: 1, 2 or 4 (big-endian).
    #[serde(default = "one")]
    pub size: u8,
    #[serde(default)]
    pub signed: bool,
    /// Show this bit (0–31) alone, as 0 / 1.
    #[serde(default)]
    pub bit: Option<u8>,
    #[serde(default = "unit_scale")]
    pub scale: f64,
    #[serde(default)]
    pub offset: f64,
    #[serde(default)]
    pub unit: String,
    pub evidence: String,
    #[serde(default)]
    pub note: String,
}

fn one() -> u8 {
    1
}
fn unit_scale() -> f64 {
    1.0
}

impl RamValue {
    /// The value from the raw bytes read at its address (`peek` reads one byte).
    pub fn read(&self, peek: impl Fn(u32) -> Option<u8>) -> Option<f64> {
        let mut raw: u32 = 0;
        for k in 0..u32::from(self.size) {
            raw = (raw << 8) | u32::from(peek(self.address.wrapping_add(k))?);
        }
        if let Some(b) = self.bit {
            return Some(f64::from((raw >> b) & 1));
        }
        let v = match (self.signed, self.size) {
            (true, 1) => f64::from(raw as u8 as i8),
            (true, 2) => f64::from(raw as u16 as i16),
            (true, _) => f64::from(raw as i32),
            _ => f64::from(raw),
        };
        Some(v * self.scale + self.offset)
    }
}

/// Bytes an image holds at an address: `bytes` as hex digits, or `text`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Signature {
    at: usize,
    bytes: Option<String>,
    text: Option<String>,
}

impl Signature {
    fn bytes(&self) -> Result<Vec<u8>, String> {
        match (&self.bytes, &self.text) {
            (Some(h), None) => {
                let h: String = h.chars().filter(|c| !c.is_whitespace()).collect();
                if !h.len().is_multiple_of(2) || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(format!("signature at {:#x}: bytes must be hex digits, two per byte", self.at));
                }
                Ok((0..h.len()).step_by(2).map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap_or(0)).collect())
            }
            (None, Some(t)) => Ok(t.as_bytes().to_vec()),
            _ => Err(format!("signature at {:#x}: give bytes or text", self.at)),
        }
    }

    fn matches(&self, image: &[u8]) -> bool {
        self.bytes().is_ok_and(|b| image.get(self.at..self.at + b.len()) == Some(&b[..]))
    }
}

/// Software a controller runs: how to recognise its images and what a run of it needs.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Software {
    name: String,
    #[serde(rename = "match")]
    matches: Vec<Signature>,
    #[serde(default)]
    note: String,
    #[serde(default)]
    hold: Vec<Hold>,
    /// The stores of the software's RAM self-test (a pattern written, read back, the word
    /// restored): they pass the holds, so the test sees RAM behave as RAM.
    #[serde(default)]
    ram_test: Vec<u32>,
    #[serde(default)]
    ram: Vec<RamValue>,
    #[serde(default)]
    faults: Option<Faults>,
}

/// A controller definition's `[sim]`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct ControllerSim {
    cpu: String,
    /// The engine definition it is wired to, if it runs one.
    engine: Option<String>,
    /// The vehicle the board is put in: its transmission and chassis behind the engine (a
    /// controller that drives its transmission itself, wired in `[sim.board.transmission]`).
    vehicle: Option<String>,
    /// The CAN controller wired to the diagnostic connector.
    #[serde(default)]
    diagnostic_can: usize,
    #[serde(default)]
    note: String,
    /// The board: a [`Board`] for the SH7058, a [`Board32`] for the MC68336 family.
    #[serde(default)]
    board: toml::Table,
    /// Its wiring to the engine: merged into the engine's `[sim]` to make an [`EngineSpec`].
    #[serde(default)]
    wiring: toml::Table,
    #[serde(default)]
    software: Vec<Software>,
    /// What a healthy car on this controller does, for technician checks (`patina-virtual`'s
    /// `check`): each limit with its evidence. Read there, carried here as written.
    #[serde(default)]
    checks: toml::Table,
}

/// An image a rig recognised.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub controller: String,
    pub software: String,
}

/// The rig to run an image on: board, engine and the software's needs.
#[derive(Debug, Clone)]
pub struct Rig {
    pub controller: String,
    pub controller_name: String,
    pub cpu: Chip,
    /// The software recognised (None: run on the board without software-specific data).
    pub software: Option<String>,
    /// The SH7058's board (the default board for other chips).
    pub board: Board,
    /// The board of an MC68336-family controller.
    pub board32: Option<Board32>,
    pub engine_id: Option<String>,
    pub engine: Option<EngineSpec>,
    /// The vehicle whose drivetrain is behind the engine, if the board drives one.
    pub vehicle_id: Option<String>,
    pub diagnostic_can: usize,
    pub holds: Vec<Hold>,
    /// Instructions whose stores pass any hold: the software's RAM self-test's
    /// ([`Rig::apply_holds`]).
    pub ram_test: Vec<u32>,
    pub ram: Vec<RamValue>,
    /// Where the software keeps its fault records, if known.
    pub faults: Option<Faults>,
    pub note: String,
    /// The controller definition's `[sim.checks]`, as written.
    pub checks: toml::Table,
}

fn controller_sim(c: &ControllerDef) -> Option<Result<ControllerSim, String>> {
    let t = c.sim.as_ref()?;
    Some(toml::Value::Table(t.clone()).try_into::<ControllerSim>().map_err(|e| format!("{}: [sim]: {e}", c.id)))
}

/// Controllers whose definitions say how to run them: (id, name).
pub fn rigs(lib: &Library) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = lib.controllers().values().filter(|c| c.sim.is_some()).map(|c| (c.id.clone(), c.name.clone())).collect();
    out.sort();
    out
}

/// The rigs whose software signatures `image` holds.
pub fn identify(lib: &Library, image: &[u8]) -> Vec<Found> {
    let mut out = Vec::new();
    for c in lib.controllers().values() {
        if let Some(Ok(s)) = controller_sim(c) {
            for sw in &s.software {
                if !sw.matches.is_empty() && sw.matches.iter().all(|m| m.matches(image)) {
                    out.push(Found { controller: c.id.clone(), software: sw.name.clone() });
                }
            }
        }
    }
    out.sort_by(|a, b| (&a.controller, &a.software).cmp(&(&b.controller, &b.software)));
    out
}

/// The first image file whose software is `software` (a `[[sim.software]]` name), looked for
/// in the projects' image folders ([`patina_defs::place::image_dirs`]).
pub fn find_image(lib: &Library, software: &str) -> Option<PathBuf> {
    for dir in patina_defs::place::image_dirs(lib.root()) {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
        files.sort();
        for f in files {
            if std::fs::read(&f).is_ok_and(|b| identify(lib, &b).iter().any(|x| x.software == software)) {
                return Some(f);
            }
        }
    }
    None
}

/// The rig for `image`: the one rig whose software it is.
pub fn for_image(lib: &Library, image: &[u8]) -> Result<Rig, String> {
    match identify(lib, image).as_slice() {
        [f] => Rig::load(lib, &f.controller, Some(&f.software)),
        [] => Err(format!(
            "no definition identifies this image; controllers that can be simulated: {}",
            rigs(lib).iter().map(|r| r.0.as_str()).collect::<Vec<_>>().join(", ")
        )),
        many => Err(format!(
            "several definitions identify this image: {}",
            many.iter().map(|f| format!("{} ({})", f.controller, f.software)).collect::<Vec<_>>().join(", ")
        )),
    }
}

/// The engine spec for `engine` (an engine definition with `[sim]`) wired as `wiring` says.
fn engine_spec(lib: &Library, engine: &str, wiring: &toml::Table) -> Result<EngineSpec, String> {
    let def = lib.engine(engine).ok_or_else(|| format!("no engine definition '{engine}'"))?;
    let mut t = def.sim.clone().ok_or_else(|| format!("engine '{}' has no [sim] section", def.id))?;
    let body = t.remove("throttle_body");
    let phaser = t.remove("cam_phaser");
    let evap = t.remove("evap");
    // Wheels: each named in the engine, wired to the input the controller reads it on; a
    // wheel the controller does not read is left out.
    let inputs: BTreeMap<String, String> = match wiring.get("wheels") {
        Some(w) => w.clone().try_into().map_err(|e| format!("wiring.wheels: {e}"))?,
        None => BTreeMap::new(),
    };
    let mut wheels = Vec::new();
    for w in t.remove("wheels").and_then(|w| w.as_array().cloned()).unwrap_or_default() {
        let mut w = w.as_table().cloned().ok_or("engine wheels: tables")?;
        let name = w.remove("name").and_then(|n| n.as_str().map(String::from)).ok_or_else(|| format!("engine '{}': every wheel needs a name", def.id))?;
        if let Some(input) = inputs.get(&name) {
            w.insert("input".into(), toml::Value::String(input.clone()));
            wheels.push(toml::Value::Table(w));
        }
    }
    if let Some(unknown) = inputs.keys().find(|n| {
        !def.sim
            .as_ref()
            .and_then(|s| s.get("wheels"))
            .and_then(|w| w.as_array())
            .is_some_and(|ws| ws.iter().any(|w| w.get("name").and_then(|x| x.as_str()) == Some(n.as_str())))
    }) {
        return Err(format!("wiring.wheels: engine '{}' has no wheel '{unknown}'", def.id));
    }
    t.insert("wheels".into(), toml::Value::Array(wheels));
    for (k, v) in wiring {
        match k.as_str() {
            "wheels" => {}
            // Each phaser's solenoid by the wheel it turns; the mechanics are the engine's.
            "phasers" => {
                let wired = v.as_table().ok_or("wiring.phasers: a table of wheel = [duty, cycle]")?;
                let mech = phaser.as_ref().and_then(|b| b.as_table()).ok_or_else(|| format!("wiring has cam phasers but engine '{}' no cam_phaser", def.id))?;
                let mut out = Vec::new();
                for (wheel, regs) in wired {
                    let input = inputs.get(wheel).ok_or_else(|| format!("wiring.phasers: wheel '{wheel}' is not wired"))?;
                    let mut m = mech.clone();
                    m.insert("input".into(), toml::Value::String(input.clone()));
                    m.insert("duty".into(), regs.clone());
                    out.push(toml::Value::Table(m));
                }
                t.insert("phasers".into(), toml::Value::Array(out));
            }
            // The EVAP valves' drives; the system itself (volumes, valves, leak) is the
            // engine's (it stands for the vehicle's tank and canister).
            "evap" => {
                let mut m =
                    evap.as_ref().and_then(|b| b.as_table()).cloned().ok_or_else(|| format!("wiring has EVAP valves but engine '{}' no evap", def.id))?;
                m.extend(v.as_table().cloned().ok_or("wiring.evap: a table")?);
                t.insert("evap".into(), toml::Value::Table(m));
            }
            // The pump solenoid's pin; the rail and its pump are the engine's.
            "rail" => {
                let mut m = t
                    .get("rail")
                    .and_then(|r| r.as_table())
                    .cloned()
                    .ok_or_else(|| format!("wiring has a fuel rail but engine '{}' no rail", def.id))?;
                m.extend(v.as_table().cloned().ok_or("wiring.rail: a table")?);
                t.insert("rail".into(), toml::Value::Table(m));
            }
            "throttle_motor" => {
                let mut m = v.as_table().cloned().ok_or("wiring.throttle_motor: a table")?;
                let body =
                    body.as_ref().and_then(|b| b.as_table()).ok_or_else(|| format!("wiring has a throttle motor but engine '{}' no throttle_body", def.id))?;
                m.extend(body.clone());
                t.insert("throttle_motor".into(), toml::Value::Table(m));
            }
            _ => {
                t.insert(k.clone(), v.clone());
            }
        }
    }
    if !wiring.contains_key("evap")
        && let Some(e) = evap
    {
        t.insert("evap".into(), e);
    }
    let spec = toml::Value::Table(t).try_into::<EngineSpec>().map_err(|e| format!("engine '{}' wired: {e}", def.id))?;
    for s in &spec.sensors {
        if !Engine::QUANTITIES.contains(&s.quantity.as_str()) {
            return Err(format!(
                "engine '{}' wired: a sensor reads '{}', a quantity the engine does not have (it has: {})",
                def.id,
                s.quantity,
                Engine::QUANTITIES.join(", ")
            ));
        }
        if s.quantity == "lambda_post" && !spec.catalysts.iter().any(|c| c.cylinders == s.cylinders) {
            return Err(format!("engine '{}' wired: a lambda_post sensor on cylinders {:?}, and no catalyst with those cylinders", def.id, s.cylinders));
        }
        if ["rail_mpa", "pump_share"].contains(&s.quantity.as_str()) && spec.rail.is_none() {
            return Err(format!("engine '{}' wired: a {} sensor, and the engine has no rail ([sim.rail])", def.id, s.quantity));
        }
    }
    if let Some(m) = &spec.volumetric_map {
        m.check().map_err(|e| format!("engine '{}': {e}", def.id))?;
    }
    Ok(spec)
}

impl Rig {
    /// The rig of controller `controller` (its id), with `software`'s data if given.
    pub fn load(lib: &Library, controller: &str, software: Option<&str>) -> Result<Rig, String> {
        let c = lib.controller(controller).ok_or_else(|| format!("no controller definition '{controller}'"))?;
        let s = controller_sim(c).ok_or_else(|| format!("controller '{}' has no [sim] section: it cannot be simulated", c.id))??;
        let cpu = Chip::from_name(&s.cpu).ok_or_else(|| {
            let have: Vec<&str> = Chip::ALL.iter().map(|c| c.name()).collect();
            format!("controller '{}' runs on a {}: there is no emulator for it yet (emulated: {})", c.id, s.cpu, have.join(", "))
        })?;
        let sw = match software {
            Some(n) => Some(s.software.iter().find(|x| x.name == n).ok_or_else(|| format!("controller '{}' has no software '{n}'", c.id))?),
            None => None,
        };
        for sig in s.software.iter().flat_map(|x| &x.matches) {
            sig.bytes()?;
        }
        for x in &s.software {
            let graded = x
                .hold
                .iter()
                .map(|h| (format!("hold at {:#x}", h.address), &h.evidence))
                .chain(x.ram.iter().map(|r| (format!("ram '{}'", r.name), &r.evidence)))
                .chain(x.faults.iter().map(|f| ("faults".to_string(), &f.evidence)));
            for (what, g) in graded {
                if g.parse::<patina_core::Evidence>().is_err() {
                    return Err(format!("{}: software '{}': {what}: evidence '{g}' (one of M, O, I, D or W)", c.id, x.name));
                }
            }
        }
        let mut note = s.note.clone();
        if let Some(sw) = sw.filter(|x| !x.note.is_empty()) {
            note = format!("{note} {}", sw.note).trim().to_string();
        }
        let mut rig = Rig {
            controller: c.id.clone(),
            controller_name: c.name.clone(),
            cpu,
            software: sw.map(|x| x.name.clone()),
            board: Board::default(),
            board32: None,
            engine_id: s.engine.as_ref().and_then(|e| lib.engine(e)).map(|e| e.id.clone()),
            engine: None,
            vehicle_id: None,
            diagnostic_can: s.diagnostic_can,
            holds: sw.map(|x| x.hold.clone()).unwrap_or_default(),
            ram_test: sw.map(|x| x.ram_test.clone()).unwrap_or_default(),
            ram: sw.map(|x| x.ram.clone()).unwrap_or_default(),
            faults: sw.and_then(|x| x.faults.clone()),
            note,
            checks: s.checks.clone(),
        };
        if cpu == Chip::Mc68336 {
            let mut t = s.board.clone();
            t.insert("cpu".into(), toml::Value::String(s.cpu.clone()));
            let mut b = toml::Value::Table(t).try_into::<Board32>().map_err(|e| format!("{}: [sim.board]: {e}", c.id))?;
            if let Some(e) = &s.engine {
                let spec = engine_spec(lib, e, &s.wiring)?;
                b.fit_engine(spec.clone()).map_err(|x| format!("{}: {x}", c.id))?;
                rig.engine = Some(spec);
            } else if !s.wiring.is_empty() {
                return Err(format!("{}: [sim.wiring] without an engine", c.id));
            }
            if let Some(vid) = &s.vehicle {
                let v = lib.vehicle(vid).ok_or_else(|| format!("{}: [sim] vehicle '{vid}' not found", c.id))?;
                if v.ecm != c.id || s.engine.as_ref().and_then(|e| lib.engine(e)).map(|e| &e.id) != Some(&v.engine) {
                    return Err(format!("{}: vehicle '{}' has {} with {}, not this controller with its engine", c.id, v.id, v.engine, v.ecm));
                }
                let t = lib.transmission(&v.transmission).ok_or_else(|| format!("vehicle '{}': no transmission '{}'", v.id, v.transmission))?;
                b.fit_drivetrain(DrivetrainSpec { transmission: t.clone(), chassis: v.chassis.clone() }).map_err(|x| format!("{}: {x}", c.id))?;
                rig.vehicle_id = Some(v.id.clone());
            }
            rig.board32 = Some(b);
            return Ok(rig);
        }
        rig.board = toml::Value::Table(s.board.clone()).try_into::<Board>().map_err(|e| format!("{}: [sim.board]: {e}", c.id))?;
        let chip = Sh7058::new();
        for (name, _) in &rig.board.pulses {
            chip.input(name).ok_or_else(|| format!("{}: board pulse on '{name}', not a timer input", c.id))?;
        }
        rig.engine = match &s.engine {
            Some(e) => {
                let spec = engine_spec(lib, e, &s.wiring)?;
                // The wheels' inputs must be the chip's, and the injector, coil and fuel-pump
                // pins its outputs (a pin it has no such name for would never fire).
                Engine::new(spec.clone(), &chip, 0.0, CPU_HZ).map_err(|x| format!("{}: {x}", c.id))?;
                let pins = chip.output_pins(&rig.board.outputs);
                let pump = spec.rail.iter().map(|r| &r.pump_pin).filter(|p| !p.is_empty());
                if let Some(p) = spec.injectors.iter().chain(&spec.spark).chain(pump).find(|p| !pins.contains(p)) {
                    return Err(format!("{}: [sim.wiring] output pin '{p}': no such output on the SH7058 or the board's output registers", c.id));
                }
                Some(spec)
            }
            None => None,
        };
        Ok(rig)
    }

    /// Hold RAM for the run (`holds`: the software's, or any others), letting the software's
    /// RAM self-test through: a test that finds a word it cannot write reports a memory
    /// fault, and the fault changes what the controller does (the VK56DE ECM's P0605 stops
    /// its electronic throttle).
    pub fn apply_holds(&self, sim: &mut Sim, holds: &[Hold]) {
        for h in holds {
            sim.machine.pin_byte(h.address, h.mask, h.value);
        }
        for &pc in &self.ram_test {
            sim.machine.unpinned_at(pc);
        }
    }

    /// The board powered up with `image` in flash, from reset: the EEPROM holding `state`'s
    /// (blank without), the RAM `state` kept, the software's holds applied, and the engine
    /// (stopped, the controls at their defaults) attached.
    pub fn start(&self, image: &Image, state: &EcuState) -> Result<Sim, String> {
        if self.cpu != Chip::Sh7058 {
            return Err(format!("{} runs on an {}: start it with Rig::start32", self.controller, self.cpu));
        }
        let mut board = self.board.clone();
        if let (Some(e), Some(c)) = (board.eeprom.as_mut(), &state.eeprom) {
            e.contents = c.clone();
        }
        // A reprogrammed flash runs in place of the image it was started from.
        let reflashed = state.flash.as_ref().filter(|f| f.len() == image.bytes.len()).map(|f| Image { bytes: f.clone(), base: image.base });
        let mut sim = Sim::new(reflashed.as_ref().unwrap_or(image), &board);
        sim.diagnostic_can = Some(self.diagnostic_can);
        if let Some(ram) = &state.ram {
            if ram.len() != (IO_BASE - RAM_BASE) as usize {
                return Err(format!("saved RAM: {} bytes, not the {} of the on-chip RAM", ram.len(), IO_BASE - RAM_BASE));
            }
            sim.machine.set_memory(RAM_BASE, ram);
        }
        self.apply_holds(&mut sim, &self.holds);
        if let Some(spec) = &self.engine {
            let mut e = Engine::new(spec.clone(), &sim.chip.borrow(), 0.0, CPU_HZ)?;
            e.controls = Controls::default();
            sim.engine = Some(e);
        }
        Ok(sim)
    }
}

impl Rig {
    /// An MC68336-family controller's board powered up with `image` in flash, from reset.
    /// The software's holds are applied, its RAM self-test's stores passing them.
    pub fn start32(&self, image: &Image) -> Result<Rig32, String> {
        self.start32_with(image, &EcuState::default())
    }

    /// [`Rig::start32`] with the board's kept RAM from an earlier run (`state.ram`, as
    /// [`EcuState::of32`] took it).
    pub fn start32_with(&self, image: &Image, state: &EcuState) -> Result<Rig32, String> {
        let b = self.board32.as_ref().ok_or_else(|| format!("{} runs on an {}, not an MC68336", self.controller, self.cpu))?;
        let mut rig = b.build(image)?;
        if let Some(r) = &state.ram {
            rig.restore_kept(r);
        }
        for h in &self.holds {
            rig.machine.pin_byte(h.address, h.mask, h.value);
        }
        for &pc in &self.ram_test {
            rig.machine.unpinned_at(pc);
        }
        Ok(rig)
    }
}

/// A controller's own state between runs, as a real one keeps it between drives: its EEPROM,
/// and its RAM on the back-up supply. Kept in a folder: `eeprom.bin`, `ram.bin`.
#[derive(Debug, Clone, Default)]
pub struct EcuState {
    pub eeprom: Option<Vec<u8>>,
    pub ram: Option<Vec<u8>>,
    /// Its flash, once its own code has reprogrammed it: the image it runs from then on, in
    /// place of the file it was started from.
    pub flash: Option<Vec<u8>>,
}

pub const STATE_EEPROM: &str = "eeprom.bin";
pub const STATE_RAM: &str = "ram.bin";
const STATE_FLASH: &str = "flash.bin";

/// Where simulated controllers' saved states go in a state folder (`patina_defs::place`):
/// `ecus/`.
pub fn ecu_state_root(state: &Path) -> PathBuf {
    state.join("ecus")
}

/// The default saved-state folder for an image file: `ecus/<file stem>` in the state folder
/// `state`.
pub fn state_dir(state: &Path, image_path: &Path) -> PathBuf {
    let stem = image_path.file_stem().map_or("ecm".into(), |n| n.to_string_lossy().into_owned());
    let safe: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect();
    ecu_state_root(state).join(safe)
}

impl EcuState {
    /// What `dir` holds (nothing, for a folder not there yet).
    pub fn load(dir: &Path) -> Result<EcuState, String> {
        let read = |f: &str| -> Result<Option<Vec<u8>>, String> {
            let p = dir.join(f);
            if p.is_file() { std::fs::read(&p).map(Some).map_err(|e| format!("{}: {e}", p.display())) } else { Ok(None) }
        };
        Ok(EcuState { eeprom: read(STATE_EEPROM)?, ram: read(STATE_RAM)?, flash: read(STATE_FLASH)? })
    }

    /// The state `sim` holds now.
    pub fn of(sim: &Sim) -> EcuState {
        let eeprom = sim.chip.borrow().spi.iter().find_map(|w| w.device.contents()).map(<[u8]>::to_vec);
        let ram = (RAM_BASE..IO_BASE).map(|x| sim.machine.peek(x, 1).unwrap_or(0) as u8).collect();
        let flash = sim.reprogrammed().then(|| sim.machine.image().bytes.clone());
        EcuState { eeprom, ram: Some(ram), flash }
    }

    /// The state a CPU32 board keeps: its kept RAM.
    pub fn of32(rig: &Rig32) -> EcuState {
        EcuState { eeprom: None, ram: Some(rig.kept()), flash: None }
    }

    /// Write it to `dir` (each file replaced whole).
    pub fn save(&self, dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let write = |file: &str, data: &[u8]| -> Result<(), String> {
            let tmp = dir.join(format!("{file}.tmp"));
            std::fs::write(&tmp, data).and_then(|()| std::fs::rename(&tmp, dir.join(file))).map_err(|e| format!("{}: {e}", dir.join(file).display()))
        };
        if let Some(e) = &self.eeprom {
            write(STATE_EEPROM, e)?;
        }
        if let Some(r) = &self.ram {
            write(STATE_RAM, r)?;
        }
        if let Some(f) = &self.flash {
            write(STATE_FLASH, f)?;
        }
        Ok(())
    }
}
