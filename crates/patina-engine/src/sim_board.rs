//! The board runner behind the simulation sessions (`sim_session`) for images the vehicle
//! session (`patina_virtual::session`, SH7058 rigs in their vehicle, checkpointed by copying
//! the machine) does not run: a CPU32 rig (its J1850 link, its drivetrain), a controller
//! named by hand, or the chip alone (`"bare"`).
//!
//! Emulated time advances only when asked, never with the wall clock, so a run is exactly
//! repeatable. The rig's `cpu` picks the emulator: the SH7058's (`patina-re`'s [`Sim`]) or
//! the CPU32 family's ([`Rig32`]); neither is `Send`, so each session's emulator lives on a
//! thread of its own and takes requests over a channel.
//!
//! A checkpoint is a point in the session's log of inputs: restoring one starts the image
//! again from the same start and replays the inputs up to that point, each run for exactly
//! the cycles it ran. The emulators are deterministic, so the replay arrives at the same
//! state, at the cost of emulating it again.
//!
//! Nothing here names a controller, an engine or a vendor: what a board has comes from its
//! definition (`[sim]`).

use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, Sender, channel},
    },
    thread::{self, JoinHandle},
    time::Instant,
};

use patina_re::{
    Image,
    plant::engine::{Controls, Engine as Motor, Firing, Sensor},
    rig::{self, EcuState, Rig},
    sh::emu::Access,
    sh::sh7058::board::{Board, CPU_HZ, Sim},
};
use patina_sim::Range;
use patina_virtual::vehicle::{self, Bus, Drive};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::Engine;
use crate::args::{Addr, hex, image_bytes, round};
use crate::lock;
use patina_re::board::{self, driven};

/// The emulator runs in slices this long, checking `until` and collecting what the firmware
/// did after each (emulated ms).
const SLICE_MS: f64 = 1.0;
/// When a start lets the starter go: the same driver as a vehicle session's.
use patina_virtual::session::{CAUGHT_RPM, CRANK_MAX_MS, CRANK_MIN_MS};
/// Watched writes kept per session (the oldest dropped first).
const WATCH_KEPT: usize = 2000;
/// Most bytes one `sim_read` returns as raw memory.
const MAX_READ: u32 = 65_536;

// ---------------------------------------------------------------- arguments

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StartArgs {
    pub image: String,
    /// A controller definition's id, or "bare" (the chip alone). Default: the
    /// controller whose software signature the image holds.
    pub controller: Option<String>,
    pub vehicle: Option<String>,
    /// A state folder to start from: a name under `ecus/` in the state folder, or a folder path.
    pub state: Option<String>,
    /// "battery" (RAM lost) or "unit" (EEPROM too).
    pub fresh: Option<String>,
}

