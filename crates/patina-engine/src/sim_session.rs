//! Simulation sessions over MCP: an image booted once on its rig, with its vehicle, then
//! driven run by run, probed, asked over OBD, and checkpointed — kept by name, to come back to
//! and try something else from — so a rare moment (a monitor's test minutes into a drive) is
//! reached once, not once per question.
//!
//! Two runners behind one set of tools, chosen when the session opens:
//! - the vehicle session ([`patina_virtual::session::Session`]): an SH7058 image on the rig
//!   its signature picks, in its vehicle; a checkpoint is a copy of the whole machine. One
//!   worker thread owns these sessions (the emulator is single-threaded: its devices are
//!   shared through `Rc`); each tool call sends it a job and waits.
//! - the board runner ([`crate::sim_board`]): a CPU32 rig (its J1850 link, its drivetrain), a
//!   controller named by hand, or the chip alone ("bare"); each session on a thread of its
//!   own; a checkpoint is a point in its input log, restored by replaying it.
//!
//! Both kinds are kept in one registry, [`Sims`], owned by the [`Engine`]: one name space and
//! one limit. Listed last in the catalogue ([`crate::tools::all`]). A session
//! lives until `sim_close` or the engine stops. Nothing is saved unless `sim_save_state` is called.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU32, Ordering},
        mpsc,
    },
};

use serde::Deserialize;
use serde_json::{Value, json};

use patina_re::{
    Image,
    rig::{self, EcuState},
};
use patina_sim::Range;
use patina_virtual::session::{MonitorStatus, Schedule, Session, codes_of};

use crate::Engine;
use crate::args::{Addr, addr_schema, hex, image_bytes, image_schema, no_args, obj, parse};
use crate::sim_board::{self, Until};
use crate::tools::{Tier, Tool};

/// The longest run one call makes, emulated ms (calls are synchronous: run long drives in
/// several calls, checkpointing on the way).
const MAX_RUN_MS: f64 = 600_000.0;
/// The most lines one run returns.
const MAX_LINES: usize = 1000;
/// The most bytes `sim_read` dumps.
const MAX_DUMP: u32 = 0x4000;
/// Sessions open at once, of both runners.
pub const MAX_SESSIONS: usize = 4;

struct Open {
    session: Session,
    /// What each line shows beyond the session's own: scaled watches, the engine's truth,
    /// burns.
    probes: sim_board::LineProbes,
    image: String,
    vehicle: Option<String>,
    state_dir: Option<PathBuf>,
    checkpoints: BTreeMap<String, Session>,
}

#[derive(Default)]
struct Bench {
    sessions: BTreeMap<String, Open>,
}

impl Bench {
    fn get(&mut self, name: &str) -> Result<&mut Open, String> {
        let known = self.sessions.keys().cloned().collect::<Vec<_>>().join(", ");
        self.sessions.get_mut(name).ok_or_else(|| format!("no simulation session '{name}' (open: {})", if known.is_empty() { "none" } else { &known }))
    }
}

type Job = Box<dyn FnOnce(&mut Bench) + Send>;

/// The engine's simulation sessions, of both runners: one name space, one limit.
#[derive(Default)]
pub struct Sims {
    /// Board sessions, each on its own thread.
    pub(crate) boards: sim_board::Boards,
    /// The thread the vehicle sessions live on, started with the first; it ends with the engine.
    vehicles: OnceLock<Mutex<mpsc::Sender<Job>>>,
    /// The number of the last name given out.
    next: AtomicU32,
}

impl Sims {
    /// The names of the open sessions, both runners'.
    fn names(&self) -> Result<Vec<String>, String> {
        let mut all = self.boards.names();
        if self.vehicles.get().is_some() {
            all.extend(self.on_vehicles(|b| Ok(b.sessions.keys().cloned().collect::<Vec<_>>()))?);
        }
        all.sort();
        Ok(all)
    }

    /// The runner session `id` is on.
    fn runner(&self, id: &str) -> Result<&'static dyn SimRunner, String> {
        if self.boards.has(id) {
            return Ok(&BoardRunner);
        }
        let names = self.names()?;
        if names.iter().any(|n| n == id) {
            return Ok(&VehicleRunner);
        }
        Err(if names.is_empty() {
            format!("no simulation session '{id}' (none open: sim_open one)")
        } else {
            format!("no simulation session '{id}' (open: {})", names.join(", "))
        })
    }

    /// The name for a new session (`wanted`, or the next free `sN`), with room for it.
    fn name_for(&self, wanted: Option<String>) -> Result<String, String> {
        let names = self.names()?;
        if names.len() >= MAX_SESSIONS {
            return Err(format!("{MAX_SESSIONS} sessions are open; sim_close one first"));
        }
        match wanted {
            Some(n) if names.contains(&n) => Err(format!("a session '{n}' is open already")),
            Some(n) => Ok(n),
            None => loop {
                let n = format!("s{}", self.next.fetch_add(1, Ordering::Relaxed) + 1);
                if !names.contains(&n) {
                    return Ok(n);
                }
            },
        }
    }

    /// Run `f` on the vehicle sessions' thread and wait for its result. A panic in it is an
    /// error, and the sessions survive it.
    fn on_vehicles<R: Send + 'static>(&self, f: impl FnOnce(&mut Bench) -> Result<R, String> + Send + 'static) -> Result<R, String> {
        on_thread(&self.vehicles, f)
    }
}

fn on_thread<R: Send + 'static>(
    worker: &OnceLock<Mutex<mpsc::Sender<Job>>>,
    f: impl FnOnce(&mut Bench) -> Result<R, String> + Send + 'static,
) -> Result<R, String> {
    let tx = worker.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("sim-sessions".into())
            .stack_size(32 << 20)
            .spawn(move || {
                let mut bench = Bench::default();
                for job in rx {
                    job(&mut bench);
                }
            })
            .expect("the simulation sessions' thread");
        Mutex::new(tx)
    });
    let (rtx, rrx) = mpsc::channel();
    let job: Job = Box::new(move |b| {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(b))).unwrap_or_else(|p| {
            let why = p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
            Err(format!("the simulation failed: {why}"))
        });
        let _ = rtx.send(r);
    });
    tx.lock()
        .map_err(|_| "the simulation sessions are unavailable".to_string())?
        .send(job)
        .map_err(|_| "the simulation sessions' thread stopped".to_string())?;
    rrx.recv().map_err(|_| "the simulation sessions' thread stopped".to_string())?
}

fn range(s: &str) -> Result<Range, String> {
    match s {
        "P" | "R" | "N" | "D" => Ok(Range::from_lever(s)),
        _ => Err(format!("range '{s}': P, R, N or D")),
    }
}

fn bytes(text: &str) -> Result<Vec<u8>, String> {
    let h: String = text.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if h.is_empty() || !h.len().is_multiple_of(2) || text.chars().any(|c| !c.is_ascii_hexdigit() && !c.is_whitespace()) {
        return Err(format!("'{text}': hex bytes such as \"01 0d\""));
    }
    Ok((0..h.len()).step_by(2).map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap_or(0)).collect())
}

// ---------------------------------------------------------------- tools

fn sim_open(e: &Engine, args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        image: String,
        session: Option<String>,
        controller: Option<String>,
        vehicle: Option<String>,
        state: Option<String>,
        fresh: Option<String>,
        gear_report: Option<String>,
        start: Option<bool>,
    }
    let a: A = parse(args)?;
    let image = Image::new(image_bytes(&a.image)?);
    let lib = e.library.clone();
    let behaviors = e.behaviors.clone();
    let state_dir = match a.state.as_deref() {
        Some("none") => None,
        Some(s) => Some(crate::discover::state_folder(e.state_dir(), s)?),
        None => Some(rig::state_dir(e.state_dir(), Path::new(&a.image))),
    };
    // The runner: the vehicle session for an SH7058 rig its signature picks; the board
    // runner for a CPU32 rig, a controller named by hand, or the chip alone.
    let rig = match a.controller.as_deref() {
        Some(_) => None,
        None => Some(rig::for_image(&lib, &image.bytes).map_err(|x| format!("{x}; name the controller, or \"bare\" for the chip alone"))?),
    };
    if rig.as_ref().is_none_or(|r| r.cpu == patina_re::rig::Chip::Mc68336) {
        if a.gear_report.is_some() {
            return Err("gear_report: the vehicle session's (an SH7058 image in its vehicle, no controller named)".into());
        }
        let name = e.sims.name_for(a.session)?;
        let vehicle = a.vehicle.filter(|v| v != "none");
        let start =
            sim_board::StartArgs { image: a.image, controller: a.controller, vehicle, state: state_dir.map(|d| d.display().to_string()), fresh: a.fresh };
        let mut status = sim_board::open(e, &name, start)?;
        if a.start == Some(true) {
            let start = sim_board::SetArgs { start: Some(true), ..Default::default() };
            status = sim_board::run(e, &name, 0.0, 100.0, Some(start), Vec::new(), None)?["status"].take();
        }
        return Ok(json!({
            "session": name,
            "runner": "board",
            "controller": status["controller"],
            "software": status["software"],
            "cpu": status["cpu"],
            "vehicle": status["vehicle"],
            "status": status,
            "note": "The board runner: emulated time moves only in sim_run; the key is on and the engine stopped unless start was given (or sim_run set {start: true}). A checkpoint here is replayed from the start when restored. Nothing is saved unless sim_save_state is called.",
        }));
    }
    let rig = rig.expect("an SH7058 rig");
    // The vehicle: given, "none", or the one definition that runs this controller.
    let vehicle = match a.vehicle.as_deref() {
        Some("none") => None,
        Some(v) => Some(v.to_string()),
        None => match patina_virtual::vehicle::vehicles_for(&lib, &rig.controller).as_slice() {
            [] => None,
            [(id, _)] => Some(id.clone()),
            many => {
                return Err(format!(
                    "several vehicles run {}: give vehicle ({})",
                    rig.controller,
                    many.iter().map(|v| v.0.as_str()).collect::<Vec<_>>().join(", ")
                ));
            }
        },
    };
    let mut state = match &state_dir {
        Some(d) => EcuState::load(d)?,
        None => EcuState::default(),
    };
    match a.fresh.as_deref() {
        None => {}
        Some("battery") => state.ram = None,
        Some("unit") => state = EcuState::default(),
        Some(f) => return Err(format!("fresh '{f}': battery or unit")),
    }
    let gear_report = match a.gear_report.as_deref() {
        None => None,
        Some("true") => Some(patina_core::GearReport::True),
        Some(v) => Some(patina_core::GearReport::Virtual {
            cap: v.trim_start_matches("virtual:").parse().map_err(|_| format!("gear_report '{v}': true or virtual:N"))?,
        }),
    };
    let path = a.image.clone();
    let name = e.sims.name_for(a.session)?;
    e.sims.on_vehicles(move |b| {
        if b.sessions.contains_key(&name) {
            return Err(format!("a session '{name}' is open already"));
        }
        let mut session = Session::open(&lib, &behaviors, image, vehicle.as_deref(), &state, gear_report)?;
        let cranks = a.start != Some(false);
        session.stop_cranking();
        if cranks {
            // As a driver: the key on a moment before the starter, so the controller has
            // finished what it does at key-on (the 11LS2E sets up its air model and checks its
            // electronic throttle in the first 1.5 s, and cranked sooner it stalls).
            session.run(KEY_ON_MS, KEY_ON_MS, &Schedule::default())?;
            session.start();
        }
        let faults: Vec<Value> = session.faults().iter().map(|f| json!({ "record": f.record, "code": f.code, "value": format!("{:06x}", f.to) })).collect();
        let out = json!({
            "session": name,
            "runner": "vehicle",
            "controller": session.rig.controller,
            "software": session.rig.software,
            "cpu": session.rig.cpu,
            "vehicle": vehicle,
            "state": state_dir.as_ref().map(|d| d.display().to_string()),
            "ms": session.ms(),
            "fault_records": if session.rig.faults.is_some() { json!(faults) } else { json!("the software definition names no fault records") },
            "diagnostic_can": session.rig.diagnostic_can,
            "note": if cranks { "Booted from reset, key on for 2 s, then started as a driver does (the starter turns until the engine runs, at most 4 s); inputs: Park, pedal 0, coolant 88 °C, intake 30 °C. Nothing is saved unless sim_save_state is called." } else { "Booted from reset, key on, engine stopped (start false); inputs: Park, pedal 0, coolant 88 °C, intake 30 °C. Nothing is saved unless sim_save_state is called." },
        });
        b.sessions.insert(name, Open { session, probes: sim_board::LineProbes::default(), image: path, vehicle, state_dir, checkpoints: BTreeMap::new() });
        Ok(out)
    })
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Set {
    pedal: Option<f64>,
    brake: Option<f64>,
    selector: Option<String>,
    grade: Option<f64>,
    /// Negative: none (the pedal is `pedal`).
    speed_kmh: Option<f64>,
    coolant_c: Option<f64>,
    intake_c: Option<f64>,
    /// A leak in the EVAP system, mm² (vehicle sessions).
    evap_leak_mm2: Option<f64>,
    /// Crank until the engine runs (a restart after a stall); false lets the starter go.
    start: Option<bool>,
    /// Hold the starter on, or let it go.
    starter: Option<bool>,
    #[serde(default)]
    pins: Vec<PinHold>,
    #[serde(default)]
    hold: Vec<RamHold>,
}

/// What `set` takes on the vehicle session (the board runner takes these and more).
const VEHICLE_SET: &[&str] =
    &["start", "starter", "pedal", "brake", "selector", "grade", "speed_kmh", "coolant_c", "intake_c", "evap_leak_mm2", "pins", "hold"];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RamHold {
    address: Addr,
    value: Addr,
    mask: Option<Addr>,
}

impl Until {
    fn check(&self) -> Result<(), String> {
        if !["eq", "ne", "lt", "le", "gt", "ge", "changes"].contains(&self.op.as_str()) {
            return Err(format!("until.op '{}': eq, ne, lt, le, gt, ge or changes", self.op));
        }
        if self.name.is_none() == self.address.is_none() {
            return Err("until: give address (with size) or name".into());
        }
        if !self.size.is_none_or(|s| [1, 2, 4].contains(&s)) {
            return Err("until.size: 1, 2 or 4".into());
        }
        Ok(())
    }

    /// The value now on a vehicle session (`rpm`: the last line's).
    fn value(&self, s: &Session, rpm: Option<f64>) -> Result<Option<f64>, String> {
        if let Some(n) = &self.name {
            if n == "rpm" {
                return Ok(rpm);
            }
            let r = s.rig.ram.iter().find(|x| &x.name == n).ok_or_else(|| {
                format!(
                    "until.name '{n}': \"rpm\" or one of the software's named RAM values ({})",
                    s.rig.ram.iter().map(|x| x.name.as_str()).collect::<Vec<_>>().join(", ")
                )
            })?;
            return Ok(r.read(|x| s.sim.machine.peek(x, 1).map(|v| v as u8)));
        }
        let at = self.address.as_ref().map(Addr::get).transpose()?.unwrap_or(0) as u32;
        let n = self.size.unwrap_or(1);
        let v = s.peek(at, n);
        let bits = 8 * u32::from(n);
        Ok(Some(if self.signed && v >> (bits - 1) & 1 == 1 { f64::from(v) - 2f64.powi(bits as i32) } else { f64::from(v) }))
    }

    fn holds(&self, v: Option<f64>, first: Option<f64>) -> bool {
        match (self.op.as_str(), v) {
            ("changes", v) => v != first,
            (_, None) => false,
            ("eq", Some(v)) => (v - self.value).abs() < 1e-9,
            ("ne", Some(v)) => (v - self.value).abs() >= 1e-9,
            ("lt", Some(v)) => v < self.value,
            ("le", Some(v)) => v <= self.value,
            ("gt", Some(v)) => v > self.value,
            ("ge", Some(v)) => v >= self.value,
            _ => false,
        }
    }
}

/// An address or a range of bytes: `"0xffff8000"` or `{ "address": "0xffff8000", "size": 16 }`.
#[derive(Deserialize)]
#[serde(untagged)]
enum Span {
    One(Addr),
    Range { address: Addr, size: u32 },
}

impl Span {
    fn get(&self) -> Result<(u32, u32), String> {
        let (a, n) = match self {
            Span::One(a) => (a.get()?, 1),
            Span::Range { address, size } => (address.get()?, *size),
        };
        if !(1..=65_536).contains(&n) {
            return Err(format!("{}: size 1 to 65536 bytes", hex(a as u32)));
        }
        Ok((a as u32, n))
    }
}

fn span_schema() -> Value {
    json!({ "oneOf": [addr_schema("Address"), { "type": "object", "properties": { "address": addr_schema("First address"), "size": { "type": "integer", "minimum": 1, "maximum": 65536, "description": "Bytes." } }, "required": ["address", "size"], "additionalProperties": false }] })
}

/// A set of bytes as the ranges it is made of.
fn spans(set: &std::collections::BTreeSet<u32>) -> Vec<Value> {
    let mut out: Vec<(u32, u32)> = Vec::new();
    for &x in set {
        match out.last_mut() {
            Some((a, n)) if a.wrapping_add(*n) == x => *n += 1,
            _ => out.push((x, 1)),
        }
    }
    out.into_iter().map(|(a, n)| json!({ "address": hex(a), "size": n })).collect()
}

/// The engine's quantities a line can show (`patina_re::plant::engine::Engine::value`).
const ENGINE_QUANTITIES: &[&str] = &[
    "rpm",
    "maf_gps",
    "throttle",
    "pedal",
    "map_kpa",
    "lambda",
    "air_mg",
    "film_mg",
    "load_nm",
    "coolant_c",
    "intake_c",
    "port_c",
    "battery_v",
    "battery_a",
    "injector_dead_ms",
    "baro_kpa",
    "fuel_c",
    "steering_mpa",
    "rail_mpa",
    "pump_share",
];

/// A vehicle session's line as the tool shows it: watched values with their name, scale and
/// unit (the value object every tool shares).
fn shown_line(l: &patina_virtual::session::Line, p: &sim_board::LineProbes) -> Value {
    let mut v = serde_json::to_value(l).unwrap_or_default();
    let watch: Vec<Value> = l
        .watch
        .iter()
        .map(|w| match p.watch.iter().find(|s| s.address == w.address && s.size == w.size) {
            Some(s) => s.shown(w.value),
            None => json!({ "address": hex(w.address), "size": w.size, "raw": hex(w.value) }),
        })
        .collect();
    v["watch"] = json!(watch);
    v
}

/// `s` from `by` ms on, as a schedule starting there (what held at `by` from 0).
fn shifted<T: Clone>(s: &[(f64, T)], by: f64) -> Vec<(f64, T)> {
    let mut out: Vec<(f64, T)> = s.iter().filter(|x| x.0 <= by).max_by(|a, b| a.0.total_cmp(&b.0)).map(|x| (0.0, x.1.clone())).into_iter().collect();
    out.extend(s.iter().filter(|x| x.0 > by).map(|(t, v)| (t - by, v.clone())));
    out
}

/// How long the key is on before `sim_open` starts the engine, ms.
const KEY_ON_MS: f64 = 2000.0;