/// End a run early when this holds.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Until {
    pub address: Option<Addr>,
    pub size: Option<u8>,
    #[serde(default)]
    pub signed: bool,
    /// One of the software's named RAM values, or "rpm" (the engine's speed).
    pub name: Option<String>,
    pub op: String,
    pub value: f64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RunArgs {
    ms: f64,
    until: Option<Until>,
    /// Exactly this many emulated cycles instead (how a replay runs what a run did).
    #[serde(skip)]
    cycles: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AnalogSet {
    channel: usize,
    /// Behind the board's analog multiplexer, at this position.
    position: Option<u32>,
    /// A 10-bit reading, or volts (0–5 V full scale).
    value: Option<u16>,
    volts: Option<f64>,
    /// Give the input back to the engine's sensor.
    #[serde(default)]
    release: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PinSet {
    register: Addr,
    mask: Addr,
    level: Addr,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FrequencySet {
    name: String,
    hz: f64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HoldSet {
    address: Addr,
    value: Addr,
    mask: Option<Addr>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConnectSet {
    node: String,
    on: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetArgs {
    pub key: Option<bool>,
    /// Crank until the engine runs (or gives up after a few seconds).
    pub start: Option<bool>,
    /// Hold the starter on (true) or let it go.
    pub starter: Option<bool>,
    pub pedal: Option<f64>,
    pub throttle: Option<f64>,
    pub load_nm: Option<f64>,
    /// Turn the engine at this speed (a motoring dyno); 0 lets it run free.
    pub hold_rpm: Option<f64>,
    pub coolant_c: Option<f64>,
    pub intake_c: Option<f64>,
    pub fuel_c: Option<f64>,
    pub battery_v: Option<f64>,
    pub baro_kpa: Option<f64>,
    /// The selector: P R N D, or a position of a transmission the controller shifts.
    pub selector: Option<String>,
    /// Hold a road speed with the pedal: the vehicle session's driver only.
    pub speed_kmh: Option<f64>,
    pub brake: Option<f64>,
    pub grade: Option<f64>,
    #[serde(default)]
    pub analog: Vec<AnalogSet>,
    #[serde(default)]
    pub pins: Vec<PinSet>,
    #[serde(default)]
    pub frequency: Vec<FrequencySet>,
    #[serde(default)]
    pub hold: Vec<HoldSet>,
    #[serde(default)]
    pub connect: Vec<ConnectSet>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct WatchAdd {
    address: Addr,
    /// Bytes from `address` (default 1).
    size: Option<u32>,
    /// Report its reads rather than its writes.
    #[serde(default)]
    read: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct WatchArgs {
    #[serde(default)]
    add: Vec<WatchAdd>,
    #[serde(default)]
    remove: Vec<Addr>,
    #[serde(default)]
    clear: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MemRead {
    pub address: Addr,
    /// A value of 1, 2 or 4 bytes (big-endian), scaled; or `length` raw bytes.
    pub size: Option<u8>,
    #[serde(default)]
    pub signed: bool,
    pub scale: Option<f64>,
    pub offset: Option<f64>,
    pub length: Option<u32>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReadArgs {
    #[serde(default)]
    pub memory: Vec<MemRead>,
    /// Named RAM values to read.
    pub names: Option<Vec<String>>,
    /// All the named RAM values.
    #[serde(default)]
    pub named: bool,
    /// Watched writes after this emulated time (ms since boot); default: all kept.
    pub watched_since_ms: Option<f64>,
    #[serde(default)]
    pub pins: bool,
    #[serde(default)]
    pub can: bool,
    #[serde(default)]
    pub cylinders: bool,
    #[serde(default)]
    pub registers: bool,
    #[serde(default)]
    pub mailboxes: bool,
    #[serde(default)]
    pub interrupts: bool,
    /// A line's engine truth and burns (set by `line`, never by a caller's JSON).
    #[serde(skip)]
    pub engine: Option<LineProbes>,
}

/// What the session's thread is asked.
#[derive(Debug, Clone)]
enum Op {
    Run(RunArgs),
    Set(Box<SetArgs>),
    Watch(WatchArgs),
    Read(ReadArgs),
    /// A J1850 frame to the controller (header and data), then run until its answers are in
    /// (or exactly `cycles`, in a replay).
    Obd {
        frame: Vec<u8>,
        timeout_ms: f64,
        cycles: Option<u64>,
    },
    /// Key off, the after-run until the board powers down (at most 60 s, or exactly
    /// `cycles`), and the state saved to `dir` (none in a replay).
    Save {
        dir: Option<PathBuf>,
        cycles: Option<u64>,
    },
    Quit {
        save: Option<PathBuf>,
    },
}

impl Op {
    /// Changes the emulator's state (kept in the log that a restore replays).
    fn logged(&self) -> bool {
        matches!(self, Op::Run(_) | Op::Set(_) | Op::Watch(_) | Op::Obd { .. } | Op::Save { .. })
    }

    /// As logged: for exactly the cycles it ran, writing nothing when replayed.
    fn into_ran(self, ran: Option<u64>) -> Op {
        match (self, ran) {
            (Op::Run(a), Some(c)) => Op::Run(RunArgs { ms: a.ms, until: None, cycles: Some(c) }),
            (Op::Obd { frame, timeout_ms, .. }, Some(c)) => Op::Obd { frame, timeout_ms, cycles: Some(c) },
            (Op::Save { .. }, c) => Op::Save { dir: None, cycles: c },
            (op, _) => op,
        }
    }
}

type Reply = Sender<Result<Value, String>>;
/// A session thread's request line.
type Requests = Sender<(Op, Reply)>;

// ---------------------------------------------------------------- the registry

/// A point to come back to.
#[derive(Debug, Clone)]
struct Mark {
    /// Entries of the log up to it.
    at: usize,
    ms: f64,
    boots: u32,
}

struct Session {
    id: String,
    args: StartArgs,
    /// The state it started from, kept for a restore.
    kept: EcuState,
    tx: Requests,
    join: Option<JoinHandle<()>>,
    log: Vec<Op>,
    marks: BTreeMap<String, Mark>,
    /// Emulated ms since boot and boots, after the last request.
    ms: f64,
    boots: u32,
    /// What each of `run`'s lines shows beyond the runner's own fields.
    probes: LineProbes,
}

impl Session {
    fn ask(&self, op: Op) -> Result<Value, String> {
        let (tx, rx) = channel();
        self.tx.send((op, tx)).map_err(|_| format!("session {}: its emulator thread has ended", self.id))?;
        rx.recv().map_err(|_| format!("session {}: its emulator thread ended during the request", self.id))?
    }

    fn end(&mut self, save: Option<PathBuf>) -> Result<Value, String> {
        let r = self.ask(Op::Quit { save });
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
        r
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.join.is_some() {
            let _ = self.end(None);
        }
    }
}

/// The board sessions, each on its own thread (one part of [`crate::sim_session::Sims`]).
#[derive(Default)]
pub(crate) struct Boards {
    map: Mutex<BTreeMap<String, Arc<Mutex<Session>>>>,
}

impl Boards {
    fn get(&self, id: &str) -> Result<Arc<Mutex<Session>>, String> {
        lock(&self.map).get(id).cloned().ok_or_else(|| format!("no board session '{id}'"))
    }

    pub(crate) fn has(&self, id: &str) -> bool {
        lock(&self.map).contains_key(id)
    }

    pub(crate) fn names(&self) -> Vec<String> {
        lock(&self.map).keys().cloned().collect()
    }
}

/// What a session thread starts from: built on the caller's thread (it needs the library).
struct Prepared {
    image: Vec<u8>,
    rig: Option<Rig>,
    buses: Vec<Bus>,
    vehicle: Option<String>,
    kept: EcuState,
}

fn state_folder(e: &Engine, s: &str) -> Result<PathBuf, String> {
    crate::discover::state_folder(e.state_dir(), s)
}

fn prepare(e: &Engine, a: &StartArgs, kept: Option<EcuState>) -> Result<Prepared, String> {
    let image = image_bytes(&a.image)?;
    let rig = match a.controller.as_deref() {
        Some("bare") => None,
        Some(c) => {
            let id = e.library.controller(c).map(|d| d.id.clone()).ok_or_else(|| format!("controller '{c}': no such definition (or \"bare\")"))?;
            let software = rig::identify(&e.library, &image).into_iter().find(|f| f.controller == id).map(|f| f.software);
            Some(Rig::load(&e.library, &id, software.as_deref())?)
        }
        None => Some(rig::for_image(&e.library, &image).map_err(|x| format!("{x}; name the controller, or \"bare\" for the chip alone"))?),
    };
    let (vehicle, buses) = match (&a.vehicle, &rig) {
        (None, _) => (None, Vec::new()),
        (Some(_), None) => return Err("vehicle: a bare chip has no vehicle; name the controller".into()),
        (Some(_), Some(r)) if r.cpu == rig::Chip::Mc68336 => {
            return Err(format!(
                "vehicle: {} talks J1850 on its board, and the vehicle's CAN buses do not reach it (its drivetrain comes with its definition)",
                r.controller
            ));
        }
        (Some(v), Some(r)) => {
            let b = vehicle::build(&e.library, &e.behaviors, v, r)?;
            (Some(b.name), b.buses)
        }
    };
    let kept = match kept {
        Some(k) => k,
        None => match &a.state {
            Some(s) => EcuState::load(&state_folder(e, s)?)?,
            None => EcuState::default(),
        },
    };
    let kept = match a.fresh.as_deref() {
        None => kept,
        Some("battery") => EcuState { ram: None, ..kept },
        Some("unit") => EcuState::default(),
        Some(f) => return Err(format!("fresh '{f}': battery or unit")),
    };
    Ok(Prepared { image, rig, buses, vehicle, kept })
}

fn spawn(id: &str, p: Prepared) -> Result<(Requests, JoinHandle<()>), String> {
    let (tx, rx) = channel::<(Op, Reply)>();
    let (ready_tx, ready_rx) = channel();
    let join = thread::Builder::new()
        .name(format!("patina-sim-{id}"))
        .spawn(move || {
            let mut r = Runner::new(p);
            let _ = ready_tx.send(r.boot_result.clone());
            r.serve(&rx);
        })
        .map_err(|x| format!("cannot start the emulator thread: {x}"))?;
    match ready_rx.recv() {
        Ok(Ok(())) => Ok((tx, join)),
        Ok(Err(x)) => {
            drop(tx);
            let _ = join.join();
            Err(x)
        }
        Err(_) => Err("the emulator thread ended while booting".into()),
    }
}

// ---------------------------------------------------------------- what sim_session calls

/// Start session `id`. Gives its status.
pub(crate) fn open(e: &Engine, id: &str, a: StartArgs) -> Result<Value, String> {
    let p = prepare(e, &a, None)?;
    let kept = p.kept.clone();
    let (tx, join) = spawn(id, p)?;
    let s = Session {
        id: id.to_string(),
        args: a,
        kept,
        tx,
        join: Some(join),
        log: Vec::new(),
        marks: BTreeMap::new(),
        ms: 0.0,
        boots: 1,
        probes: LineProbes::default(),
    };
    let status = s.ask(Op::Read(ReadArgs::default()))?["status"].take();
    lock(&e.sims.boards.map).insert(id.to_string(), Arc::new(Mutex::new(s)));
    Ok(status)
}

/// Ask the session `op`, logging it (as it ran) when it changes the state.
fn ask_logged(s: &mut Session, op: Op) -> Result<Value, String> {
    let logged = op.logged();
    let r = s.ask(op.clone());
    // A failed request changed nothing it is replayed for; a run that went part of the way
    // did change the state, and its reply says how far.
    if let Ok(v) = &r {
        if logged {
            s.log.push(op.into_ran(v.get("ran_cycles").and_then(Value::as_u64)));
        }
        if let Some(ms) = v.pointer("/status/ms").and_then(Value::as_f64) {
            s.ms = ms;
        }
        if let Some(b) = v.pointer("/status/boots").and_then(Value::as_u64) {
            s.boots = b as u32;
        }
    }
    r
}

/// One line of a run: the state at its end and the memory probed.
/// A value watched on every line: the value object every tool shares (value = raw x scale +
/// offset).
#[derive(Debug, Clone, Default)]
pub(crate) struct WatchSpec {
    pub address: u32,
    pub size: u8,
    pub signed: bool,
    pub scale: f64,
    pub offset: f64,
    pub name: Option<String>,
    pub unit: Option<String>,
}

impl WatchSpec {
    /// The line's entry for `raw` (its bits, as read).
    pub fn shown(&self, raw: u32) -> Value {
        let bits = 8 * u32::from(self.size);
        let raw = if bits < 32 { raw & ((1u32 << bits) - 1) } else { raw };
        let v = if self.signed {
            match self.size {
                1 => f64::from(raw as u8 as i8),
                2 => f64::from(raw as u16 as i16),
                _ => f64::from(raw as i32),
            }
        } else {
            f64::from(raw)
        };
        let mut out = json!({ "address": hex(self.address), "size": self.size, "raw": hex(raw), "value": round(v * self.scale + self.offset, 4) });
        if let Some(n) = &self.name {
            out["name"] = json!(n);
        }
        if let Some(u) = &self.unit {
            out["unit"] = json!(u);
        }
        out
    }
}

/// What each line shows beyond the runner's own fields: watched values, the engine's truth by
/// name and the burns of the line's interval.
#[derive(Debug, Clone, Default)]
pub(crate) struct LineProbes {
    pub watch: Vec<WatchSpec>,
    pub engine: Vec<String>,
    /// "none", "summary" or "each".
    pub burns: String,
    /// The last firing reported (its cycle).
    pub after: u64,
}

impl LineProbes {
    pub fn burns_on(&self) -> bool {
        !self.burns.is_empty() && self.burns != "none"
    }
}

/// The engine's truth by name and the burns since `after` (moved on to the last one shown).
pub(crate) fn engine_extras(e: Option<&Motor>, p: &mut LineProbes) -> (Option<Value>, Option<Value>) {
    let engine = (!p.engine.is_empty())
        .then(|| Value::Object(p.engine.iter().map(|q| (q.clone(), e.and_then(|e| e.value(q)).map_or(Value::Null, |v| json!(round(v, 3))))).collect()));
    if !p.burns_on() {
        return (engine, None);
    }
    let after = p.after;
    let new: Vec<&Firing> = e.map(|e| e.log.firings.iter().filter(|f| f.cycle > after).collect()).unwrap_or_default();
    if let Some(l) = new.last() {
        p.after = l.cycle;
    }
    let misfire = |f: &Firing| f.fuel_mg > 0.0 && f.work_j <= 0.0;
    let mean = |v: Vec<f64>| if v.is_empty() { Value::Null } else { json!(round(v.iter().sum::<f64>() / v.len() as f64, 3)) };
    let mut b = json!({
        "count": new.len(),
        "misfires": new.iter().filter(|f| misfire(f)).count(),
        "lambda_mean": mean(new.iter().filter(|f| f.lambda.is_finite()).map(|f| f.lambda).collect()),
        "advance_mean": mean(new.iter().map(|f| f.advance).collect()),
    });
    if p.burns == "each" {
        b["each"] = json!(new.iter().take(500).map(|f| json!({ "cylinder": f.cylinder, "fuel_mg": round(f.fuel_mg, 3), "air_mg": round(f.air_mg, 3), "lambda": round(f.lambda, 3), "advance": round(f.advance, 2), "misfire": misfire(f) })).collect::<Vec<_>>());
    }
    (engine, Some(b))
}

/// The engine's last firing (where burns start from when a run begins).
pub(crate) fn last_firing(e: Option<&Motor>) -> u64 {
    e.and_then(|e| e.log.firings.last()).map_or(0, |f| f.cycle)
}

fn line(s: &mut Session, status: &Value) -> Result<Value, String> {
    let memory = s
        .probes
        .watch
        .iter()
        .map(|w| MemRead { address: Addr::Num(u64::from(w.address)), size: Some(w.size), signed: false, scale: None, offset: None, length: None })
        .collect();
    let extras = !s.probes.engine.is_empty() || s.probes.burns_on();
    let r = s.ask(Op::Read(ReadArgs { memory, engine: extras.then(|| s.probes.clone()), ..ReadArgs::default() }))?;
    if let Some(after) = r["probes_after"].as_u64() {
        s.probes.after = after;
    }
    let watch: Vec<Value> = s
        .probes
        .watch
        .iter()
        .zip(r["memory"].as_array().into_iter().flatten())
        .map(|(w, m)| w.shown(m["raw"].as_f64().map_or(0, |v| v as i64 as u32)))
        .collect();
    let mut out = json!({
        "ms": status["ms"],
        "power": status["power"],
        "rpm": status.pointer("/engine/rpm"),
        "plate": status.pointer("/engine/plate"),
        "lever": status.pointer("/gearbox/lever").unwrap_or(&status["lever"]),
        "gear": status.pointer("/gearbox/gear"),
        "speed_kmh": status.pointer("/gearbox/speed_kmh"),
        "watch": watch,
    });
    if !r["engine"].is_null() {
        out["engine"] = r["engine"].clone();
    }
    if !r["burns"].is_null() {
        out["burns"] = r["burns"].clone();
    }
    Ok(out)
}

/// Run session `id` for `ms` (0: only apply `set`), `set` applied first, the `schedule`'s
/// settings each at its time, a line every `every` ms, until `until` holds (checked every
/// emulated ms).
pub(crate) fn run(
    e: &Engine,
    id: &str,
    ms: f64,
    every: f64,
    set: Option<SetArgs>,
    mut plan: Vec<(f64, SetArgs)>,
    until: Option<Until>,
) -> Result<Value, String> {
    plan.sort_by(|a, b| a.0.total_cmp(&b.0));
    let s = e.sims.boards.get(id)?;
    let mut s = lock(&s);
    let t = Instant::now();
    let mut last = None;
    if let Some(a) = set {
        last = Some(ask_logged(&mut s, Op::Set(Box::new(a)))?);
    }
    const EPS: f64 = 1e-9;
    let mut marks: Vec<f64> = (1..).map(|k| f64::from(k) * every).take_while(|x| *x < ms - EPS).collect();
    marks.extend(plan.iter().map(|p| p.0).filter(|x| *x > EPS && *x < ms - EPS));
    marks.push(ms);
    marks.sort_by(f64::total_cmp);
    marks.dedup_by(|a, b| (*a - *b).abs() < EPS);
    if s.probes.burns_on() {
        // Burns from this run's start: only those of each line's interval.
        let p = LineProbes { after: u64::MAX, ..LineProbes::default() };
        let r = s.ask(Op::Read(ReadArgs { engine: Some(p), ..ReadArgs::default() }))?;
        s.probes.after = r["last_firing"].as_u64().unwrap_or(0);
    }
    let mut next = 0;
    let mut lines = Vec::new();
    let (mut ended, mut met, mut ran) = ("ran the time asked".to_string(), Value::Null, 0.0);
    let mut from = 0.0;
    for &at in marks.iter().filter(|_| ms > 0.0) {
        while next < plan.len() && plan[next].0 <= from + EPS {
            ask_logged(&mut s, Op::Set(Box::new(plan[next].1.clone())))?;
            next += 1;
        }
        let r = ask_logged(&mut s, Op::Run(RunArgs { ms: at - from, until: until.clone(), cycles: None }))?;
        ran += r["ran_ms"].as_f64().unwrap_or(0.0);
        let why = r["ended"].as_str().unwrap_or_default().to_string();
        let stopped = why != "ran the time asked";
        if stopped || (at / every - (at / every).round()).abs() < 1e-6 || at >= ms - EPS {
            lines.push(line(&mut s, &r["status"])?);
        }
        last = Some(r);
        if stopped {
            ended = why;
            met = last.as_ref().map_or(Value::Null, |r| r["until_value"].clone());
            break;
        }
        from = at;
    }
    let status = match last {
        Some(mut r) => r["status"].take(),
        None => s.ask(Op::Read(ReadArgs::default()))?["status"].take(),
    };
    let wall = t.elapsed().as_secs_f64();
    Ok(json!({
        "ms": status["ms"],
        "ran_ms": round(ran, 3),
        "ended": ended,
        "until_value": met,
        "wall_s": round(wall, 3),
        "times_real_time": if wall > 0.0 { round(ran / 1000.0 / wall, 2) } else { 0.0 },
        "lines": lines,
        "status": status,
    }))
}

/// Memory shown on each line (`watch`) and addresses whose writes are kept (`writes`).
/// What `sim_probe` asks of a board session: watched values, the engine's truth and burns
/// (None: unchanged), and the ranges (start, bytes) whose writes and reads are kept.
pub(crate) struct ProbeArgs {
    pub watch: Vec<WatchSpec>,
    pub engine: Option<Vec<String>>,
    pub burns: Option<String>,
    pub writes: Vec<(u32, u32)>,
    pub reads: Vec<(u32, u32)>,
    pub clear: bool,
}

pub(crate) fn probe(e: &Engine, id: &str, a: ProbeArgs) -> Result<Value, String> {
    let ProbeArgs { watch, engine, burns, writes, reads, clear } = a;
    let s = e.sims.boards.get(id)?;
    let mut s = lock(&s);
    if clear {
        s.probes = LineProbes { after: s.probes.after, ..LineProbes::default() };
    }
    s.probes.watch.extend(watch);
    if let Some(q) = engine {
        s.probes.engine = q;
    }
    if let Some(b) = burns {
        s.probes.burns = b;
    }
    let add = writes
        .iter()
        .map(|&(a, n)| (a, n, false))
        .chain(reads.iter().map(|&(a, n)| (a, n, true)))
        .map(|(a, n, read)| WatchAdd { address: Addr::Num(u64::from(a)), size: Some(n), read })
        .collect();
    let w = ask_logged(&mut s, Op::Watch(WatchArgs { add, remove: Vec::new(), clear }))?;
    Ok(json!({
        "watch": s.probes.watch.iter().map(|w| json!({ "address": hex(w.address), "size": w.size, "name": w.name })).collect::<Vec<_>>(),
        "engine": s.probes.engine,
        "burns": if s.probes.burns.is_empty() { "none" } else { s.probes.burns.as_str() },
        "writes": w["watching"].as_array().into_iter().flatten().filter(|x| x["access"] == "write").map(|x| json!({ "address": x["address"], "size": x["size"] })).collect::<Vec<_>>(),
        "reads": w["watching"].as_array().into_iter().flatten().filter(|x| x["access"] == "read").map(|x| json!({ "address": x["address"], "size": x["size"] })).collect::<Vec<_>>(),
    }))
}

pub(crate) fn checkpoint(e: &Engine, id: &str, name: &str) -> Result<Value, String> {
    let s = e.sims.boards.get(id)?;
    let mut s = lock(&s);
    let mark = Mark { at: s.log.len(), ms: s.ms, boots: s.boots };
    let out = json!({ "session": s.id, "checkpoint": name, "ms": round(mark.ms, 3), "boots": mark.boots, "checkpoints": s.marks.keys().chain([&name.to_string()]).collect::<std::collections::BTreeSet<_>>() });
    s.marks.insert(name.to_string(), mark);
    Ok(out)
}

pub(crate) fn restore(e: &Engine, id: &str, name: &str) -> Result<Value, String> {
    let s = e.sims.boards.get(id)?;
    let mut s = lock(&s);
    let mark =
        s.marks.get(name).cloned().ok_or_else(|| format!("no checkpoint '{name}' (kept: {})", s.marks.keys().cloned().collect::<Vec<_>>().join(", ")))?;
    let t = Instant::now();
    // The same start, then the inputs up to the mark.
    let p = prepare(e, &s.args, Some(s.kept.clone()))?;
    let _ = s.end(None);
    let (tx, join) = spawn(&s.id, p)?;
    s.tx = tx;
    s.join = Some(join);
    let replay: Vec<Op> = s.log[..mark.at].to_vec();
    for op in &replay {
        s.ask(op.clone()).map_err(|x| format!("replaying to checkpoint '{name}': {x}"))?;
    }
    s.log.truncate(mark.at);
    let status = s.ask(Op::Read(ReadArgs::default()))?["status"].take();
    s.ms = status["ms"].as_f64().unwrap_or(0.0);
    s.boots = status["boots"].as_u64().unwrap_or(1) as u32;
    Ok(json!({
        "session": s.id,
        "restored": name,
        "ms": status["ms"],
        "replayed_inputs": replay.len(),
        "replay_s": round(t.elapsed().as_secs_f64(), 2),
        "status": status,
    }))
}

pub(crate) fn read(e: &Engine, id: &str, a: ReadArgs) -> Result<Value, String> {
    let total: u32 = a.memory.iter().map(|m| m.length.unwrap_or(0)).sum();
    if total > MAX_READ {
        return Err(format!("at most {MAX_READ} raw bytes in all"));
    }
    let s = e.sims.boards.get(id)?;
    let s = lock(&s);
    let mut v = s.ask(Op::Read(a))?;
    v["session"] = json!(s.id);
    Ok(v)
}

/// A J1850 frame (header and data) to the controller; the frames answering it.
pub(crate) fn obd(e: &Engine, id: &str, frame: Vec<u8>, timeout_ms: f64) -> Result<Value, String> {
    let s = e.sims.boards.get(id)?;
    let mut s = lock(&s);
    ask_logged(&mut s, Op::Obd { frame, timeout_ms, cycles: None })
}

pub(crate) fn save_state(e: &Engine, id: &str, dir: Option<PathBuf>) -> Result<Value, String> {
    let s = e.sims.boards.get(id)?;
    let mut s = lock(&s);
    let dir = match dir {
        Some(d) => d,
        None => s.args.state.as_deref().map(|x| state_folder(e, x)).ok_or("the session keeps no state (opened with state \"none\"): give state")??,
    };
    ask_logged(&mut s, Op::Save { dir: Some(dir), cycles: None })
}

pub(crate) fn list(e: &Engine) -> Vec<Value> {
    let map = lock(&e.sims.boards.map);
    map.values()
        .map(|s| {
            let s = lock(s);
            json!({
                "session": s.id,
                "image": s.args.image,
                "controller": s.args.controller,
                "vehicle": s.args.vehicle,
                "runner": "board",
                "ms": round(s.ms, 3),
                "boots": s.boots,
                "checkpoints": s.marks.iter().map(|(n, m)| json!({ "name": n, "ms": round(m.ms, 3) })).collect::<Vec<_>>(),
            })
        })
        .collect()
}

pub(crate) fn close(e: &Engine, id: &str) -> Result<(), String> {
    let s = lock(&e.sims.boards.map).remove(id).ok_or_else(|| format!("no simulation session '{id}'"))?;
    let mut s = lock(&s);
    s.end(None).map(|_| ())
}

// ---------------------------------------------------------------- the emulator thread

#[derive(Debug, Clone, PartialEq)]
enum Power {
    On,
    AfterRun,
    Off,
    Stopped(String),
}

impl Power {
    fn name(&self) -> String {
        match self {
            Power::On => "on".into(),
            Power::AfterRun => "after_run".into(),
            Power::Off => "off".into(),
            Power::Stopped(why) => format!("stopped: {why}"),
        }
    }
}

/// A watched write, with when it happened.
#[derive(Debug, Clone)]
struct Hit {
    ms: f64,
    boot: u32,
    a: Access,
    read: bool,
}

#[derive(Debug, Clone, Default)]
struct CanStat {
    count: u64,
    last: Vec<u8>,
    first_ms: f64,
    last_ms: f64,
}

#[derive(Debug, Clone, Default)]
struct PinStat {
    high: bool,
    changes: u64,
    last_high_ms: Option<f64>,
    last_low_ms: Option<f64>,
}

/// An analog input set by hand: (channel, position) → 10-bit reading.
type Overrides = BTreeMap<(usize, Option<u32>), u16>;

struct Runner {
    image: Image,
    rig: Option<Rig>,
    buses: Vec<Rc<RefCell<Bus>>>,
    vehicle: Option<String>,
    hz: f64,
    kept: EcuState,
    chip: Option<board::Board>,
    power: Power,
    boots: u32,
    boot_result: Result<(), String>,
    // What the driver and the bench set; applied again at every boot.
    controls: Controls,
    drive: Drive,
    lever: String,
    analog: Overrides,
    /// The engine's sensors taken off an overridden input, to give back on release.
    taken: Vec<Sensor>,
    pins: BTreeMap<u32, (u16, u16)>,
    frequencies: BTreeMap<String, f64>,
    holds: Vec<rig::Hold>,
    /// Ranges whose writes (false) or reads (true) are kept: (start, read) -> bytes.
    watch: BTreeMap<(u32, bool), u32>,
    crank_until: Option<u64>,
    starter_held: bool,
    // What the firmware did.
    hits: VecDeque<Hit>,
    hits_dropped: u64,
    can_sent: BTreeMap<(usize, u16), CanStat>,
    j1850_sent: u64,
    j1850_last: Vec<u8>,
    /// Frames heard during a `sim_obd` request.
    heard: Option<Vec<Vec<u8>>>,
    pin_stats: BTreeMap<String, PinStat>,
    pins_seen: u64,
    rose: BTreeMap<String, u64>,
    events: Vec<String>,
}

impl Runner {
    fn new(p: Prepared) -> Runner {
        let hz = p.rig.as_ref().and_then(|r| r.board32.as_ref()).map_or(CPU_HZ as f64, |b| b.ips);
        let mut r = Runner {
            image: Image::new(p.image),
            rig: p.rig,
            buses: p.buses.into_iter().map(|b| Rc::new(RefCell::new(b))).collect(),
            vehicle: p.vehicle,
            hz,
            kept: p.kept,
            chip: None,
            power: Power::Off,
            boots: 0,
            boot_result: Ok(()),
            controls: Controls::default(),
            drive: Drive::default(),
            lever: "P".into(),
            analog: BTreeMap::new(),
            taken: Vec::new(),
            pins: BTreeMap::new(),
            frequencies: BTreeMap::new(),
            holds: Vec::new(),
            watch: BTreeMap::new(),
            crank_until: None,
            starter_held: false,
            hits: VecDeque::new(),
            hits_dropped: 0,
            can_sent: BTreeMap::new(),
            j1850_sent: 0,
            j1850_last: Vec::new(),
            heard: None,
            pin_stats: BTreeMap::new(),
            pins_seen: 0,
            rose: BTreeMap::new(),
            events: Vec::new(),
        };
        r.boot_result = r.boot();
        r
    }

    fn ms(&self) -> f64 {
        self.chip.as_ref().map_or(0.0, |c| c.cycle() as f64 * 1000.0 / self.hz)
    }

    fn cycles(&self, ms: f64) -> u64 {
        (ms * self.hz / 1000.0).round() as u64
    }

    fn event(&mut self, e: impl Into<String>) {
        let e = format!("{:.1} ms: {}", self.ms(), e.into());
        self.events.push(e);
        let n = self.events.len();
        if n > 50 {
            self.events.drain(..n - 50);
        }
    }

    /// Key on from cold: the board from reset with the state it kept, then everything set by
    /// hand applied again.
    fn boot(&mut self) -> Result<(), String> {
        let chip = match &self.rig {
            None => {
                // The chip alone keeps what a state holds as a rig's board does: a reflashed
                // flash, and the on-chip RAM.
                let flash = self.kept.flash.as_ref().filter(|f| f.len() == self.image.bytes.len()).map(|f| Image { bytes: f.clone(), base: self.image.base });
                let mut sim = Sim::new(flash.as_ref().unwrap_or(&self.image), &Board::bare());
                if let Some(ram) = &self.kept.ram {
                    let want = (patina_re::sh::sh7058::chip::IO_BASE - patina_re::sh::sh7058::chip::RAM_BASE) as usize;
                    if ram.len() != want {
                        return Err(format!("saved RAM: {} bytes, not the {want} of the on-chip RAM", ram.len()));
                    }
                    sim.machine.set_memory(patina_re::sh::sh7058::chip::RAM_BASE, ram);
                }
                board::Board::Sh(Box::new(sim))
            }
            Some(r) if r.cpu == rig::Chip::Mc68336 => board::Board::Cpu32(Box::new(r.start32_with(&self.image, &self.kept)?)),
            Some(r) => {
                let mut sim = r.start(&self.image, &self.kept)?;
                for b in &self.buses {
                    sim.peers.push(Box::new(b.clone()));
                }
                self.drive.switches(&mut sim);
                board::Board::Sh(Box::new(sim))
            }
        };
        self.chip = Some(chip);
        self.power = Power::On;
        self.boots += 1;
        self.crank_until = None;
        self.starter_held = false;
        self.pins_seen = 0;
        self.rose.clear();
        self.pin_stats.clear();
        let c = self.controls;
        if let Some(e) = self.chip.as_mut().and_then(board::Board::engine_mut) {
            e.controls = Controls { starter: false, ..driven(e, c) };
        }
        self.taken.clear();
        for ((ch, pos), v) in self.analog.clone() {
            self.apply_analog(ch, pos, v);
        }
        for (reg, (mask, level)) in self.pins.clone() {
            self.apply_pins(reg, mask, level)?;
        }
        for (name, hz) in self.frequencies.clone() {
            self.apply_frequency(&name, hz)?;
        }
        for h in self.holds.clone() {
            self.apply_hold(&h);
        }
        self.apply_watch();
        self.select();
        Ok(())
    }

    /// The selector on the board's range switch (a controller that shifts its own
    /// transmission), the brake on its drivetrain.
    fn select(&mut self) {
        let Some(board::Board::Cpu32(r)) = self.chip.as_mut() else { return };
        if r.drivetrain.is_none() {
            return;
        }
        if let Err(e) = r.set_lever(&self.lever) {
            self.event(format!("selector: {e}"));
            return;
        }
        if let Some(d) = r.drivetrain.as_mut() {
            d.brake = self.drive.brake;
        }
    }

    fn apply_analog(&mut self, ch: usize, pos: Option<u32>, v: u16) {
        let Some(chip) = self.chip.as_mut() else { return };
        if let Some(e) = chip.engine_mut() {
            let (keep, take): (Vec<Sensor>, Vec<Sensor>) =
                std::mem::take(&mut e.spec.sensors).into_iter().partition(|s| !(s.channel == ch && s.position == pos));
            e.spec.sensors = keep;
            self.taken.extend(take);
        }
        match chip {
            board::Board::Sh(s) => {
                let mut c = s.chip.borrow_mut();
                match pos {
                    Some(p) => {
                        c.muxed.insert((ch, p), v);
                    }
                    None => {
                        if let Some(a) = c.analog.get_mut(ch) {
                            *a = v;
                        }
                    }
                }
            }
            board::Board::Cpu32(r) => {
                if let Some(a) = r.chip.borrow_mut().analog.get_mut(ch) {
                    *a = v;
                }
            }
        }
    }

    fn release_analog(&mut self, ch: usize, pos: Option<u32>) -> bool {
        self.analog.remove(&(ch, pos));
        let (back, rest): (Vec<Sensor>, Vec<Sensor>) = std::mem::take(&mut self.taken).into_iter().partition(|s| s.channel == ch && s.position == pos);
        self.taken = rest;
        let had = !back.is_empty();
        if let Some(e) = self.chip.as_mut().and_then(board::Board::engine_mut) {
            e.spec.sensors.extend(back);
        }
        had
    }

    fn apply_pins(&mut self, reg: u32, mask: u16, level: u16) -> Result<(), String> {
        match self.chip.as_mut() {
            Some(board::Board::Sh(s)) => {
                s.chip.borrow_mut().pins.insert(reg, (mask, level));
                Ok(())
            }
            Some(board::Board::Cpu32(r)) => {
                let c = r.chips.iter().find(|c| {
                    let c = c.borrow();
                    reg >= c.start && reg < c.start + c.len
                });
                let c =
                    c.ok_or_else(|| format!("pins {reg:#x}: on this board inputs are set on its I/O chips' byte registers, and none is at that address"))?;
                c.borrow_mut().set_inputs(reg, mask as u8, level as u8);
                Ok(())
            }
            None => Ok(()),
        }
    }

    fn apply_frequency(&mut self, name: &str, hz: f64) -> Result<(), String> {
        match self.chip.as_mut() {
            Some(board::Board::Cpu32(r)) => {
                let f = r.frequency(name).ok_or_else(|| format!("frequency '{name}': not one of this board's frequency inputs"))?;
                f.borrow_mut().hz = hz;
                Ok(())
            }
            Some(board::Board::Sh(_)) => Err("frequency: this board has no named frequency inputs (set the engine or its sensors instead)".into()),
            None => Ok(()),
        }
    }

    fn apply_hold(&mut self, h: &rig::Hold) {
        match (self.chip.as_mut(), &self.rig) {
            (Some(board::Board::Sh(s)), Some(r)) => r.apply_holds(s, std::slice::from_ref(h)),
            (Some(c), _) => c.pin_byte(h.address, h.mask, h.value),
            (None, _) => {}
        }
    }

    fn serve(&mut self, rx: &Receiver<(Op, Reply)>) {
        for (op, reply) in rx {
            let quit = matches!(op, Op::Quit { .. });
            let r = match op {
                Op::Run(a) => self.run(&a),
                Op::Set(a) => self.set(&a),
                Op::Watch(a) => self.set_watch(&a),
                Op::Read(a) => self.read(&a),
                Op::Obd { frame, timeout_ms, cycles } => self.obd(&frame, timeout_ms, cycles),
                Op::Save { dir, cycles } => self.save(dir, cycles),
                Op::Quit { save } => self.quit(save),
            };
            let _ = reply.send(r);
            if quit {
                return;
            }
        }
    }

    fn quit(&mut self, save: Option<PathBuf>) -> Result<Value, String> {
        let Some(dir) = save else { return Ok(json!({ "saved": Value::Null })) };
        if matches!(self.power, Power::On | Power::AfterRun) {
            self.take_state();
        }
        self.kept.save(&dir)?;
        Ok(json!({
            "saved": dir.display().to_string(),
            "eeprom": self.kept.eeprom.as_ref().map(Vec::len),
            "ram": self.kept.ram.as_ref().map(Vec::len),
            "note": if self.power == Power::Off { "saved after the board powered down: the next start is the next key cycle" } else { "saved with the board powered: the RAM as it stood, without an after-run's stores" },
        }))
    }

    /// Run `n` cycles in slices, stopping early when `done` says so (checked after each
    /// slice) or the board stops; the cycles actually run.
    fn run_while(&mut self, total: u64, mut stop: impl FnMut(&mut Runner, u64) -> bool) -> u64 {
        let step = self.cycles(SLICE_MS).max(1);
        let mut done = 0u64;
        while done < total && matches!(self.power, Power::On | Power::AfterRun) {
            let n = step.min(total - done);
            let before = self.chip.as_ref().map_or(0, board::Board::cycle);
            self.slice(n);
            let after = self.chip.as_ref().map_or(0, board::Board::cycle);
            done += if matches!(self.power, Power::On | Power::AfterRun) { n } else { after.saturating_sub(before).min(n) };
            if stop(self, done) {
                break;
            }
        }
        done
    }

    fn obd(&mut self, frame: &[u8], timeout_ms: f64, cycles: Option<u64>) -> Result<Value, String> {
        if !matches!(self.power, Power::On | Power::AfterRun) {
            return Err(format!("sim_obd: the board is {}", self.power.name()));
        }
        match self.chip.as_mut() {
            Some(board::Board::Cpu32(r)) => r.receive(frame),
            _ => return Err("sim_obd: this session's diagnostic link is not reachable (a CPU32 board's J1850 is; an SH7058 image's CAN is when opened in its vehicle without naming a controller)".into()),
        }
        self.heard = Some(Vec::new());
        let quiet = self.cycles(150.0);
        let mut last: Option<(usize, u64)> = None;
        let total = cycles.unwrap_or_else(|| self.cycles(timeout_ms));
        let tester = frame.get(2).copied();
        let done = self.run_while(total, |r, done| {
            if cycles.is_some() {
                return false;
            }
            let n = r.heard.as_ref().map_or(0, |h| h.iter().filter(|f| f.get(2).copied() != tester).count());
            match last {
                Some((m, _)) if m == n => {}
                _ if n > 0 => last = Some((n, done)),
                _ => {}
            }
            last.is_some_and(|(_, at)| done - at >= quiet)
        });
        let heard = self.heard.take().unwrap_or_default();
        let answers: Vec<String> = heard.iter().filter(|f| f.get(2).copied() != tester).map(|f| patina_core::hex::spaced(f)).collect();
        Ok(json!({ "ran_cycles": done, "ran_ms": round(done as f64 * 1000.0 / self.hz, 3), "answers": answers, "status": self.status() }))
    }

    fn save(&mut self, dir: Option<PathBuf>, cycles: Option<u64>) -> Result<Value, String> {
        self.key(false);
        let total = cycles.unwrap_or_else(|| self.cycles(60_000.0));
        let done = self.run_while(total, |r, _| r.power == Power::Off);
        let off = self.power == Power::Off;
        if !off {
            self.take_state();
        }
        if let Some(d) = &dir {
            self.kept.save(d)?;
        }
        Ok(json!({
            "ran_cycles": done,
            "saved": dir.map(|d| d.display().to_string()),
            "powered_down_ms": off.then(|| round(self.ms(), 3)),
            "note": if off { "Key off, after-run finished, board powered down: the next drive starts from this state." } else { "Key off, but the board was still powered after 60 s: the state is the RAM as it stood." },
            "status": self.status(),
        }))
    }

    fn take_state(&mut self) {
        if let Some(chip) = &self.chip {
            self.kept = chip.state();
        }
    }

    fn set(&mut self, a: &SetArgs) -> Result<Value, String> {
        if a.speed_kmh.is_some() {
            return Err("speed_kmh: the road-speed driver is the SH7058 vehicle session's; here set pedal".into());
        }
        let mut done = Vec::new();
        // Check everything before changing anything, so a refused request leaves no half.
        for x in &a.analog {
            if x.release {
                continue;
            }
            match (x.value, x.volts) {
                (Some(v), None) if v <= 0x3ff => {}
                (None, Some(v)) if (0.0..=5.0).contains(&v) => {}
                _ => return Err(format!("analog channel {}: give value (0-1023) or volts (0-5), or release", x.channel)),
            }
        }
        for (name, v, lo, hi) in [("pedal", a.pedal, 0.0, 1.0), ("throttle", a.throttle, 0.0, 1.0), ("brake", a.brake, 0.0, 1.0)] {
            if v.is_some_and(|v| !(lo..=hi).contains(&v)) {
                return Err(format!("{name}: {lo} to {hi}"));
            }
        }
        let mut holds = Vec::new();
        for h in &a.hold {
            holds.push(rig::Hold {
                address: h.address.u32()?,
                mask: h.mask.as_ref().map_or(Ok(0xff), Addr::u8)?,
                value: h.value.u8()?,
                evidence: String::new(),
                note: String::new(),
            });
        }
        let mut pins = Vec::new();
        for p in &a.pins {
            pins.push((p.register.u32()?, p.mask.u16()?, p.level.u16()?));
        }
        if let Some(l) = &a.selector {
            if let Some(board::Board::Cpu32(r)) = &self.chip {
                if r.drivetrain.is_some() && !r.levers().contains(l) {
                    return Err(format!("selector '{l}': one of {}", r.levers().join(", ")));
                }
            } else if !["P", "R", "N", "D"].contains(&l.as_str()) {
                return Err(format!("selector '{l}': P, R, N or D"));
            }
        }
        // The driver's controls.
        let c = &mut self.controls;
        let before = *c;
        if let Some(v) = a.pedal {
            c.pedal = v;
        }
        if let Some(v) = a.throttle {
            c.throttle = v;
        }
        if let Some(v) = a.load_nm {
            c.load_nm = v;
        }
        if let Some(v) = a.hold_rpm {
            c.hold_rpm = (v > 0.0).then_some(v);
        }
        if let Some(v) = a.coolant_c {
            c.coolant_c = v;
        }
        if let Some(v) = a.intake_c {
            c.intake_c = v;
        }
        if let Some(v) = a.fuel_c {
            c.fuel_c = v;
        }
        if let Some(v) = a.battery_v {
            c.battery_v = v;
        }
        if let Some(v) = a.baro_kpa {
            c.baro_kpa = v;
        }
        let c = *c;
        if format!("{before:?}") != format!("{c:?}") {
            if let Some(e) = self.chip.as_mut().and_then(board::Board::engine_mut) {
                e.controls = driven(e, c);
            }
            done.push("controls");
        }
        // The selector, brake and grade.
        if a.selector.is_some() || a.brake.is_some() || a.grade.is_some() {
            if let Some(l) = &a.selector {
                self.lever.clone_from(l);
                self.drive.range = Range::from_lever(l);
            }
            if let Some(b) = a.brake {
                self.drive.brake = b;
            }
            if let Some(g) = a.grade {
                self.drive.grade = g;
            }
            if let Some(board::Board::Sh(s)) = self.chip.as_mut() {
                self.drive.switches(s);
            }
            for b in &self.buses {
                b.borrow_mut().drive(&self.drive);
            }
            self.select();
            done.push("drive");
        }
        for x in &a.analog {
            if x.release {
                let back = self.release_analog(x.channel, x.position);
                done.push(if back { "analog released to its sensor" } else { "analog released (no sensor: it keeps its last reading)" });
                continue;
            }
            let v = x.value.unwrap_or_else(|| (x.volts.unwrap_or(0.0) / 5.0 * 1023.0).round() as u16);
            self.analog.insert((x.channel, x.position), v);
            self.apply_analog(x.channel, x.position, v);
            done.push("analog");
        }
        for (reg, mask, level) in pins {
            let (m0, l0) = self.pins.get(&reg).copied().unwrap_or((0, 0));
            let merged = (m0 | mask, (l0 & !mask) | (level & mask));
            self.apply_pins(reg, merged.0, merged.1)?;
            self.pins.insert(reg, merged);
            done.push("pins");
        }
        for f in &a.frequency {
            self.apply_frequency(&f.name, f.hz)?;
            self.frequencies.insert(f.name.clone(), f.hz);
            done.push("frequency");
        }
        for h in holds {
            self.apply_hold(&h);
            self.holds.retain(|x| !(x.address == h.address && x.mask == h.mask));
            self.holds.push(h);
            done.push("hold");
        }
        for n in &a.connect {
            let mut found = false;
            for b in &self.buses {
                found |= b.borrow_mut().connect(&n.node, n.on);
            }
            if !found {
                return Err(format!("connect: no node '{}' on the vehicle's buses", n.node));
            }
            self.event(format!("{} {}", n.node, if n.on { "plugged into its bus" } else { "unplugged from its bus" }));
            done.push("connect");
        }
        // The key and the starter last: a key-on boot takes the settings above with it.
        if let Some(on) = a.key {
            self.key(on);
            done.push("key");
        }
        if let Some(on) = a.start {
            if on && self.power == Power::On {
                let now = self.chip.as_ref().map_or(0, board::Board::cycle);
                self.crank_until = Some(now + self.cycles(CRANK_MAX_MS));
            } else if !on {
                self.crank_until = None;
            }
            done.push("start");
        }
        if let Some(on) = a.starter {
            self.starter_held = on && self.power == Power::On;
            done.push("starter");
        }
        Ok(json!({ "set": done, "status": self.status() }))
    }

    fn key(&mut self, on: bool) {
        match (on, self.power.clone()) {
            (true, Power::Off) => match self.boot() {
                Ok(()) => self.event("key on: the controller boots"),
                Err(e) => {
                    self.power = Power::Stopped(e.clone());
                    self.event(format!("key on: could not boot: {e}"));
                }
            },
            (true, Power::AfterRun) => {
                if let Some(chip) = self.chip.as_mut() {
                    chip.key_on();
                }
                self.power = Power::On;
                self.event("key on during the after-run");
            }
            (false, Power::On) => {
                self.crank_until = None;
                self.starter_held = false;
                let ignition = self.rig.as_ref().and_then(|r| r.board32.as_ref()).is_some_and(|b| b.ignition.is_some());
                match self.chip.as_mut() {
                    Some(board::Board::Sh(s)) if s.key.is_some() => {
                        s.key_off();
                        self.power = Power::AfterRun;
                        self.event("key off: the after-run");
                    }
                    Some(board::Board::Cpu32(r)) if ignition => {
                        r.key(false);
                        self.power = Power::AfterRun;
                        self.event("key off: the after-run");
                    }
                    _ => {
                        self.take_state();
                        self.power = Power::Off;
                        self.event("key off: powered down (no key input or after-run on this board)");
                    }
                }
            }
            _ => {}
        }
    }

    fn set_watch(&mut self, a: &WatchArgs) -> Result<Value, String> {
        let mut add = Vec::new();
        for w in &a.add {
            let n = w.size.unwrap_or(1);
            if !(1..=65_536).contains(&n) {
                return Err("watch size: 1 to 65536 bytes".into());
            }
            add.push((w.address.u32()?, w.read, n));
        }
        let remove = a.remove.iter().map(Addr::u32).collect::<Result<Vec<_>, _>>()?;
        if a.clear {
            self.watch.clear();
            self.hits.clear();
        }
        for r in remove {
            self.watch.remove(&(r, false));
            self.watch.remove(&(r, true));
        }
        for (at, read, n) in add {
            self.watch.insert((at, read), n);
        }
        self.apply_watch();
        Ok(
            json!({ "watching": self.watch.iter().map(|(&(a, read), &n)| json!({ "address": hex(a), "size": n, "access": if read { "read" } else { "write" } })).collect::<Vec<_>>() }),
        )
    }

    /// The chip watches every byte of every range, and keeps reads when a range asks for them.
    fn apply_watch(&mut self) {
        let bytes: Vec<u32> = self.watch.iter().flat_map(|(&(a, _), &n)| a..a.wrapping_add(n)).collect();
        let reads = self.watch.keys().any(|&(_, r)| r);
        if let Some(c) = self.chip.as_mut() {
            let w = c.watch();
            w.clear();
            w.extend(bytes);
            c.set_watch_reads(reads);
        }
    }

    /// The value `u` names now.
    fn until_value(&self, u: &Until) -> Option<f64> {
        let chip = self.chip.as_ref()?;
        if let Some(n) = &u.name {
            if n == "rpm" {
                return chip.engine().map(|e| e.rpm);
            }
            let r = self.rig.as_ref()?.ram.iter().find(|x| &x.name == n)?;
            return r.read(|a| chip.peek(a));
        }
        let at = u.address.as_ref()?.u32().ok()?;
        let size = u.size.unwrap_or(1);
        read_value(chip, at, size, u.signed)
    }

    fn run(&mut self, a: &RunArgs) -> Result<Value, String> {
        if let Some(u) = &a.until {
            if !["eq", "ne", "lt", "le", "gt", "ge", "changes"].contains(&u.op.as_str()) {
                return Err(format!("until.op '{}': eq, ne, lt, le, gt, ge or changes", u.op));
            }
            if u.name.is_none() == u.address.is_none() {
                return Err("until: give address (with size) or name".into());
            }
            if let Some(n) = &u.name {
                if n != "rpm" && !self.rig.as_ref().is_some_and(|r| r.ram.iter().any(|x| &x.name == n)) {
                    let names: Vec<String> = self.rig.iter().flat_map(|r| r.ram.iter().map(|x| x.name.clone())).collect();
                    return Err(format!("until.name '{n}': \"rpm\" or one of the software's named RAM values ({})", names.join(", ")));
                }
            }
            if !u.size.is_none_or(|s| [1, 2, 4].contains(&s)) {
                return Err("until.size: 1, 2 or 4".into());
            }
        }
        let t = Instant::now();
        let total = a.cycles.unwrap_or_else(|| self.cycles(a.ms));
        let step = self.cycles(SLICE_MS).max(1);
        let first = a.until.as_ref().and_then(|u| self.until_value(u));
        let mut met = None;
        let mut done = 0u64;
        let mut why = "ran the time asked".to_string();
        while done < total {
            if !matches!(self.power, Power::On | Power::AfterRun) {
                why = format!("the board is {}", self.power.name());
                break;
            }
            let n = step.min(total - done);
            let before = self.chip.as_ref().map_or(0, board::Board::cycle);
            self.slice(n);
            // A powered-down or stopped CPU may not have run them all.
            let after = self.chip.as_ref().map_or(0, board::Board::cycle);
            done += if matches!(self.power, Power::On | Power::AfterRun) { n } else { after.saturating_sub(before).min(n) };
            if let Some(u) = &a.until {
                let v = self.until_value(u);
                let hit = match (u.op.as_str(), v) {
                    ("changes", v) => v != first,
                    (_, None) => false,
                    ("eq", Some(v)) => (v - u.value).abs() < 1e-9,
                    ("ne", Some(v)) => (v - u.value).abs() >= 1e-9,
                    ("lt", Some(v)) => v < u.value,
                    ("le", Some(v)) => v <= u.value,
                    ("gt", Some(v)) => v > u.value,
                    ("ge", Some(v)) => v >= u.value,
                    _ => false,
                };
                if hit {
                    met = Some(v);
                    why = "until held".into();
                    break;
                }
            }
        }
        let ran = done as f64 * 1000.0 / self.hz;
        let wall = t.elapsed().as_secs_f64();
        Ok(json!({
            "ran_ms": round(ran, 6),
            "ran_cycles": done,
            "ended": why,
            "until_value": met.flatten(),
            "wall_s": round(wall, 3),
            "times_real_time": if wall > 0.0 { round(ran / 1000.0 / wall, 2) } else { 0.0 },
            "status": self.status(),
        }))
    }

    /// Run one slice and take in what the firmware did.
    fn slice(&mut self, n: u64) {
        let now = self.chip.as_ref().map_or(0, board::Board::cycle);
        // The starter.
        if let Some(until) = self.crank_until {
            let rpm = self.chip.as_ref().and_then(board::Board::engine).map_or(0.0, |e| e.rpm);
            if now >= until || (rpm > CAUGHT_RPM && now > self.cycles(CRANK_MIN_MS)) {
                self.crank_until = None;
                self.event(if rpm > CAUGHT_RPM {
                    format!("the engine caught at {rpm:.0} rpm: starter off")
                } else {
                    "the engine did not start: starter off".into()
                });
            }
        }
        let cranking = self.power == Power::On && (self.starter_held || self.crank_until.is_some());
        if let Some(e) = self.chip.as_mut().and_then(board::Board::engine_mut) {
            e.controls.starter = cranking;
        }
        let after_run = self.power == Power::AfterRun;
        let stop = self.chip.as_mut().and_then(|c| c.run(n, after_run));
        self.collect();
        if let Some(stop) = stop {
            self.event(format!("the CPU stopped: {stop}"));
            self.power = Power::Stopped(stop);
            return;
        }
        let off = after_run && self.chip.as_ref().is_some_and(board::Board::powered_down);
        if off {
            let by = self.chip.as_ref().map_or("its own power-down", board::Board::power_down_cause);
            self.take_state();
            self.power = Power::Off;
            self.event(format!("the controller powered down ({by}); its state is kept for the next key on"));
        }
    }

    fn collect(&mut self) {
        let ms = self.ms();
        let boot = self.boots;
        let Some(chip) = self.chip.as_mut() else { return };
        let (writes, reads) = chip.take_watched();
        let watch = &self.watch;
        let kept =
            |a: &Access, read: bool| watch.iter().any(|(&(at, r), &n)| r == read && a.addr < at.wrapping_add(n) && at < a.addr.wrapping_add(u32::from(a.size)));
        let mut new: Vec<(Access, bool)> =
            writes.into_iter().filter(|a| kept(a, false)).map(|a| (a, false)).chain(reads.into_iter().filter(|a| kept(a, true)).map(|a| (a, true))).collect();
        new.sort_by_key(|(a, _)| a.cycle);
        for (a, read) in new {
            if self.hits.len() == WATCH_KEPT {
                self.hits.pop_front();
                self.hits_dropped += 1;
            }
            self.hits.push_back(Hit { ms, boot, a, read });
        }
        match chip {
            board::Board::Cpu32(r) => {
                for f in r.take_sent() {
                    if let Some(h) = self.heard.as_mut() {
                        h.push(f.clone());
                    }
                    self.j1850_sent += 1;
                    self.j1850_last = f;
                }
            }
            board::Board::Sh(sim) => {
                let n = sim.chip.borrow().can.len();
                for k in 0..n {
                    for f in sim.take_sent(k) {
                        let at = f.cycle as f64 * 1000.0 / CPU_HZ as f64;
                        let s = self.can_sent.entry((k, f.id)).or_default();
                        if s.count == 0 {
                            s.first_ms = at;
                        }
                        s.count += 1;
                        s.last = f.data;
                        s.last_ms = at;
                    }
                    sim.chip.borrow_mut().can[k].dropped.clear();
                }
                // Frames meant for a diagnostic wire nobody holds here.
                for b in &self.buses {
                    if b.borrow().wire {
                        b.borrow_mut().take_for_wire();
                    }
                }
                let mut c = sim.chip.borrow_mut();
                let new = c.pin_events.saturating_sub(self.pins_seen) as usize;
                self.pins_seen = c.pin_events;
                let from = c.pin_log.len().saturating_sub(new);
                for e in c.pin_log.iter().skip(from) {
                    let p = self.pin_stats.entry(e.pin.clone()).or_default();
                    p.high = e.high;
                    p.changes += 1;
                    if let Some(at) = self.rose.insert(e.pin.clone(), e.cycle) {
                        let w = Some((e.cycle - at) as f64 * 1000.0 / CPU_HZ as f64);
                        if e.high { p.last_low_ms = w } else { p.last_high_ms = w }
                    }
                }
                if c.pin_log.len() > 10_000 {
                    let d = c.pin_log.len() - 10_000;
                    c.pin_log.drain(..d);
                }
            }
        }
    }

    fn status(&self) -> Value {
        let chip = self.chip.as_ref();
        let engine = chip.and_then(board::Board::engine).map(|e| {
            json!({
                "rpm": round(e.rpm, 1),
                "plate": round(e.plate, 4),
                "cranking": e.controls.starter,
                "combustions": e.log.combustions,
                "misfires": e.log.misfires,
            })
        });
        let gearbox = match chip {
            Some(board::Board::Cpu32(r)) => r.drivetrain.as_ref().map(|d| {
                let (on, duty) = r.transmission_outputs();
                let names = d.spec.transmission.solenoids.as_ref().map(|s| s.names.clone()).unwrap_or_default();
                json!({
                    "transmission": d.spec.transmission.name,
                    "lever": d.lever,
                    "levers": r.levers(),
                    "gear": d.gear,
                    "shifting": d.shifting(),
                    "solenoids": names.into_iter().zip(on).map(|(n, o)| json!({ "name": n, "on": o })).collect::<Vec<_>>(),
                    "converter_duty": round(duty, 3),
                    "speed_kmh": round(d.speed_kmh(), 2),
                    "output_rpm": round(d.output_rpm, 1),
                    "turbine_rpm": round(d.turbine_rpm, 1),
                })
            }),
            _ => None,
        };
        let ram: Vec<Value> = self
            .rig
            .iter()
            .flat_map(|r| &r.ram)
            .map(|x| json!({ "name": x.name, "value": chip.and_then(|c| x.read(|a| c.peek(a))), "unit": x.unit }))
            .collect();
        json!({
            "controller": self.rig.as_ref().map(|r| r.controller.clone()),
            "software": self.rig.as_ref().and_then(|r| r.software.clone()),
            "cpu": self.rig.as_ref().map_or(rig::Chip::Sh7058, |r| r.cpu),
            "vehicle": self.vehicle,
            "power": self.power.name(),
            "boots": self.boots,
            "ms": round(self.ms(), 3),
            "controls": self.controls,
            "lever": self.lever,
            "brake": self.drive.brake,
            "engine": engine,
            "gearbox": gearbox,
            "ram": ram,
            "analog_set": self.analog.iter().map(|((ch, p), v)| json!({ "channel": ch, "position": p, "value": v })).collect::<Vec<_>>(),
            "holds": self.holds.iter().map(|h| json!({ "address": hex(h.address), "mask": h.mask, "value": h.value })).collect::<Vec<_>>(),
            "watched_writes": self.hits.len(),
            "events": self.events.iter().rev().take(10).rev().collect::<Vec<_>>(),
        })
    }

    fn read(&mut self, a: &ReadArgs) -> Result<Value, String> {
        let chip = self.chip.as_ref();
        let mut memory = Vec::new();
        for m in &a.memory {
            let at = m.address.u32()?;
            if let Some(len) = m.length {
                let bytes: String = (0..len).map(|i| chip.and_then(|c| c.peek(at.wrapping_add(i))).map_or("--".into(), |b| format!("{b:02x}"))).collect();
                memory.push(json!({ "address": hex(at), "bytes": bytes }));
                continue;
            }
            let size = m.size.unwrap_or(1);
            if ![1, 2, 4].contains(&size) {
                return Err(format!("memory {}: size 1, 2 or 4, or a length", hex(at)));
            }
            let raw = chip.and_then(|c| read_value(c, at, size, m.signed));
            let value = raw.map(|v| v * m.scale.unwrap_or(1.0) + m.offset.unwrap_or(0.0));
            memory.push(json!({ "address": hex(at), "size": size, "raw": raw, "value": value }));
        }
        let all: Option<Vec<String>> = a.named.then(|| self.rig.iter().flat_map(|r| r.ram.iter().map(|x| x.name.clone())).collect());
        let named: Vec<Value> = match all.as_ref().or(a.names.as_ref()) {
            None => Vec::new(),
            Some(names) => {
                let rig = self.rig.as_ref();
                names
                    .iter()
                    .map(|n| match rig.and_then(|r| r.ram.iter().find(|x| &x.name == n)) {
                        Some(x) => Ok(json!({ "name": n, "value": chip.and_then(|c| x.read(|a| c.peek(a))), "unit": x.unit })),
                        None => Err(format!("names: '{n}' is not one of the software's named RAM values")),
                    })
                    .collect::<Result<_, _>>()?
            }
        };
        let since = a.watched_since_ms;
        let watched: Vec<Value> = self
            .hits
            .iter()
            .filter(|h| since.is_none_or(|s| h.ms > s) && (since.is_none() || h.boot == self.boots))
            .map(|h| json!({ "ms": round(h.ms, 3), "boot": h.boot, "access": if h.read { "read" } else { "write" }, "pc": hex(h.a.pc), "address": hex(h.a.addr), "size": h.a.size, "value": hex(h.a.value) }))
            .collect();
        let mut out = json!({
            "status": self.status(),
            "ms": round(self.ms(), 3),
            "boots": self.boots,
            "memory": memory,
            "named": named,
            "watched": watched,
            "watched_dropped": self.hits_dropped,
        });
        if a.pins {
            out["pins"] = json!(self.pin_stats.iter().map(|(n, p)| json!({ "pin": n, "high": p.high, "changes": p.changes, "last_high_ms": p.last_high_ms.map(|x| round(x, 4)), "last_low_ms": p.last_low_ms.map(|x| round(x, 4)) })).collect::<Vec<_>>());
        }
        if a.can {
            out["can_sent"] = json!(
                self.can_sent
                    .iter()
                    .map(|((k, id), s)| json!({
                        "controller": k,
                        "id": format!("{id:#05x}"),
                        "count": s.count,
                        "period_ms": if s.count > 1 { Some(round((s.last_ms - s.first_ms) / (s.count - 1) as f64, 3)) } else { None },
                        "last": patina_core::hex::compact(&s.last),
                    }))
                    .collect::<Vec<_>>()
            );
            out["j1850_sent"] = json!({ "count": self.j1850_sent, "last": patina_core::hex::compact(&self.j1850_last) });
            out["buses"] = json!(self.buses.iter().map(|b| {
                let v = b.borrow().view();
                json!({
                    "name": v.name,
                    "nodes": v.nodes.iter().map(|n| json!({ "name": n.name, "kind": n.kind, "connected": n.connected, "sent": n.sent, "heard": n.heard, "status": n.status })).collect::<Vec<_>>(),
                    "traffic": v.traffic.iter().map(|(id, t)| json!({ "id": format!("{id:#05x}"), "from": t.from, "count": t.count, "period_ms": round(t.period_ms, 2), "last": patina_core::hex::compact(&t.last) })).collect::<Vec<_>>(),
                })
            }).collect::<Vec<_>>());
        }
        if a.registers || a.mailboxes || a.interrupts {
            match chip {
                Some(board::Board::Sh(s)) => {
                    let v = inside_sh(s, a.registers, a.mailboxes, a.interrupts);
                    if let Some(o) = v.as_object() {
                        for (k, x) in o {
                            out[k] = x.clone();
                        }
                    }
                }
                Some(board::Board::Cpu32(r)) => {
                    if a.mailboxes {
                        return Err("mailboxes: a CAN controller's (SH7058 boards); this board talks J1850".into());
                    }
                    if a.registers {
                        out["registers"] = registers_cpu32(&r.machine);
                    }
                    if a.interrupts {
                        out["interrupts"] = json!(r.machine.taken.iter().map(|(v, n)| json!({ "vector": v, "count": n })).collect::<Vec<_>>());
                    }
                }
                None => {}
            }
        }
        if a.cylinders {
            out["firings"] = json!(chip.and_then(board::Board::engine).map(|e| {
                e.log
                    .firings
                    .iter()
                    .rev()
                    .take(2 * e.spec.firing_order.len().max(1))
                    .rev()
                    .map(|f| {
                        json!({
                            "ms": round(f.cycle as f64 * 1000.0 / self.hz, 3),
                            "cylinder": f.cylinder,
                            "advance_deg": round(f.advance, 2),
                            "dwell_ms": round(f.dwell_ms, 3),
                            "fuel_mg": round(f.fuel_mg, 3),
                            "air_mg": round(f.air_mg, 1),
                            "lambda": f.lambda.is_finite().then(|| round(f.lambda, 3)),
                            "work_j": round(f.work_j, 1),
                        })
                    })
                    .collect::<Vec<_>>()
            }));
        }
        if let Some(mut p) = a.engine.clone() {
            let (engine, burns) = engine_extras(chip.and_then(board::Board::engine), &mut p);
            out["engine"] = engine.unwrap_or(Value::Null);
            out["burns"] = burns.unwrap_or(Value::Null);
            out["probes_after"] = json!(p.after);
            out["last_firing"] = json!(last_firing(chip.and_then(board::Board::engine)));
        }
        Ok(out)
    }
}

/// An SH7058 board seen from inside: the CPU's registers, the CAN controllers' mailboxes in
/// use, the interrupts taken (each when asked).
pub(crate) fn inside_sh(sim: &Sim, registers: bool, mailboxes: bool, interrupts: bool) -> Value {
    let m = &sim.machine;
    let mut out = json!({});
    if registers {
        let mut r = serde_json::Map::new();
        for (i, v) in m.r.iter().enumerate() {
            r.insert(format!("r{i}"), json!(hex(*v)));
        }
        for (n, v) in [("pc", m.pc), ("pr", m.pr), ("sr", m.sr), ("gbr", m.gbr), ("vbr", m.vbr), ("mach", m.mach), ("macl", m.macl)] {
            r.insert(n.into(), json!(hex(v)));
        }
        out["registers"] = Value::Object(r);
        out["asleep"] = json!(m.asleep());
    }
    if mailboxes {
        let chip = sim.chip.borrow();
        out["mailboxes"] = json!((0..chip.can.len())
            .map(|k| json!({
                "controller": k,
                "boxes": chip.mailboxes(k).filter(|b| b.1 != 0).map(|(n, id, mbc)| json!({ "mailbox": n, "id": format!("{id:#05x}"), "config": mbc, "receives": mbc != 0 })).collect::<Vec<_>>(),
            }))
            .collect::<Vec<_>>());
    }
    if interrupts {
        out["interrupts"] = json!(m.taken.iter().map(|(v, n)| json!({ "vector": v, "count": n })).collect::<Vec<_>>());
    }
    out
}

fn registers_cpu32(m: &patina_re::cpu32::emu::Machine) -> Value {
    let mut r = serde_json::Map::new();
    for (i, d) in m.d.iter().enumerate() {
        r.insert(format!("d{i}"), json!(hex(*d)));
    }
    for (i, a) in m.a.iter().enumerate() {
        r.insert(format!("a{i}"), json!(hex(*a)));
    }
    r.insert("pc".into(), json!(hex(m.pc)));
    r.insert("sr".into(), json!(format!("{:#06x}", m.sr)));
    r.insert("vbr".into(), json!(hex(m.vbr)));
    Value::Object(r)
}

/// A big-endian value of `size` bytes at `at`.
fn read_value(c: &board::Board, at: u32, size: u8, signed: bool) -> Option<f64> {
    let mut v: u32 = 0;
    for i in 0..u32::from(size) {
        v = v << 8 | u32::from(c.peek(at.wrapping_add(i))?);
    }
    Some(if signed {
        match size {
            1 => f64::from(v as u8 as i8),
            2 => f64::from(v as u16 as i16),
            _ => f64::from(v as i32),
        }
    } else {
        f64::from(v)
    })
}