fn shift(s: &Schedule, by: f64) -> Schedule {
    Schedule {
        pedal: shifted(&s.pedal, by),
        brake: shifted(&s.brake, by),
        range: shifted(&s.range, by),
        grade: shifted(&s.grade, by),
        speed_kmh: shifted(&s.speed_kmh, by),
        coolant_c: shifted(&s.coolant_c, by),
        intake_c: shifted(&s.intake_c, by),
        evap_leak_mm2: shifted(&s.evap_leak_mm2, by),
        pins: s.pins.iter().map(|&(t, r, b, l)| ((t - by).max(0.0), r, b, l)).collect(),
    }
}

/// A run's `schedule` as the board runner's settings at their times.
fn board_schedule(v: &Value) -> Result<Vec<(f64, sim_board::SetArgs)>, String> {
    let mut out = Vec::new();
    let Some(o) = v.as_object() else { return Ok(out) };
    for (k, series) in o {
        for item in series.as_array().ok_or_else(|| format!("schedule.{k}: a list"))? {
            if k == "pins" {
                let mut pin = item.clone();
                let at = pin.as_object_mut().and_then(|p| p.remove("at_ms")).and_then(|t| t.as_f64()).unwrap_or(0.0);
                out.push((at, parse(&json!({ "pins": [pin] }))?));
            } else {
                let at = item.get(0).and_then(Value::as_f64).ok_or_else(|| format!("schedule.{k}: [[ms, value], ...]"))?;
                out.push((at, parse(&json!({ k.as_str(): item.get(1).cloned().unwrap_or(Value::Null) }))?));
            }
        }
    }
    Ok(out)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PinHold {
    at_ms: Option<f64>,
    register: Addr,
    mask: Addr,
    level: Addr,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Plan {
    #[serde(default)]
    pedal: Vec<(f64, f64)>,
    #[serde(default)]
    brake: Vec<(f64, f64)>,
    #[serde(default)]
    selector: Vec<(f64, String)>,
    #[serde(default)]
    grade: Vec<(f64, f64)>,
    #[serde(default)]
    speed_kmh: Vec<(f64, f64)>,
    #[serde(default)]
    coolant_c: Vec<(f64, f64)>,
    #[serde(default)]
    intake_c: Vec<(f64, f64)>,
    #[serde(default)]
    evap_leak_mm2: Vec<(f64, f64)>,
    #[serde(default)]
    pins: Vec<PinHold>,
}

fn sim_run(e: &Engine, args: &Value) -> Result<Value, String> {
    let a: RunArgs = parse(args)?;
    if !(a.duration_ms >= 0.0 && a.duration_ms <= MAX_RUN_MS) {
        return Err(format!("duration_ms: 0 (only set) to {MAX_RUN_MS} (run longer drives in several calls)"));
    }
    let every = a.every_ms.unwrap_or((a.duration_ms / 20.0).max(100.0)).max(10.0);
    if a.duration_ms / every > MAX_LINES as f64 {
        return Err(format!("{} lines: at most {MAX_LINES} (raise every_ms)", (a.duration_ms / every).ceil()));
    }
    if let Some(u) = &a.until {
        u.check()?;
    }
    e.sims.runner(&a.session)?.run(e, a, every)
}

fn sim_probe(e: &Engine, args: &Value) -> Result<Value, String> {
    let a: ProbeArgs = parse(args)?;
    let mut specs = Vec::new();
    for w in &a.watch {
        let size = w.size.unwrap_or(1);
        if ![1, 2, 4].contains(&size) {
            return Err("watch size: 1, 2 or 4".into());
        }
        specs.push(sim_board::WatchSpec {
            address: w.address.u32()?,
            size,
            signed: w.signed,
            scale: w.scale.unwrap_or(1.0),
            offset: w.offset.unwrap_or(0.0),
            name: w.name.clone(),
            unit: w.unit.clone(),
        });
    }
    let watch: Vec<(u32, u8)> = specs.iter().map(|s| (s.address, s.size)).collect();
    if let Some(b) = a.burns.as_deref().filter(|b| !["none", "summary", "each"].contains(b)) {
        return Err(format!("burns '{b}': none, summary or each"));
    }
    if let Some(q) = a.engine.iter().flatten().find(|q| !ENGINE_QUANTITIES.contains(&q.as_str())) {
        return Err(format!("engine '{q}': one of {}", ENGINE_QUANTITIES.join(", ")));
    }
    let writes: Vec<(u32, u32)> = a.writes.iter().map(Span::get).collect::<Result<_, _>>()?;
    let reads: Vec<(u32, u32)> = a.reads.iter().map(Span::get).collect::<Result<_, _>>()?;
    let stops: Vec<u32> = a.stops.iter().map(|x| x.u32()).collect::<Result<_, _>>()?;
    e.sims.runner(&a.session)?.probe(e, a, Probes { specs, watch, writes, reads, stops })
}

fn sim_checkpoint(e: &Engine, args: &Value) -> Result<Value, String> {
    let a: CheckpointArgs = parse(args)?;
    e.sims.runner(&a.session)?.checkpoint(e, a)
}

fn sim_restore(e: &Engine, args: &Value) -> Result<Value, String> {
    let a: CheckpointArgs = parse(args)?;
    e.sims.runner(&a.session)?.restore(e, a)
}

fn sim_read(e: &Engine, args: &Value) -> Result<Value, String> {
    let a: ReadArgs = parse(args)?;
    let mut values = Vec::new();
    for r in &a.values {
        let size = r.size.unwrap_or(1);
        if ![1, 2, 4].contains(&size) {
            return Err("size: 1, 2 or 4".into());
        }
        values.push((r.address.u32()?, size, r.signed, r.scale.unwrap_or(1.0), r.offset.unwrap_or(0.0)));
    }
    let dump = match &a.dump {
        Some(d) if d.size > MAX_DUMP => return Err(format!("dump size: at most {MAX_DUMP}")),
        Some(d) => Some((d.address.u32()?, d.size)),
        None => None,
    };
    e.sims.runner(&a.session)?.read(e, a, values, dump)
}

/// An answer's data decoded where Patina knows it.
fn decoded(data: &[u8], v: &mut Value) {
    match data {
        [0x41, 0x01, rest @ ..] => v["monitors"] = json!(MonitorStatus::from_pid01(rest)),
        [0x7f, svc, nrc, ..] => v["negative"] = json!({ "service": hex(u32::from(*svc)), "code": hex(u32::from(*nrc)) }),
        _ => {}
    }
}

fn sim_obd(e: &Engine, args: &Value) -> Result<Value, String> {
    let a: ObdArgs = parse(args)?;
    let req = bytes(&a.request)?;
    let timeout = a.timeout_ms.unwrap_or(1000.0).clamp(10.0, 10_000.0);
    e.sims.runner(&a.session)?.obd(e, a, req, timeout)
}

/// A module as the diagnostic tools name it ("7E0".."7E7" or "7E8".."7EF", "7DF" all) as the
/// CAN identifier a request goes to.
fn can_request_id(m: &str) -> Result<u16, String> {
    if m.trim().trim_start_matches("0x").eq_ignore_ascii_case("7df") {
        return Ok(patina_obd::OBD_FUNCTIONAL as u16);
    }
    patina_obd::Module::parse(m)
        .filter(|x| x.addressing() == patina_obd::Addressing::Standard)
        .map(|x| x.request_id() as u16)
        .ok_or_else(|| format!("module '{m}': 7E0-7E7 or 7E8-7EF (7DF: all)"))
}

/// A J1850 node as the diagnostic tools name it ("J1850-10").
fn j1850_node(m: &str) -> Result<u8, String> {
    patina_obd::Module::parse(m)
        .filter(|x| x.addressing() == patina_obd::Addressing::J1850)
        .map(patina_obd::Module::address)
        .ok_or_else(|| format!("module '{m}': a J1850 node such as J1850-10"))
}

fn sim_send(e: &Engine, args: &Value) -> Result<Value, String> {
    let a: SendArgs = parse(args)?;
    let wait = a.timeout_ms.unwrap_or(0.0).clamp(0.0, 60_000.0);
    let data = bytes(&a.data)?;
    e.sims.runner(&a.session)?.send(e, a, data, wait)
}

fn sim_save_state(e: &Engine, args: &Value) -> Result<Value, String> {
    let a: SaveArgs = parse(args)?;
    e.sims.runner(&a.session)?.save_state(e, a)
}

fn sim_list(e: &Engine, _args: &Value) -> Result<Value, String> {
    let mut all = VehicleRunner.list(e)?;
    all.extend(BoardRunner.list(e)?);
    all.sort_by(|a, b| a["session"].as_str().cmp(&b["session"].as_str()));
    Ok(json!({ "sessions": all }))
}

fn sim_close(e: &Engine, args: &Value) -> Result<Value, String> {
    let a: CloseArgs = parse(args)?;
    e.sims.runner(&a.session)?.close(e, a)
}

/// What a simulation session does, whichever runner it is on: the tools parse and check their
/// arguments, then ask the session's runner ([`Sims::runner`]).
trait SimRunner {
    fn run(&self, e: &Engine, a: RunArgs, every: f64) -> Result<Value, String>;
    fn probe(&self, e: &Engine, a: ProbeArgs, p: Probes) -> Result<Value, String>;
    fn checkpoint(&self, e: &Engine, a: CheckpointArgs) -> Result<Value, String>;
    fn restore(&self, e: &Engine, a: CheckpointArgs) -> Result<Value, String>;
    fn read(&self, e: &Engine, a: ReadArgs, values: Vec<(u32, u8, bool, f64, f64)>, dump: Option<(u32, u32)>) -> Result<Value, String>;
    fn obd(&self, e: &Engine, a: ObdArgs, req: Vec<u8>, timeout: f64) -> Result<Value, String>;
    fn send(&self, e: &Engine, a: SendArgs, data: Vec<u8>, wait: f64) -> Result<Value, String>;
    fn save_state(&self, e: &Engine, a: SaveArgs) -> Result<Value, String>;
    fn close(&self, e: &Engine, a: CloseArgs) -> Result<Value, String>;
    fn list(&self, e: &Engine) -> Result<Vec<Value>, String>;
}

/// Sessions on the board runner ([`sim_board`]): a CPU32 rig, a controller named by hand, or
/// the chip alone, each on its own thread.
struct BoardRunner;

/// Sessions on the vehicle runner: an SH7058 image in its vehicle ([`Session`]), all on one
/// thread.
struct VehicleRunner;

/// What `sim_probe` adds, checked: RAM values to watch, the ranges whose writes and reads are
/// traced, and where the CPU stops.
struct Probes {
    specs: Vec<sim_board::WatchSpec>,
    watch: Vec<(u32, u8)>,
    writes: Vec<(u32, u32)>,
    reads: Vec<(u32, u32)>,
    stops: Vec<u32>,
}

/// `sim_run`'s arguments.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RunArgs {
    session: String,
    duration_ms: f64,
    every_ms: Option<f64>,
    set: Option<Value>,
    schedule: Option<Value>,
    until: Option<Until>,
}

/// A RAM value `sim_probe` watches.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProbeWatch {
    address: Addr,
    size: Option<u8>,
    #[serde(default)]
    signed: bool,
    scale: Option<f64>,
    offset: Option<f64>,
    name: Option<String>,
    unit: Option<String>,
}

/// `sim_probe`'s arguments.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProbeArgs {
    session: String,
    #[serde(default)]
    clear: bool,
    #[serde(default)]
    watch: Vec<ProbeWatch>,
    engine: Option<Vec<String>>,
    burns: Option<String>,
    #[serde(default)]
    writes: Vec<Span>,
    #[serde(default)]
    reads: Vec<Span>,
    #[serde(default)]
    stops: Vec<Addr>,
    records: Option<bool>,
    pins: Option<bool>,
}

/// `sim_checkpoint`'s and `sim_restore`'s arguments.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckpointArgs {
    session: String,
    checkpoint: String,
}

/// A RAM value `sim_read` reads.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadValue {
    address: Addr,
    size: Option<u8>,
    #[serde(default)]
    signed: bool,
    scale: Option<f64>,
    offset: Option<f64>,
}

/// Bytes `sim_read` dumps.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadDump {
    address: Addr,
    size: u32,
}

/// `sim_read`'s arguments.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadArgs {
    session: String,
    #[serde(default)]
    values: Vec<ReadValue>,
    dump: Option<ReadDump>,
    #[serde(default)]
    faults: bool,
    #[serde(default)]
    named: bool,
    #[serde(default)]
    pins: bool,
    #[serde(default)]
    can: bool,
    #[serde(default)]
    cylinders: bool,
    watched_since_ms: Option<f64>,
    #[serde(default)]
    registers: bool,
    #[serde(default)]
    mailboxes: bool,
    #[serde(default)]
    interrupts: bool,
}

/// `sim_obd`'s arguments.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ObdArgs {
    session: String,
    request: String,
    module: Option<String>,
    timeout_ms: Option<f64>,
}

/// `sim_send`'s arguments.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SendArgs {
    session: String,
    id: Option<Addr>,
    data: String,
    timeout_ms: Option<f64>,
    answer_id: Option<Addr>,
}

/// `sim_save_state`'s arguments.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveArgs {
    session: String,
    state: Option<String>,
}

/// `sim_close`'s arguments.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CloseArgs {
    session: String,
}

impl SimRunner for BoardRunner {
    fn run(&self, e: &Engine, a: RunArgs, every: f64) -> Result<Value, String> {
        let plan = a.schedule.as_ref().map(board_schedule).transpose()?.unwrap_or_default();
        let set = a.set.as_ref().map(parse).transpose()?;
        let mut v = sim_board::run(e, &a.session, a.duration_ms, every, set, plan, a.until.clone())?;
        v["session"] = json!(a.session);
        Ok(v)
    }

    fn probe(&self, e: &Engine, a: ProbeArgs, p: Probes) -> Result<Value, String> {
        let Probes { specs, writes, reads, stops, .. } = p;
        if !stops.is_empty() || a.records.is_some() || a.pins.is_some() {
            return Err("stops, records and pins are the vehicle session's probes; on this board session read pins with sim_read (pins: true), and writes are kept with their pc".into());
        }
        sim_board::probe(e, &a.session, sim_board::ProbeArgs { watch: specs, engine: a.engine, burns: a.burns, writes, reads, clear: a.clear })
    }

    fn checkpoint(&self, e: &Engine, a: CheckpointArgs) -> Result<Value, String> {
        sim_board::checkpoint(e, &a.session, &a.checkpoint)
    }

    fn restore(&self, e: &Engine, a: CheckpointArgs) -> Result<Value, String> {
        sim_board::restore(e, &a.session, &a.checkpoint)
    }

    fn read(&self, e: &Engine, a: ReadArgs, values: Vec<(u32, u8, bool, f64, f64)>, dump: Option<(u32, u32)>) -> Result<Value, String> {
        if a.faults {
            return Err(
                "faults: the vehicle session's (from the software definition's [sim.software.faults]); read the records' addresses with values here".into()
            );
        }
        let at = |a: u32| Addr::Num(u64::from(a));
        let mut memory: Vec<sim_board::MemRead> = values
            .iter()
            .map(|&(a, n, signed, scale, offset)| sim_board::MemRead {
                address: at(a),
                size: Some(n),
                signed,
                scale: Some(scale),
                offset: Some(offset),
                length: None,
            })
            .collect();
        if let Some((from, len)) = dump {
            memory.push(sim_board::MemRead { address: at(from), size: None, signed: false, scale: None, offset: None, length: Some(len) });
        }
        let q = sim_board::ReadArgs {
            memory,
            named: a.named,
            watched_since_ms: a.watched_since_ms,
            pins: a.pins,
            can: a.can,
            cylinders: a.cylinders,
            registers: a.registers,
            mailboxes: a.mailboxes,
            interrupts: a.interrupts,
            ..Default::default()
        };
        let mut v = sim_board::read(e, &a.session, q)?;
        // In the vehicle session's shape: values, and a dump as hex lines.
        let memory = v.as_object_mut().and_then(|o| o.remove("memory")).unwrap_or_default();
        let (dumped, read): (Vec<Value>, Vec<Value>) = memory.as_array().cloned().unwrap_or_default().into_iter().partition(|m| m.get("bytes").is_some());
        // raw as the vehicle session gives it: the bits, in hex.
        let read: Vec<Value> = read
            .into_iter()
            .map(|mut m| {
                let bits = m["size"].as_u64().map_or(32, |n| 8 * n as u32);
                if let Some(r) = m["raw"].as_f64() {
                    m["raw"] = json!(hex(((r as i64) & ((1i64 << bits) - 1)) as u32));
                }
                m
            })
            .collect();
        v["values"] = json!(read);
        if let (Some(d), Some((from, _))) = (dumped.first(), dump) {
            let hexes = d["bytes"].as_str().unwrap_or_default().as_bytes().chunks(32).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>();
            v["dump"] = json!(
                hexes
                    .iter()
                    .enumerate()
                    .map(|(k, h)| format!(
                        "{:08x}: {}",
                        from as usize + 16 * k,
                        h.as_bytes().chunks(2).map(|b| String::from_utf8_lossy(b).into_owned()).collect::<Vec<_>>().join(" ")
                    ))
                    .collect::<Vec<_>>()
            );
        }
        Ok(v)
    }

    fn obd(&self, e: &Engine, a: ObdArgs, req: Vec<u8>, timeout: f64) -> Result<Value, String> {
        // J1850 VPW: functional `68 6A F1` to every node, or physical `6C <node> F1`.
        let frame: Vec<u8> = match a.module.as_deref().map(j1850_node).transpose()? {
            None => patina_obd::J1850_FUNCTIONAL.into_iter().chain(req).collect(),
            Some(n) => [0x6c, n, 0xf1].into_iter().chain(req).collect(),
        };
        let r = sim_board::obd(e, &a.session, frame, timeout)?;
        let answers: Vec<Value> = r["answers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|f| {
                let b = bytes(f).unwrap_or_default();
                let mut v =
                    json!({ "from": b.get(2).map(|x| format!("J1850-{x:02X}")), "frame": f, "data": patina_core::hex::spaced(b.get(3..).unwrap_or_default()) });
                decoded(b.get(3..).unwrap_or_default(), &mut v);
                v
            })
            .collect();
        Ok(json!({ "session": a.session, "ms": r["status"]["ms"], "network": "j1850", "answers": answers }))
    }

    fn send(&self, e: &Engine, a: SendArgs, data: Vec<u8>, wait: f64) -> Result<Value, String> {
        if a.id.is_some() || a.answer_id.is_some() {
            return Err("id / answer_id: CAN; this board talks J1850 (data is the whole frame, header first)".into());
        }
        let r = sim_board::obd(e, &a.session, data, wait.max(1.0))?;
        Ok(json!({ "session": a.session, "ms": r["status"]["ms"], "network": "j1850", "answers": r["answers"] }))
    }

    fn save_state(&self, e: &Engine, a: SaveArgs) -> Result<Value, String> {
        let dir = a.state.as_deref().map(|s| crate::discover::state_folder(e.state_dir(), s)).transpose()?;
        let mut v = sim_board::save_state(e, &a.session, dir)?;
        v["session"] = json!(a.session);
        Ok(v)
    }

    fn close(&self, e: &Engine, a: CloseArgs) -> Result<Value, String> {
        sim_board::close(e, &a.session)?;
        Ok(json!({ "closed": a.session }))
    }

    fn list(&self, e: &Engine) -> Result<Vec<Value>, String> {
        Ok(sim_board::list(e))
    }
}

impl SimRunner for VehicleRunner {
    fn run(&self, e: &Engine, a: RunArgs, every: f64) -> Result<Value, String> {
        let set: Set = match &a.set {
            None => Set::default(),
            Some(v) => {
                if let Some(k) = v.as_object().and_then(|o| o.keys().find(|k| !VEHICLE_SET.contains(&k.as_str()))) {
                    return Err(format!(
                        "set.{k}: not on a vehicle session (an SH7058 image in its vehicle), which takes {}; the board runner (open with controller named) takes it",
                        VEHICLE_SET.join(", ")
                    ));
                }
                parse(v)?
            }
        };
        let p: Plan = a.schedule.as_ref().map(parse).transpose()?.unwrap_or_default();
        let set_range = set.selector.as_deref().map(range).transpose()?;
        let mut schedule = Schedule {
            pedal: p.pedal.clone(),
            brake: p.brake.clone(),
            range: p.selector.iter().map(|(t, r)| range(r).map(|r| (*t, r))).collect::<Result<_, _>>()?,
            grade: p.grade.clone(),
            speed_kmh: p.speed_kmh.clone(),
            coolant_c: p.coolant_c.clone(),
            intake_c: p.intake_c.clone(),
            evap_leak_mm2: p.evap_leak_mm2.clone(),
            pins: Vec::new(),
        };
        for h in &p.pins {
            schedule.pins.push((h.at_ms.unwrap_or(0.0), h.register.u32()?, h.mask.u16()?, h.level.u16()?));
        }
        let mut pins = Vec::new();
        for h in &set.pins {
            pins.push((h.register.u32()?, h.mask.u16()?, h.level.u16()?));
        }
        let mut holds = Vec::new();
        for h in &set.hold {
            holds.push((h.address.u32()?, h.mask.as_ref().map_or(Ok(0xff), Addr::u8)?, h.value.u8()?));
        }
        let until = a.until;
        e.sims.on_vehicles(move |b| {
            let o = b.get(&a.session)?;
            let i = &mut o.session.inputs;
            if let Some(v) = set.pedal {
                i.pedal = v.clamp(0.0, 1.0);
            }
            if let Some(v) = set.brake {
                i.brake = v.clamp(0.0, 1.0);
            }
            if let Some(r) = set_range {
                i.range = r;
            }
            if let Some(v) = set.grade {
                i.grade = v;
            }
            if let Some(v) = set.speed_kmh {
                i.speed_kmh = (v >= 0.0).then_some(v);
            }
            if let Some(v) = set.coolant_c {
                i.coolant_c = v;
            }
            if let Some(v) = set.intake_c {
                i.intake_c = v;
            }
            if let Some(v) = set.evap_leak_mm2 {
                i.evap_leak_mm2 = Some(v.max(0.0));
            }
            match (set.start, set.starter) {
                (Some(true), _) => o.session.start(),
                (_, Some(true)) => o.session.hold_starter(),
                (Some(false), _) | (_, Some(false)) => o.session.stop_cranking(),
                _ => {}
            }
            for (dr, bits, levels) in pins {
                o.session.hold_pins(dr, bits, levels);
            }
            for (at, mask, value) in holds {
                o.session.sim.machine.pin_byte(at, mask, value);
            }
            if a.duration_ms == 0.0 {
                return Ok(json!({ "session": a.session, "ms": o.session.ms(), "lines": [] }));
            }
            let extras = !o.probes.engine.is_empty() || o.probes.burns_on();
            if until.is_none() && !extras {
                let lines = o.session.run(a.duration_ms, every, &schedule)?;
                let lines: Vec<Value> = lines.iter().map(|l| shown_line(l, &o.probes)).collect();
                return Ok(json!({ "session": a.session, "ms": o.session.ms(), "lines": lines }));
            }
            // A line at a time: its engine truth and burns read at its end, until checked.
            o.probes.after = sim_board::last_firing(o.session.sim.engine.as_ref());
            let first = until.as_ref().map(|u| u.value(&o.session, None)).transpose()?;
            let (mut lines, mut done, mut met) = (Vec::new(), 0.0, None);
            while done < a.duration_ms - 1e-9 {
                let chunk = every.min(a.duration_ms - done);
                let l = o.session.run(chunk, chunk, &shift(&schedule, done))?;
                done += chunk;
                let rpm = l.last().map(|x| x.rpm);
                for x in &l {
                    lines.push(shown_line(x, &o.probes));
                }
                if extras {
                    let (engine, burns) = sim_board::engine_extras(o.session.sim.engine.as_ref(), &mut o.probes);
                    if let Some(last) = lines.last_mut() {
                        if let Some(v) = engine {
                            last["engine"] = v;
                        }
                        if let Some(v) = burns {
                            last["burns"] = v;
                        }
                    }
                }
                if let (Some(u), Some(first)) = (&until, first) {
                    let v = u.value(&o.session, rpm)?;
                    if u.holds(v, first) {
                        met = Some(v);
                        break;
                    }
                }
            }
            Ok(json!({
                "session": a.session,
                "ms": o.session.ms(),
                "ended": if met.is_some() { "until held (checked at each line)" } else { "ran the time asked" },
                "until_value": met.flatten(),
                "lines": lines,
            }))
        })
    }

    fn probe(&self, e: &Engine, a: ProbeArgs, p: Probes) -> Result<Value, String> {
        let Probes { specs, watch, writes, reads, stops } = p;
        e.sims.on_vehicles(move |b| {
            let o = b.get(&a.session)?;
            if a.clear {
                o.probes = sim_board::LineProbes { after: o.probes.after, ..Default::default() };
            }
            o.probes.watch.extend(specs);
            if let Some(q) = a.engine {
                o.probes.engine = q;
            }
            if let Some(b) = a.burns {
                o.probes.burns = b;
            }
            let (engine, burns) = (o.probes.engine.clone(), o.probes.burns.clone());
            let s = &mut o.session;
            if a.clear {
                s.probes.watch.clear();
                s.unwatch();
                s.sim.machine.stop_at.clear();
            }
            s.probes.watch.extend(watch);
            for (at, n) in writes {
                for x in at..at.wrapping_add(n) {
                    s.watch_writes(x);
                }
            }
            for (at, n) in reads {
                for x in at..at.wrapping_add(n) {
                    s.watch_reads(x);
                }
            }
            for pc in stops {
                s.stop_at(pc);
            }
            if let Some(r) = a.records {
                if r && s.rig.faults.is_none() {
                    return Err("records: the software definition names no fault records (its [sim.software.faults])".into());
                }
                s.probes.records = r;
            }
            if let Some(p) = a.pins {
                s.probes.pins = p;
            }
            let (writes, reads, stops) = s.traced();
            Ok(json!({
                "watch": s.probes.watch.iter().map(|(a, n)| json!({ "address": hex(*a), "size": n })).collect::<Vec<_>>(),
                "writes": spans(&writes),
                "reads": spans(&reads),
                "stops": stops.iter().map(|a| hex(*a)).collect::<Vec<_>>(),
                "records": s.probes.records,
                "pins": s.probes.pins,
                "engine": engine,
                "burns": if burns.is_empty() { "none".to_string() } else { burns },
            }))
        })
    }

    fn checkpoint(&self, e: &Engine, a: CheckpointArgs) -> Result<Value, String> {
        e.sims.on_vehicles(move |b| {
            let o = b.get(&a.session)?;
            let copy = o.session.fork()?;
            let ms = copy.ms();
            o.checkpoints.insert(a.checkpoint.clone(), copy);
            Ok(json!({ "session": a.session, "checkpoint": a.checkpoint, "ms": ms, "checkpoints": o.checkpoints.keys().collect::<Vec<_>>() }))
        })
    }

    fn restore(&self, e: &Engine, a: CheckpointArgs) -> Result<Value, String> {
        e.sims.on_vehicles(move |b| {
            let o = b.get(&a.session)?;
            let c = o
                .checkpoints
                .get(&a.checkpoint)
                .ok_or_else(|| format!("no checkpoint '{}' (kept: {})", a.checkpoint, o.checkpoints.keys().cloned().collect::<Vec<_>>().join(", ")))?;
            o.session = c.fork()?;
            Ok(json!({ "session": a.session, "restored": a.checkpoint, "ms": o.session.ms() }))
        })
    }

    fn read(&self, e: &Engine, a: ReadArgs, values: Vec<(u32, u8, bool, f64, f64)>, dump: Option<(u32, u32)>) -> Result<Value, String> {
        if a.pins || a.can || a.cylinders || a.watched_since_ms.is_some() {
            return Err("pins, can, cylinders and watched_since_ms are the board runner's; on a vehicle session they come on sim_run's lines (sim_probe: pins, writes, reads)".into());
        }
        e.sims.on_vehicles(move |b| {
            let s = &b.get(&a.session)?.session;
            let mut out = json!({ "session": a.session, "ms": s.ms() });
            out["values"] = json!(
                values
                    .iter()
                    .map(|&(addr, n, signed, scale, offset)| {
                        let raw = s.peek(addr, n);
                        let bits = 8 * u32::from(n);
                        let v = if signed && raw >> (bits - 1) & 1 == 1 { f64::from(raw) - 2f64.powi(bits as i32) } else { f64::from(raw) };
                        json!({ "address": hex(addr), "size": n, "raw": hex(raw), "value": v * scale + offset })
                    })
                    .collect::<Vec<_>>()
            );
            if let Some((from, len)) = dump {
                let d = s.dump(from, len);
                out["dump"] = json!(
                    d.chunks(16).enumerate().map(|(k, c)| format!("{:08x}: {}", from as usize + 16 * k, patina_core::hex::spaced(c))).collect::<Vec<_>>()
                );
            }
            if a.faults {
                out["faults"] =
                    json!(s.faults().iter().map(|f| json!({ "record": f.record, "code": f.code, "value": format!("{:06x}", f.to) })).collect::<Vec<_>>());
            }
            if (a.registers || a.mailboxes || a.interrupts)
                && let Some(o) = sim_board::inside_sh(&s.sim, a.registers, a.mailboxes, a.interrupts).as_object()
            {
                for (k, x) in o {
                    out[k] = x.clone();
                }
            }
            if a.named {
                let peek = |x: u32| s.sim.machine.peek(x, 1).map(|v| v as u8);
                out["named"] = json!(
                    s.rig.ram.iter().map(|r| json!({ "name": r.name, "address": hex(r.address), "value": r.read(peek), "unit": r.unit })).collect::<Vec<_>>()
                );
            }
            Ok(out)
        })
    }

    fn obd(&self, e: &Engine, a: ObdArgs, req: Vec<u8>, timeout: f64) -> Result<Value, String> {
        let to = a.module.as_deref().map(can_request_id).transpose()?.unwrap_or(patina_obd::OBD_FUNCTIONAL as u16);
        e.sims.on_vehicles(move |b| {
            let s = &mut b.get(&a.session)?.session;
            let answers = s.obd(to, &req, timeout)?;
            let shown: Vec<Value> = answers
                .iter()
                .map(|(id, data)| {
                    let mut v = json!({ "from": hex(u32::from(*id)), "data": patina_core::hex::spaced(data) });
                    if let [0x43 | 0x47 | 0x4a, ..] = data.as_slice() {
                        v["codes"] = json!(codes_of(data));
                    }
                    decoded(data, &mut v);
                    v
                })
                .collect();
            Ok(json!({ "session": a.session, "ms": s.ms(), "network": "can", "answers": shown }))
        })
    }

    fn send(&self, e: &Engine, a: SendArgs, data: Vec<u8>, wait: f64) -> Result<Value, String> {
        let id = a.id.as_ref().map(Addr::u16).transpose()?.unwrap_or(0x7e0);
        if data.len() > 8 {
            return Err("data: at most 8 bytes".into());
        }
        let frame = data;
        let answer = a.answer_id.as_ref().map(Addr::u16).transpose()?;
        e.sims.on_vehicles(move |b| {
            let s = &mut b.get(&a.session)?.session;
            let accepts = |x: u16| match answer {
                Some(want) => x == want,
                None if id == 0x7df => (0x7e8..=0x7ef).contains(&x),
                None => x == id.wrapping_add(8),
            };
            let heard = s.exchange(id, &frame, wait, accepts)?;
            let shown =
                |f: &(f64, u16, Vec<u8>)| json!({ "ms": (f.0 * 1000.0).round() / 1000.0, "id": format!("{:#05x}", f.1), "data": patina_core::hex::compact(&f.2) });
            let answers: Vec<Value> = heard.iter().filter(|f| accepts(f.1)).map(shown).collect();
            let mut others: BTreeMap<String, u64> = BTreeMap::new();
            for f in heard.iter().filter(|f| !accepts(f.1)) {
                *others.entry(format!("{:#05x}", f.1)).or_default() += 1;
            }
            Ok(json!({ "session": a.session, "ms": s.ms(), "network": "can", "answers": answers, "other_frames": others }))
        })
    }

    fn save_state(&self, e: &Engine, a: SaveArgs) -> Result<Value, String> {
        let root = e.state_dir().to_path_buf();
        e.sims.on_vehicles(move |b| {
            let o = b.get(&a.session)?;
            let dir = match a.state.as_deref() {
                Some(s) => crate::discover::state_folder(&root, s)?,
                None => o.state_dir.clone().ok_or("the session keeps no state (opened with state \"none\"): give state")?,
            };
            let off = o.session.key_off(60_000.0)?;
            o.session.state().save(&dir)?;
            Ok(json!({
                "session": a.session,
                "saved": dir.display().to_string(),
                "powered_down_ms": off,
                "note": if off.is_some() { "Key off, after-run finished, board powered down: the next drive starts from this state." } else { "Key off, but the board was still powered after 60 s: the state is the RAM as it stood." },
            }))
        })
    }

    fn close(&self, e: &Engine, a: CloseArgs) -> Result<Value, String> {
        e.sims.on_vehicles(move |b| {
            b.get(&a.session)?;
            b.sessions.remove(&a.session);
            Ok(json!({ "closed": a.session }))
        })
    }

    fn list(&self, e: &Engine) -> Result<Vec<Value>, String> {
        e.sims.on_vehicles(|b| {
        Ok(b.sessions
            .iter()
            .map(|(name, o)| json!({ "session": name, "image": o.image, "vehicle": o.vehicle, "controller": o.session.rig.controller, "runner": "vehicle", "ms": o.session.ms(), "checkpoints": o.checkpoints.iter().map(|(c, s)| json!({ "name": c, "ms": s.ms() })).collect::<Vec<_>>() }))
            .collect::<Vec<_>>())
    })
    }
}

// ---------------------------------------------------------------- catalogue

fn session_schema() -> Value {
    json!({ "type": "string", "description": "The session's name, from sim_open." })
}

fn series(what: &str) -> Value {
    json!({ "type": "array", "description": format!("{what}: [[ms from the run's start, value], ...], each from its time on."), "items": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2 } })
}

fn schema_open() -> Value {
    obj(
        json!({
            "image": image_schema(),
            "session": { "type": "string", "description": "A name for the session (default s1, s2, ...)." },
            "controller": { "type": "string", "description": "A controller definition's id to run the image on instead of the one its software signature picks, or \"bare\" (the chip alone: an image no definition describes yet). Either opens the board runner." },
            "vehicle": { "type": "string", "description": "The vehicle definition around the controller (its buses, transmission and modules), or \"none\" for the controller alone. Default: the one vehicle definition that runs this controller." },
            "state": { "type": "string", "description": "The ECM's saved state to start from: a name (ecus/<name> in the project's .patina folder), a folder, or \"none\" (a fresh unit). Default: ecus/<image file name> there. Only read here; sim_save_state writes it." },
            "fresh": { "type": "string", "enum": ["battery", "unit"], "description": "Start the state over: as after a battery disconnect (RAM lost) or as a new unit (EEPROM too)." },
            "gear_report": { "type": "string", "description": "How the vehicle's transmission reports gears: \"true\" or \"virtual:N\" (default: its definition's)." },
            "start": { "type": "boolean", "description": "Start the engine after boot: key on for 2 s, then the starter turns until the engine runs (at most 4 s). Default: true on the vehicle runner, false on the board runner. false: key on, engine stopped, as for protocol work or reprogramming." },
        }),
        &["image"],
    )
}

fn schema_run() -> Value {
    let num = |d: &str| json!({ "type": "number", "description": d });
    obj(
        json!({
            "session": session_schema(),
            "duration_ms": { "type": "number", "description": format!("Emulated ms to run (at most {MAX_RUN_MS}; 0: only set the inputs).") },
            "every_ms": { "type": "number", "description": "A line every this many emulated ms (default duration_ms / 20, at least 100)." },
            "set": {
                "type": "object",
                "description": "Inputs set before the run, held until changed. A vehicle session takes start, starter, pedal, brake, selector, grade, speed_kmh, coolant_c, intake_c, evap_leak_mm2, pins and hold; the board runner all but speed_kmh and evap_leak_mm2.",
                "properties": {
                    "speed_kmh": num("Hold this road speed with the pedal (a simple driver; vehicle sessions); negative: hand the pedal back."),
                    "key": { "type": "boolean", "description": "Ignition key on or off (board runner; on a vehicle session the key stays on: sim_save_state turns it off)." },
                    "start": { "type": "boolean", "description": "Crank until the engine runs (above 500 rpm, after at least 0.3 s) or 4 s pass, as at the key: the first start or a restart after a stall; false stops cranking." },
                    "starter": { "type": "boolean", "description": "Hold the starter on, or let it go." },
                    "pedal": num("Accelerator pedal 0-1."),
                    "throttle": num("Throttle plate 0-1 (a cable throttle follows the pedal too)."),
                    "load_nm": num("Load on the crank, N·m."),
                    "hold_rpm": num("Turn the engine at this speed whatever it does (a motoring dyno); 0 lets it run free."),
                    "coolant_c": num("Coolant temperature, °C."),
                    "intake_c": num("Intake air temperature, °C."),
                    "evap_leak_mm2": num("A leak in the EVAP system (the fuel tank's vapour space), mm² (vehicle sessions): about 0.8 is a 1 mm hole, several a loose cap."),
                    "fuel_c": num("Fuel temperature, °C."),
                    "battery_v": num("Battery voltage with the engine charging, V."),
                    "baro_kpa": num("Barometric pressure, kPa."),
                    "selector": { "type": "string", "description": "The selector: P R N D (or, for a transmission the controller shifts, the positions its status lists, e.g. 3 2 1)." },
                    "brake": num("Service brake 0-1."),
                    "grade": num("Road grade, rise over run (negative downhill)."),
                    "analog": {
                        "type": "array",
                        "description": "Analog inputs set by hand (each replaces the engine's sensor on that input until released).",
                        "items": { "type": "object", "properties": {
                            "channel": { "type": "integer" },
                            "position": { "type": "integer", "description": "Behind the board's analog multiplexer, at this position." },
                            "value": { "type": "integer", "description": "10-bit reading 0-1023." },
                            "volts": { "type": "number", "description": "Or volts, 0-5." },
                            "release": { "type": "boolean", "description": "Give the input back to the engine's sensor." },
                        }, "required": ["channel"], "additionalProperties": false },
                    },
                    "pins": {
                        "type": "array",
                        "description": "Input pins driven: a port data register (SH7058) or an I/O chip's byte register (CPU32 boards), the pins (mask) and their levels.",
                        "items": { "type": "object", "properties": { "register": addr_schema("Register"), "mask": addr_schema("Pins"), "level": addr_schema("Levels") }, "required": ["register", "mask", "level"], "additionalProperties": false },
                    },
                    "frequency": {
                        "type": "array",
                        "description": "A board's named frequency inputs (CPU32 boards: air flow, speed sensors), Hz.",
                        "items": { "type": "object", "properties": { "name": { "type": "string" }, "hz": { "type": "number" } }, "required": ["name", "hz"], "additionalProperties": false },
                    },
                    "hold": {
                        "type": "array",
                        "description": "RAM bytes held at a value for this session (mask: the bits held, default 0xff). A state override, never a change to the image; replace it with the device it stands in for once known.",
                        "items": { "type": "object", "properties": { "address": addr_schema("RAM byte"), "value": addr_schema("Value"), "mask": addr_schema("Bits held") }, "required": ["address", "value"], "additionalProperties": false },
                    },
                    "connect": {
                        "type": "array",
                        "description": "Plug a vehicle module's CAN into its bus or pull it.",
                        "items": { "type": "object", "properties": { "node": { "type": "string" }, "on": { "type": "boolean" } }, "required": ["node", "on"], "additionalProperties": false },
                    },
                },
                "additionalProperties": false,
            },
            "until": {
                "type": "object",
                "description": "End the run early when this holds (checked every emulated ms on the board runner, at each line on a vehicle session).",
                "properties": {
                    "address": addr_schema("A RAM address"),
                    "size": { "type": "integer", "enum": [1, 2, 4] },
                    "signed": { "type": "boolean" },
                    "name": { "type": "string", "description": "Instead of address: one of the software's named RAM values, or \"rpm\" (the engine's speed)." },
                    "op": { "type": "string", "enum": ["eq", "ne", "lt", "le", "gt", "ge", "changes"] },
                    "value": { "type": "number", "description": "Compared with (ignored by changes)." },
                },
                "required": ["op", "value"],
                "additionalProperties": false,
            },
            "schedule": {
                "type": "object",
                "description": "Changes during the run, each from its time (ms from the run's start) on.",
                "properties": {
                    "pedal": series("Accelerator 0-1"),
                    "brake": series("Brake 0-1"),
                    "selector": { "type": "array", "description": "Selector: [[ms, \"P\"|\"R\"|\"N\"|\"D\"], ...].", "items": { "type": "array", "minItems": 2, "maxItems": 2 } },
                    "grade": series("Road grade"),
                    "speed_kmh": series("Road speed held by the driver (negative: none)"),
                    "coolant_c": series("Coolant °C"),
                    "intake_c": series("Intake air °C"),
                    "evap_leak_mm2": series("EVAP leak, mm² (vehicle sessions)"),
                    "pins": { "type": "array", "description": "Port input bits held from a time on, as a switch wired to them: data register, bits (mask), their levels.", "items": { "type": "object", "properties": { "at_ms": { "type": "number" }, "register": addr_schema("Port data register"), "mask": addr_schema("Bits"), "level": addr_schema("Levels") }, "required": ["register", "mask", "level"], "additionalProperties": false } },
                },
                "additionalProperties": false,
            },
        }),
        &["session", "duration_ms"],
    )
}

fn schema_probe() -> Value {
    obj(
        json!({
            "session": session_schema(),
            "clear": { "type": "boolean", "description": "Drop the watches, written addresses and stops set so far first." },
            "watch": { "type": "array", "description": "The controller's variables shown on every line (RAM, on-chip or, on CPU32 boards, external chip registers): value = raw x scale + offset.", "items": { "type": "object", "properties": { "address": addr_schema("Address"), "size": { "type": "integer", "enum": [1, 2, 4], "description": "Bytes, big-endian (default 1)." }, "signed": { "type": "boolean" }, "scale": { "type": "number" }, "offset": { "type": "number" }, "name": { "type": "string" }, "unit": { "type": "string" } }, "required": ["address"], "additionalProperties": false } },
            "engine": { "type": "array", "items": { "type": "string", "enum": ENGINE_QUANTITIES }, "description": "The simulated engine's true state shown on every line, by name (replaces the list): beside the controller's own estimates in watch." },
            "burns": { "type": "string", "enum": ["none", "summary", "each"], "description": "The burns of each line's interval: summary (count, misfires, mean lambda and advance), each (also every burn: cylinder, fuel and air mg, the injector pulses that made its fuel in ms, lambda, advance, misfire) or none (default)." },
            "writes": { "type": "array", "description": "Addresses or ranges ({address, size} up to 65536 bytes) whose writes are reported with the instruction (pc) that made each: on a vehicle session's lines, per address and pc with the last value and a count; on a board session kept in time order for sim_read (watched_since_ms).", "items": span_schema() },
            "reads": { "type": "array", "description": "Addresses or ranges whose reads are reported the same way (device registers too, as the code reads them): who reads a flag, a sensor input, a register.", "items": span_schema() },
            "stops": { "type": "array", "description": "Instruction addresses: on each line, the registers the last time each was reached in the interval.", "items": addr_schema("pc") },
            "records": { "type": "boolean", "description": "Show the fault records that changed on each line, with their trouble codes (the software definition's [sim.software.faults])." },
            "pins": { "type": "boolean", "description": "Show the output pins that changed on each line (not injectors and coils): busy ones as a count and share of time high, quiet ones as each change." },
        }),
        &["session"],
    )
}

fn schema_checkpoint() -> Value {
    obj(
        json!({ "session": session_schema(), "checkpoint": { "type": "string", "description": "The checkpoint's name (replaces one of that name)." } }),
        &["session", "checkpoint"],
    )
}

fn schema_restore() -> Value {
    obj(json!({ "session": session_schema(), "checkpoint": { "type": "string" } }), &["session", "checkpoint"])
}

fn schema_read() -> Value {
    obj(
        json!({
            "session": session_schema(),
            "values": { "type": "array", "description": "Memory or on-chip registers to read (big-endian), optionally signed and scaled (value = raw × scale + offset).", "items": { "type": "object", "properties": { "address": addr_schema("Address"), "size": { "type": "integer", "enum": [1, 2, 4] }, "signed": { "type": "boolean" }, "scale": { "type": "number" }, "offset": { "type": "number" } }, "required": ["address"], "additionalProperties": false } },
            "dump": { "type": "object", "description": format!("A block of memory as hex lines (at most {MAX_DUMP} bytes)."), "properties": { "address": addr_schema("Start"), "size": { "type": "integer", "description": "Bytes." } }, "required": ["address", "size"], "additionalProperties": false },
            "faults": { "type": "boolean", "description": "Every fault record not clear, with its trouble code." },
            "named": { "type": "boolean", "description": "The RAM values the software definition names, scaled." },
            "pins": { "type": "boolean", "description": "Board runner: every output pin with its level, changes and last edges." },
            "can": { "type": "boolean", "description": "Board runner: CAN frames sent per id with their period, J1850 frames sent, and each vehicle bus's nodes and traffic." },
            "cylinders": { "type": "boolean", "description": "Board runner: the engine's last two firings of each cylinder (advance, dwell, fuel, air, lambda, work)." },
            "watched_since_ms": { "type": "number", "description": "Board runner: the accesses kept (sim_probe writes and reads, each with its pc, value and time) after this emulated time; without it, all kept (the last 2000)." },
            "registers": { "type": "boolean", "description": "The CPU's registers." },
            "mailboxes": { "type": "boolean", "description": "SH7058: the CAN controllers' mailboxes in use (identifier, send or receive)." },
            "interrupts": { "type": "boolean", "description": "The interrupts taken, per vector." },
        }),
        &["session"],
    )
}

fn schema_obd() -> Value {
    obj(
        json!({
            "session": session_schema(),
            "request": { "type": "string", "description": "The request's bytes in hex, 1 to 7 (a single frame), e.g. \"01 01\" (monitors), \"03\" (stored codes), \"07\" (pending), \"01 0c\" (rpm), \"09 02\" (VIN)." },
            "module": { "type": "string", "description": "The one module to ask, as the diagnostic tools name it: CAN 7E0-7E7 (or its answer id 7E8-7EF), J1850 a node (J1850-10, the engine controller). Default: all modules (CAN 7DF, J1850 functional 68 6A F1)." },
            "timeout_ms": { "type": "number", "description": "Emulated ms to wait (default 1000)." },
        }),
        &["session", "request"],
    )
}

fn schema_send() -> Value {
    obj(
        json!({
            "session": session_schema(),
            "data": { "type": "string", "description": "The frame's bytes, hex: CAN up to 8 (an ISO-TP single frame starts with its length, e.g. \"02 10 85\"); J1850 the whole frame, header first (no CRC)." },
            "id": addr_schema("CAN identifier (default 0x7E0)"),
            "timeout_ms": { "type": "number", "description": "Then run until the controller answers, at most this long, emulated ms (default 0: only send)." },
            "answer_id": addr_schema("CAN: the identifier its answer comes with (default the request's + 8; 0x7E8-0x7EF for 0x7DF)"),
        }),
        &["session", "data"],
    )
}

fn schema_save() -> Value {
    obj(
        json!({ "session": session_schema(), "state": { "type": "string", "description": "Where to save: a name (ecus/<name> in the project's .patina folder) or a folder (default: the state it was opened from)." } }),
        &["session"],
    )
}

fn schema_session_only() -> Value {
    obj(json!({ "session": session_schema() }), &["session"])
}

/// The simulation session tools, in the shape of the engine's catalogue.
pub static SIM_TOOLS: &[Tool] = &[
    Tool {
        name: "sim_open",
        title: "Open a simulation session",
        tier: Tier::Analyze,
        description: "Boot a controller image on its rig (the board, wiring and engine its definition gives) inside its vehicle (the buses, transmission and other modules), from the ECM's saved state, and keep it open for sim_run / sim_probe / sim_obd / sim_checkpoint. Every chip Patina emulates: an SH7058 image the definitions identify runs in its vehicle (runner \"vehicle\": checkpoints are copies of the machine); a CPU32 image (with its J1850 link and the transmission it shifts), a controller named by hand, or controller \"bare\" (the chip alone, for an image no definition describes yet) runs on the board runner (runner \"board\": checkpoints replay the inputs). Emulated time moves only in sim_run, so every session is exactly repeatable. Gives the session's name and, in a vehicle, the fault records set at boot with their trouble codes. A session is for working towards something: reach a moment once, checkpoint it, then probe and try things from there.",
        schema: schema_open,
        run: |e, _, a| sim_open(e, a),
    },
    Tool {
        name: "sim_run",
        title: "Run a simulation session",
        tier: Tier::Analyze,
        description: "Run an open session for a time (or only set inputs, duration_ms 0), as fast as the emulator goes, with the driver's inputs set and scheduled (pedal, brake, selector, road grade, a held road speed, coolant and intake temperatures, port input bits, RAM bytes held, the starter (a restart after a stall); on the board runner also the key, analog inputs, frequency inputs, engine load and the vehicle's modules plugged or pulled), optionally until a RAM value, a named value or the engine speed meets a condition. Gives a line every interval: engine speed, pedal, plate, throttle duty, lambda, advance, air, load, road speed, cam phasers, catalyst oxygen, the transmission's state, and what the probes saw (sim_probe: the controller's own variables scaled and named beside the engine's true state by name — its estimates against the truth through a start, a pedal step, a shift —, the burns of each interval, writers of an address, registers at a pc, output pins, fault records that changed with their codes).",
        schema: schema_run,
        run: |e, _, a| sim_run(e, a),
    },
    Tool {
        name: "sim_probe",
        title: "Set a session's probes",
        tier: Tier::Analyze,
        description: "Choose what each sim_run line shows: the controller's variables to watch (RAM, on-chip or external chip registers, scaled and named: value = raw x scale + offset), the simulated engine's true state by name (speed, manifold pressure, air flow, mixture, a cylinder's air, wall film…) to put beside them, the burns of each interval (summary or each), addresses whose writers (instruction and value) to report, instruction addresses to stop at and show registers, output pin activity, and fault record changes with their trouble codes. Gives the probes now set.",
        schema: schema_probe,
        run: |e, _, a| sim_probe(e, a),
    },
    Tool {
        name: "sim_checkpoint",
        title: "Checkpoint a session",
        tier: Tier::Analyze,
        description: "Keep the session as it is now under a name — on a vehicle session a copy of the whole machine (processor, memory, chip and its devices, the engine, the vehicle's buses and nodes, inputs and probes), on the board runner a point in its input log. sim_restore goes back to it as often as needed: reach a rare moment (a monitor's test minutes into a drive) once, then try each probe or change from there (in seconds from a copy; a board session replays to it). Either way it runs on exactly as the original would.",
        schema: schema_checkpoint,
        run: |e, _, a| sim_checkpoint(e, a),
    },
    Tool {
        name: "sim_restore",
        title: "Restore a checkpoint",
        tier: Tier::Analyze,
        description: "Put a session back to one of its checkpoints (the checkpoint is kept for later restores). What the session did since is dropped.",
        schema: schema_restore,
        run: |e, _, a| sim_restore(e, a),
    },
    Tool {
        name: "sim_read",
        title: "Read a session's memory",
        tier: Tier::Analyze,
        description: "Read an open session now: memory or on-chip register values, a block of memory as hex, every fault record set with its trouble code, and the RAM values its software definition names.",
        schema: schema_read,
        run: |e, _, a| sim_read(e, a),
    },
    Tool {
        name: "sim_obd",
        title: "Ask a session over OBD",
        tier: Tier::Analyze,
        description: "Send an OBD-II / diagnostic request on the simulated vehicle's diagnostic connector, as a scan tool would, and run until the answers are in: CAN for an SH7058 vehicle session (single-frame request; multi-frame answers gathered with flow control), J1850 VPW for a CPU32 board (functional 68 6A F1, or to one node). Decodes monitors (01 01), trouble codes (03 / 07 / 0A) and negative answers. The vehicle runs on meanwhile with its inputs as they are.",
        schema: schema_obd,
        run: |e, _, a| sim_obd(e, a),
    },
    Tool {
        name: "sim_send",
        title: "Send a frame to a simulation",
        tier: Tier::Analyze,
        description: "Put one raw frame, any identifier and bytes, on an open session's diagnostic wire, as a tester would for protocol work that sim_obd does not form (a frame to another identifier, a consecutive or flow-control frame, a boot loader's own frames), and with timeout_ms run until the controller answers. CAN on an SH7058 vehicle session (multi-frame answers get flow control); J1850 on a CPU32 board (the whole frame, header first). Returns the answers with their emulated time and the other frames counted per identifier. Diagnostic requests (a session switch, security access, OBD-II) are sim_obd's. Changes only the simulation.",
        schema: schema_send,
        run: |e, _, a| sim_send(e, a),
    },
    Tool {
        name: "sim_save_state",
        title: "Key off and save a session's state",
        tier: Tier::Draft,
        description: "Turn the key off, let the ECM finish its after-run until it powers down (at most 60 s), and save its EEPROM and RAM as the state the next drive starts from (in ecus/ in the project's .patina folder). Writes only that local state.",
        schema: schema_save,
        run: |e, _, a| sim_save_state(e, a),
    },
    Tool {
        name: "sim_list",
        title: "List simulation sessions",
        tier: Tier::Analyze,
        description: "The open simulation sessions: image, vehicle, controller, emulated time and checkpoints.",
        schema: no_args,
        run: |e, _, a| sim_list(e, a),
    },
    Tool {
        name: "sim_close",
        title: "Close a simulation session",
        tier: Tier::Analyze,
        description: "Close a session and drop its checkpoints (nothing is saved; sim_save_state first to keep the ECM's state).",
        schema: schema_session_only,
        run: |e, _, a| sim_close(e, a),
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_requests_parse_and_bad_ones_say_why() {
        assert_eq!(bytes("01 0d").unwrap(), [1, 0x0d]);
        assert_eq!(bytes("0902").unwrap(), [9, 2]);
        assert!(bytes("1").is_err());
        assert!(bytes("01 zz").is_err());
        assert!(range("D").is_ok() && range("X").is_err());
    }

    #[test]
    fn every_tool_has_an_object_schema_and_a_unique_name() {
        let mut names: Vec<&str> = SIM_TOOLS.iter().map(|t| t.name).collect();
        for t in SIM_TOOLS {
            assert_eq!((t.schema)()["type"], "object", "{}", t.name);
        }
        names.sort();
        names.dedup();
        assert_eq!(names.len(), SIM_TOOLS.len());
    }

    /// The whole loop on the real 9GC4B image (a 9GC4B image in a project's `images/`; skipped without it): open,
    /// probe, run, checkpoint, run on, restore, run the same again — the same lines.
    #[test]
    fn a_session_restored_from_a_checkpoint_runs_the_same_again() {
        let Some(path) = patina_re::rig::find_image(&patina_defs::Library::load_default().unwrap(), "9GC4B") else {
            eprintln!("no image of software 9GC4B in a project's images/: skipped");
            return;
        };
        let lib = patina_defs::Library::load_default().expect("defs");
        let e = Engine::new(lib, patina_vendor::behaviors(&[&patina_nissan::Nissan]), None).expect("engine");
        let open = sim_open(&e, &json!({ "image": path, "session": "t", "state": "none" })).expect("open");
        assert_eq!(open["controller"], "nissan-ecm-vk56de-armada-2011");
        sim_probe(&e, &json!({ "session": "t", "watch": [{ "address": "0xffff111e", "size": 2 }], "records": true })).expect("probe");
        sim_run(&e, &json!({ "session": "t", "duration_ms": 3000, "every_ms": 3000 })).expect("boot");
        sim_checkpoint(&e, &json!({ "session": "t", "checkpoint": "idle" })).expect("checkpoint");
        let drive =
            json!({ "session": "t", "duration_ms": 2000, "every_ms": 1000, "set": { "selector": "D" }, "schedule": { "pedal": [[0, 0.0], [500, 0.2]] } });
        let first = sim_run(&e, &drive).expect("drive");
        sim_restore(&e, &json!({ "session": "t", "checkpoint": "idle" })).expect("restore");
        let again = sim_run(&e, &drive).expect("drive again");
        assert_eq!(first["lines"], again["lines"]);
        let codes = sim_obd(&e, &json!({ "session": "t", "request": "03" })).expect("obd");
        assert!(codes["answers"].as_array().is_some_and(|a| a.iter().any(|x| x["from"] == "0x7e8")), "{codes}");
        let list = sim_list(&e, &json!({})).expect("list");
        assert_eq!(list["sessions"][0]["checkpoints"][0]["name"], "idle");
        sim_close(&e, &json!({ "session": "t" })).expect("close");
    }

    #[test]
    fn the_catalogue_lists_them_with_their_hints() {
        let listed = crate::tools::list();
        for t in SIM_TOOLS {
            let entry = listed.iter().find(|x| x["name"] == t.name).unwrap_or_else(|| panic!("{} not listed", t.name));
            assert_eq!(entry["annotations"]["destructiveHint"], false);
        }
    }

    #[test]
    fn a_missing_session_is_named_in_the_error() {
        let sims = Sims::default();
        let Err(e) = sims.runner("nope") else { panic!("a runner for a session never opened") };
        assert!(e.contains("no simulation session 'nope' (none open"), "{e}");
        // Asking the vehicle runner starts its thread; it still has none.
        assert!(sims.on_vehicles(|b| b.get("nope").map(|_| ())).unwrap_err().contains("'nope'"));
        assert_eq!(sims.name_for(None).unwrap(), "s1");
    }
}
