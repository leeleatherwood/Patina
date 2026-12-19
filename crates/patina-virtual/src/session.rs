//! A simulation session: a controller image on its rig, with its vehicle's buses, driven
//! step by step from code — the `drive` example and the engine's MCP tools — and copied whole
//! at any moment ([`Session::fork`]: a checkpoint to come back to, or to try something from).
//!
//! It runs as fast as the emulator goes, not paced to the clock (that is [`crate::car::Car`]).
//! What it shows each interval is a [`Line`]: the engine, the probes asked for (RAM and
//! register watches, writers of an address, registers at a pc, output pins, fault records),
//! and OBD answers gathered with ISO-TP flow control.
//!
//! Runs SH7058 rigs (the CPU32 rig has no fork yet).

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

use patina_core::GearReport;
use patina_defs::Library;
use patina_re::{
    Image,
    plant::engine::Controls,
    rig::{self, EcuState, Rig},
    sh::sh7058::board::{CPU_HZ, CanPeer, Sim, cycles},
};
use patina_sim::{Behaviors, Range};
use serde::Serialize;

use crate::vehicle::{self, Bus, Drive};

/// A start ([`Session::start`]) lets the starter go once the engine runs on its own above this
/// speed… (the simulated driver's habit, [I])
pub const CAUGHT_RPM: f64 = 500.0;
/// …not before it has cranked this long…
pub const CRANK_MIN_MS: f64 = 300.0;
/// …and gives up after this long (ms).
pub const CRANK_MAX_MS: f64 = 4000.0;

/// What the driver and the surroundings set: held until changed.
#[derive(Debug, Clone, PartialEq)]
pub struct Inputs {
    /// Accelerator 0–1 (unless `speed_kmh` drives it).
    pub pedal: f64,
    /// Brake 0–1.
    pub brake: f64,
    pub range: Range,
    /// Road grade, rise over run.
    pub grade: f64,
    /// Hold this road speed with the pedal (a simple driver); None: the pedal is `pedal`.
    pub speed_kmh: Option<f64>,
    pub coolant_c: f64,
    pub intake_c: f64,
    /// A leak in the EVAP system, mm² (None: the system's own).
    pub evap_leak_mm2: Option<f64>,
}

impl Default for Inputs {
    fn default() -> Inputs {
        Inputs {
            pedal: 0.0,
            brake: 0.0,
            range: Range::Park,
            grade: 0.0,
            speed_kmh: None,
            coolant_c: Controls::WARM_COOLANT_C,
            intake_c: Controls::WARM_INTAKE_C,
            evap_leak_mm2: None,
        }
    }
}

/// Changes to the inputs over a run, each from a time (ms after the run starts) on.
#[derive(Debug, Clone, Default)]
pub struct Schedule {
    pub pedal: Vec<(f64, f64)>,
    pub brake: Vec<(f64, f64)>,
    pub range: Vec<(f64, Range)>,
    pub grade: Vec<(f64, f64)>,
    /// A negative speed hands the pedal back.
    pub speed_kmh: Vec<(f64, f64)>,
    pub coolant_c: Vec<(f64, f64)>,
    pub intake_c: Vec<(f64, f64)>,
    /// A leak in the EVAP system, mm².
    pub evap_leak_mm2: Vec<(f64, f64)>,
    /// Port input bits held from a time on: (ms, data register, bits, levels).
    pub pins: Vec<(f64, u32, u16, u16)>,
}

/// The latest entry of `s` at or before `t`.
fn latest<T: Copy>(s: &[(f64, T)], t: f64) -> Option<T> {
    s.iter().filter(|(from, _)| *from <= t).max_by(|a, b| a.0.total_cmp(&b.0)).map(|x| x.1)
}

impl Schedule {
    fn apply(&self, inputs: &mut Inputs, t: f64) {
        if let Some(v) = latest(&self.pedal, t) {
            inputs.pedal = v;
        }
        if let Some(v) = latest(&self.brake, t) {
            inputs.brake = v;
        }
        if let Some(v) = latest(&self.range, t) {
            inputs.range = v;
        }
        if let Some(v) = latest(&self.grade, t) {
            inputs.grade = v;
        }
        if let Some(v) = latest(&self.speed_kmh, t) {
            inputs.speed_kmh = (v >= 0.0).then_some(v);
        }
        if let Some(v) = latest(&self.coolant_c, t) {
            inputs.coolant_c = v;
        }
        if let Some(v) = latest(&self.intake_c, t) {
            inputs.intake_c = v;
        }
        if let Some(v) = latest(&self.evap_leak_mm2, t) {
            inputs.evap_leak_mm2 = Some(v);
        }
    }
}

/// What to look at on each line.
#[derive(Debug, Clone, Default)]
pub struct Probes {
    /// RAM or on-chip registers (address, bytes).
    pub watch: Vec<(u32, u8)>,
    /// Fault records that changed (needs the software's `faults`).
    pub records: bool,
    /// Output pins that changed (not the injectors' and coils').
    pub pins: bool,
    /// Bytes whose writes, and bytes whose reads, each line reports with the instruction.
    pub writes: BTreeSet<u32>,
    pub reads: BTreeSet<u32>,
}

/// One line of a run: the state at its end and what the probes saw in its interval.
#[derive(Debug, Clone, Serialize)]
pub struct Line {
    /// Emulated time since reset, ms.
    pub ms: f64,
    pub rpm: f64,
    /// The starter is turning.
    pub cranking: bool,
    pub pedal: f64,
    pub plate: f64,
    /// The throttle motor's net duty, −1..1.
    pub throttle_duty: f64,
    /// The last firing's lambda (a fuel cut's air reads high), advance and air.
    pub lambda: Option<f64>,
    pub advance: Option<f64>,
    pub air_mg: Option<f64>,
    /// Load on the crank from the buses' nodes (a converter), N·m.
    pub load_nm: f64,
    /// Road speed as the vehicle's nodes publish it.
    pub speed_kmh: Option<f64>,
    /// Cam phasers: advance (crank degrees) and solenoid duty.
    pub cams: Vec<(f64, f64)>,
    /// Oxygen stored in each catalyst, mg.
    pub o2_stored: Vec<f64>,
    /// The EVAP system: its vapour space's pressure (kPa, absolute), its purge and vent
    /// valves' openings (0–1).
    pub evap: Option<(f64, f64, f64)>,
    /// The behaviour nodes' state lines (a transmission's gear, speed, converter).
    pub nodes: Vec<String>,
    pub watch: Vec<Watched>,
    pub records: Vec<RecordChange>,
    pub writes: Vec<Wrote>,
    pub reads: Vec<Wrote>,
    pub stops: Vec<Stopped>,
    pub pins: Vec<PinActivity>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Watched {
    pub address: u32,
    pub size: u8,
    pub value: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct RecordChange {
    pub record: u32,
    /// Its trouble code, from the software's code table.
    pub code: Option<String>,
    pub from: u32,
    pub to: u32,
}

/// The last value an instruction wrote to a written-watched address in the interval.
#[derive(Debug, Clone, Serialize)]
pub struct Wrote {
    pub address: u32,
    pub pc: u32,
    /// The last value written (or read) there by that instruction in the interval.
    pub value: u32,
    /// How many times in the interval.
    pub count: u32,
}

/// The registers the last time a stop address was reached in the interval.
#[derive(Debug, Clone, Serialize)]
pub struct Stopped {
    pub pc: u32,
    pub r: [u32; 16],
    pub pr: u32,
}

/// An output pin's changes in the interval: a busy one as its count and share of time high,
/// a quiet one (four changes or fewer) as each change.
#[derive(Debug, Clone, Serialize)]
pub struct PinActivity {
    pub pin: String,
    pub changes: u64,
    pub high_share: f64,
    /// (ms, high) for each of up to four changes.
    pub first: Vec<(f64, bool)>,
}

/// MonitorStatus from OBD mode 01 PID 01 (bytes A–D).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MonitorStatus {
    pub mil: bool,
    pub codes: u8,
    /// Supported monitors not complete.
    pub not_ready: Vec<String>,
}

impl MonitorStatus {
    pub fn from_pid01(b: &[u8]) -> Option<MonitorStatus> {
        let r = patina_obd::readiness::decode(b.get(..4)?);
        let not_ready = r.monitors.iter().filter(|m| m.supported && !m.complete).map(|m| m.name.to_string()).collect();
        Some(MonitorStatus { mil: r.mil, codes: r.dtc_count, not_ready })
    }
}

/// A mode 03 / 07 / 0A answer's codes ("P0455").
pub fn codes_of(answer: &[u8]) -> Vec<String> {
    match answer {
        [0x43 | 0x47 | 0x4a, n, rest @ ..] => {
            rest.chunks(2).take(usize::from(*n)).filter(|c| c.len() == 2).map(|c| patina_core::dtc::text(u16::from_be_bytes([c[0], c[1]]))).collect()
        }
        _ => Vec::new(),
    }
}

/// A pin's changes in an interval: how many, the cycles it was high, the first few (cycle,
/// level).
type Changes = (u64, u64, Vec<(u64, bool)>);

/// Output pin activity in the current interval.
#[derive(Debug, Clone, Default)]
struct PinTracker {
    seen: u64,
    /// pin → (changes, cycles high, first changes).
    activity: BTreeMap<String, Changes>,
    /// pin → (level, since cycle).
    level: BTreeMap<String, (bool, u64)>,
    start: u64,
}

/// A controller image running on its rig with its vehicle around it.
pub struct Session {
    pub rig: Rig,
    image: Image,
    pub sim: Sim,
    /// The vehicle's buses, also the board's CAN peers (in the same order).
    pub buses: Vec<Rc<RefCell<Bus>>>,
    pub inputs: Inputs,
    pub probes: Probes,
    /// Port input bits held: data register → (bits, levels), applied as set.
    drive: Option<Drive>,
    /// The speed-holding driver's integral.
    held: f64,
    /// The starter turns until this cycle.
    crank_until: u64,
    /// A start by [`Session::start`]: the starter lets go once the engine runs on its own
    /// (above [`CAUGHT_RPM`], not before this cycle).
    release_after: Option<u64>,
    isotp: patina_obd::isotp::Listener,
    pins: PinTracker,
    records: Vec<u32>,
    /// Frames heard on the diagnostic wire during an [`Session::exchange`]: (ms, id, data).
    heard: Option<Vec<(f64, u16, Vec<u8>)>>,
}

impl Session {
    /// `image` on the rig that identifies it, booted from reset with `state` (EEPROM and
    /// RAM, [`EcuState::default`] for a fresh unit), in vehicle `vehicle` (None: the
    /// controller alone), the starter turning for its first 1.5 s.
    pub fn open(
        lib: &Library,
        behaviors: &Behaviors,
        image: Image,
        vehicle: Option<&str>,
        state: &EcuState,
        gear_report: Option<GearReport>,
    ) -> Result<Session, String> {
        let rig = rig::for_image(lib, &image.bytes)?;
        if rig.cpu != patina_re::rig::Chip::Sh7058 {
            return Err(format!("{} runs on an {}: sessions run SH7058 rigs", rig.controller, rig.cpu));
        }
        let buses = match vehicle {
            Some(v) => vehicle::build_with(lib, behaviors, v, &rig, gear_report)?.buses,
            None => Vec::new(),
        };
        let buses: Vec<Rc<RefCell<Bus>>> = buses.into_iter().map(|b| Rc::new(RefCell::new(b))).collect();
        let mut sim = rig.start(&image, state)?;
        if sim.engine.is_none() {
            return Err(format!("{}: no engine is wired to this rig", rig.controller));
        }
        for b in &buses {
            sim.peers.push(Box::new(b.clone()));
        }
        let inputs = Inputs::default();
        if let Some(e) = sim.engine.as_mut() {
            e.controls = Controls { coolant_c: inputs.coolant_c, intake_c: inputs.intake_c, starter: true, ..Controls::default() };
        }
        let crank_until = sim.machine.cycle + cycles(1500.0);
        let pins = PinTracker { seen: sim.chip.borrow().pin_events, start: sim.machine.cycle, ..PinTracker::default() };
        let mut s = Session {
            rig,
            image,
            sim,
            buses,
            inputs,
            probes: Probes::default(),
            drive: None,
            held: 0.0,
            crank_until,
            release_after: None,
            isotp: patina_obd::isotp::Listener::default(),
            pins,
            records: Vec::new(),
            heard: None,
        };
        s.records = s.read_records();
        Ok(s)
    }

    /// A copy of the whole session as it is now — the board, the engine, the vehicle's buses,
    /// the inputs and probes — that runs on independently (a checkpoint).
    pub fn fork(&self) -> Result<Session, String> {
        let buses: Vec<Rc<RefCell<Bus>>> = self.buses.iter().map(|b| b.borrow().fork().map(|b| Rc::new(RefCell::new(b)))).collect::<Result<_, _>>()?;
        let peers: Vec<Box<dyn CanPeer>> = buses.iter().map(|b| Box::new(b.clone()) as Box<dyn CanPeer>).collect();
        let sim = self.sim.fork(peers)?;
        Ok(Session {
            rig: self.rig.clone(),
            image: self.image.clone(),
            sim,
            buses,
            inputs: self.inputs.clone(),
            probes: self.probes.clone(),
            drive: self.drive,
            held: self.held,
            crank_until: self.crank_until,
            release_after: self.release_after,
            isotp: self.isotp.clone(),
            pins: self.pins.clone(),
            records: self.records.clone(),
            heard: None,
        })
    }

    /// Let the starter go (at once, before the 1.5 s it turns after [`Session::open`]): key
    /// on, engine stopped, as for protocol work or reprogramming.
    pub fn stop_cranking(&mut self) {
        self.crank_until = self.sim.machine.cycle;
        self.release_after = None;
        if let Some(e) = self.sim.engine.as_mut() {
            e.controls.starter = false;
        }
    }

    /// Emulated time since reset, ms.
    pub fn ms(&self) -> f64 {
        self.sim.machine.cycle as f64 * 1000.0 / CPU_HZ as f64
    }

    /// Turn the starter for `ms` from now (as a driver holding the key at start): the
    /// first start, or a restart after a stall.
    pub fn crank(&mut self, ms: f64) {
        self.crank_until = self.sim.machine.cycle.saturating_add(cycles(ms));
        self.release_after = None;
        if let Some(e) = self.sim.engine.as_mut() {
            e.controls.starter = true;
        }
    }

    /// Start the engine as a driver does: crank until it runs on its own (above
    /// [`CAUGHT_RPM`], after at least [`CRANK_MIN_MS`]) or [`CRANK_MAX_MS`] pass. A restart
    /// after a stall, with the key still on.
    pub fn start(&mut self) {
        self.crank(CRANK_MAX_MS);
        self.release_after = Some(self.sim.machine.cycle + cycles(CRANK_MIN_MS));
    }

    /// Hold the starter on (until [`Session::stop_cranking`]).
    pub fn hold_starter(&mut self) {
        self.crank(f64::INFINITY);
    }

    /// Whether the starter is turning.
    pub fn cranking(&self) -> bool {
        self.sim.machine.cycle < self.crank_until
    }

    /// Keep every write of `address` (shown on each line: the instructions and the values).
    pub fn watch_writes(&mut self, address: u32) {
        self.probes.writes.insert(address);
        self.sim.machine.watch.insert(address);
    }

    /// Report each read of `address` on the lines, with the instruction that made it (device
    /// registers too, as the code reads them).
    pub fn watch_reads(&mut self, address: u32) {
        self.probes.reads.insert(address);
        self.sim.machine.watch.insert(address);
        self.sim.machine.watch_reads = true;
    }

    /// Stop reporting the accesses `watch_writes` and `watch_reads` asked for.
    pub fn unwatch(&mut self) {
        self.probes.writes.clear();
        self.probes.reads.clear();
        self.sim.machine.watch.clear();
        self.sim.machine.watch_reads = false;
        self.sim.machine.watched.clear();
        self.sim.machine.watched_reads.clear();
    }

    /// Stop at `pc` each time it is reached and show the registers (on each line, the last).
    pub fn stop_at(&mut self, pc: u32) {
        self.sim.machine.stop_at.insert(pc);
    }

    /// Hold port input bits (as a switch wired to them would): `bits` of data register `dr`
    /// at `levels`.
    pub fn hold_pins(&mut self, dr: u32, bits: u16, levels: u16) {
        let mut chip = self.sim.chip.borrow_mut();
        let (m, l) = chip.pins.get(&dr).copied().unwrap_or((0, 0));
        chip.pins.insert(dr, (m | bits, (l & !bits) | (levels & bits)));
    }

    /// Read memory or an on-chip register (0xFFFFE400 up), big-endian.
    pub fn peek(&self, address: u32, size: u8) -> u32 {
        if address >= 0xffff_e400 { self.sim.chip.borrow().io.get(address, size) } else { self.sim.machine.peek(address, size).unwrap_or(0) }
    }

    /// Bytes of memory from `from` (unset memory reads as the fill).
    pub fn dump(&self, from: u32, len: u32) -> Vec<u8> {
        (from..from.saturating_add(len)).map(|a| self.sim.machine.peek(a, 1).unwrap_or(0) as u8).collect()
    }

    /// Every fault record's raw value (empty without the software's `faults`).
    pub fn read_records(&self) -> Vec<u32> {
        let Some(f) = &self.rig.faults else { return Vec::new() };
        (0..f.count).map(|n| f.record(n, |a| self.sim.machine.peek(a, 1).map(|v| v as u8)).unwrap_or(0)).collect()
    }

    /// The fault records that are not clear, with their codes.
    pub fn faults(&self) -> Vec<RecordChange> {
        let codes = self.rig.faults.as_ref();
        self.read_records()
            .into_iter()
            .enumerate()
            .filter(|(_, v)| *v != 0)
            .map(|(n, v)| RecordChange { record: n as u32, code: codes.and_then(|f| f.code(&self.image.bytes, n as u32)), from: 0, to: v })
            .collect()
    }

    /// One step of `step_ms`: inputs applied, the board run, the answers and pins gathered.
    /// Stops (`stop_at`) are collected in `stops`; any other stop is an error.
    fn advance(&mut self, step_ms: f64, stops: &mut BTreeMap<u32, Stopped>) -> Result<(), String> {
        let d = Drive { range: self.inputs.range, brake: self.inputs.brake, grade: self.inputs.grade };
        if self.drive != Some(d) {
            d.switches(&mut self.sim);
            for b in &self.buses {
                b.borrow_mut().drive(&d);
            }
            self.drive = Some(d);
        }
        let pedal = match self.inputs.speed_kmh {
            Some(target) => {
                let v = self.speed_kmh().unwrap_or(0.0);
                let err = target - v;
                self.held = (self.held + 0.0004 * err * step_ms / 100.0).clamp(0.0, 0.6);
                if target == 0.0 { 0.0 } else { (self.held + 0.03 * err).clamp(0.0, 1.0) }
            }
            None => {
                self.held = 0.0;
                self.inputs.pedal
            }
        };
        if let (Some(after), Some(e)) = (self.release_after, self.sim.engine.as_ref())
            && self.sim.machine.cycle >= after
            && e.rpm > CAUGHT_RPM
        {
            self.stop_cranking();
        }
        let cranking = self.sim.machine.cycle < self.crank_until;
        if let Some(e) = self.sim.engine.as_mut() {
            e.controls.pedal = pedal;
            e.controls.coolant_c = self.inputs.coolant_c;
            e.controls.intake_c = self.inputs.intake_c;
            e.controls.evap_leak_mm2 = self.inputs.evap_leak_mm2;
            if !cranking {
                e.controls.starter = false;
            }
        }
        let end = self.sim.machine.cycle + cycles(step_ms);
        while self.sim.machine.cycle < end {
            if let Some(s) = self.sim.run(end - self.sim.machine.cycle) {
                let m = &self.sim.machine;
                if !m.stop_at.contains(&m.pc) {
                    return Err(format!("the board stopped at {:.1} ms: {s:?}", self.ms()));
                }
                stops.insert(m.pc, Stopped { pc: m.pc, r: m.r, pr: m.pr });
            }
        }
        // The diagnostic controller's frames, and the buses' to the wire: OBD answers.
        let mut frames: Vec<(u16, Vec<u8>)> = self.sim.take_sent(self.rig.diagnostic_can).into_iter().map(|f| (f.id, f.data)).collect();
        for b in &self.buses {
            frames.extend(b.borrow_mut().take_for_wire());
        }
        if let Some(h) = self.heard.as_mut() {
            let ms = self.sim.machine.cycle as f64 * 1000.0 / patina_re::sh::sh7058::board::CPU_HZ as f64;
            h.extend(frames.iter().map(|(id, d)| (ms, *id, d.clone())));
        }
        for (id, data) in frames {
            if let Some(to) = self.isotp.take(id, &data) {
                self.send(to, &[0x30, 0, 0]);
            }
        }
        if self.probes.pins {
            self.track_pins();
        }
        Ok(())
    }

    fn track_pins(&mut self) {
        let chip = self.sim.chip.borrow();
        let new = chip.pin_events.saturating_sub(self.pins.seen) as usize;
        self.pins.seen = chip.pin_events;
        let engine_pins: Vec<&String> = self.sim.engine.as_ref().map(|e| e.spec.injectors.iter().chain(e.spec.spark.iter()).collect()).unwrap_or_default();
        let start = self.pins.start;
        for ev in chip.pin_log.iter().skip(chip.pin_log.len().saturating_sub(new)) {
            if engine_pins.contains(&&ev.pin) {
                continue;
            }
            let (level, since) = self.pins.level.get(&ev.pin).copied().unwrap_or((false, start));
            let a = self.pins.activity.entry(ev.pin.clone()).or_default();
            if level {
                a.1 += ev.cycle.saturating_sub(since.max(start));
            }
            a.0 += 1;
            if a.0 <= 4 {
                a.2.push((ev.cycle, ev.high));
            }
            self.pins.level.insert(ev.pin.clone(), (ev.high, ev.cycle));
        }
    }

    /// A frame onto the diagnostic wire (as [`Session::send`]), then run in 10 ms steps until a
    /// frame comes back with an identifier `answer` accepts, or `wait_ms` passes. Gives every
    /// frame heard on the wire meanwhile, with its emulated time (ms since reset).
    pub fn exchange(&mut self, id: u16, data: &[u8], wait_ms: f64, answer: impl Fn(u16) -> bool) -> Result<Vec<(f64, u16, Vec<u8>)>, String> {
        self.heard = Some(Vec::new());
        self.send(id, data);
        let mut stops = BTreeMap::new();
        let mut t = 0.0;
        let r = loop {
            if t >= wait_ms {
                break Ok(());
            }
            if let Err(e) = self.advance(10.0, &mut stops) {
                break Err(e);
            }
            t += 10.0;
            if self.heard.as_ref().is_some_and(|h| h.iter().any(|f| answer(f.1))) {
                break Ok(());
            }
        };
        let heard = self.heard.take().unwrap_or_default();
        r.map(|()| heard)
    }

    /// A frame onto the diagnostic wire (padded to 8 bytes), as a scan tool sends it.
    pub fn send(&mut self, id: u16, data: &[u8]) {
        let mut f = data.to_vec();
        f.resize(8, 0x55);
        if let Some(b) = self.buses.iter().find(|b| b.borrow().wire) {
            b.borrow_mut().from_wire(id, f);
        } else {
            let at = self.sim.machine.cycle;
            self.sim.chip.borrow_mut().receive(self.rig.diagnostic_can, patina_re::sh::sh7058::chip::CanFrame { cycle: at, id, data: f });
        }
    }

    /// Road speed as the vehicle's nodes publish it.
    pub fn speed_kmh(&self) -> Option<f64> {
        self.buses.iter().find_map(|b| b.borrow().signals().get(&patina_core::Sig::VehicleSpeed).copied())
    }

    /// Run for `ms` with the inputs changing as `schedule` says (times from now), a [`Line`]
    /// every `every` ms. Stops early, with what it has, if the board stops other than at a
    /// `stop_at` address.
    pub fn run(&mut self, ms: f64, every: f64, schedule: &Schedule) -> Result<Vec<Line>, String> {
        let every = every.max(1.0);
        // Short steps for the speed driver and OBD flow control.
        let step = every.min(100.0);
        let mut lines = Vec::new();
        let mut stops = BTreeMap::new();
        let mut t = 0.0;
        let mut next_line = every;
        while t < ms - 1e-9 {
            schedule.apply(&mut self.inputs, t);
            for &(from, dr, bits, levels) in &schedule.pins {
                if from <= t && from > t - step {
                    self.hold_pins(dr, bits, levels);
                }
            }
            let dt = step.min(ms - t);
            self.advance(dt, &mut stops)?;
            t += dt;
            if t + 1e-6 >= next_line || t >= ms - 1e-9 {
                next_line += every;
                lines.push(self.line(std::mem::take(&mut stops)));
            }
        }
        Ok(lines)
    }

    /// The line for now: the state, and what the probes saw since the last.
    fn line(&mut self, stops: BTreeMap<u32, Stopped>) -> Line {
        let touches = |set: &BTreeSet<u32>, a: &patina_re::sh::emu::Access| (a.addr..a.addr.wrapping_add(u32::from(a.size))).any(|x| set.contains(&x));
        let mut wrote: BTreeMap<(u32, u32), (u32, u32)> = BTreeMap::new();
        for w in self.sim.machine.watched.drain(..).filter(|w| touches(&self.probes.writes, w)) {
            let e = wrote.entry((w.addr, w.pc)).or_default();
            *e = (w.value, e.1 + 1);
        }
        let mut read: BTreeMap<(u32, u32), (u32, u32)> = BTreeMap::new();
        for w in self.sim.machine.watched_reads.drain(..).filter(|w| touches(&self.probes.reads, w)) {
            let e = read.entry((w.addr, w.pc)).or_default();
            *e = (w.value, e.1 + 1);
        }
        let watch = self.probes.watch.iter().map(|&(address, size)| Watched { address, size, value: self.peek(address, size) }).collect();
        let records = if self.probes.records {
            let now = self.read_records();
            let f = self.rig.faults.as_ref();
            let changed = self
                .records
                .iter()
                .zip(&now)
                .enumerate()
                .filter(|(_, (a, b))| a != b)
                .map(|(n, (a, b))| RecordChange { record: n as u32, code: f.and_then(|f| f.code(&self.image.bytes, n as u32)), from: *a, to: *b })
                .collect();
            self.records = now;
            changed
        } else {
            Vec::new()
        };
        let pins = if self.probes.pins {
            let now = self.sim.machine.cycle;
            let span = now.saturating_sub(self.pins.start).max(1);
            let start = self.pins.start;
            let out = std::mem::take(&mut self.pins.activity)
                .into_iter()
                .map(|(pin, (n, high, first))| {
                    let (level, since) = self.pins.level[&pin];
                    let high = high + if level { now - since.max(start) } else { 0 };
                    PinActivity {
                        pin,
                        changes: n,
                        high_share: high as f64 / span as f64,
                        first: first.iter().map(|(c, h)| (*c as f64 * 1000.0 / CPU_HZ as f64, *h)).collect(),
                    }
                })
                .collect();
            self.pins.start = now;
            out
        } else {
            Vec::new()
        };
        let speed_kmh = self.speed_kmh();
        let load_nm: f64 = self.buses.iter().map(|b| CanPeer::load_nm(&*b.borrow())).sum();
        let nodes = self.buses.iter().flat_map(|b| b.borrow().view().nodes.into_iter().filter(|n| n.kind == "behavior").map(|n| n.status.join(" "))).collect();
        let chip = self.sim.chip.borrow();
        let e = self.sim.engine.as_ref().expect("an engine (checked at open)");
        let last = e.log.firings.last();
        Line {
            ms: self.sim.machine.cycle as f64 * 1000.0 / CPU_HZ as f64,
            rpm: e.rpm,
            cranking: self.sim.machine.cycle < self.crank_until,
            pedal: e.controls.pedal,
            plate: e.plate,
            throttle_duty: e.spec.throttle_motor.map_or(0.0, |m| m.duty(&chip)),
            lambda: last.map(|f| f.lambda),
            advance: last.map(|f| f.advance),
            air_mg: last.map(|f| f.air_mg),
            load_nm,
            speed_kmh,
            cams: e.phases().into_iter().zip(e.spec.phasers.iter().map(|p| p.duty(&chip))).collect(),
            o2_stored: e.stored_oxygen().to_vec(),
            evap: e.evap(),
            nodes,
            watch,
            records,
            writes: wrote.into_iter().map(|((address, pc), (value, count))| Wrote { address, pc, value, count }).collect(),
            reads: read.into_iter().map(|((address, pc), (value, count))| Wrote { address, pc, value, count }).collect(),
            stops: stops.into_values().collect(),
            pins,
        }
    }

    /// Send an OBD request (a single frame: up to 7 bytes) to `to` — 0x7DF to all, 0x7E0 +
    /// n to one — and run on until the answers are in: for a physical request the first
    /// complete answer, for a functional one 150 ms after the last (or `timeout_ms` with
    /// none). The board runs meanwhile with the inputs as they are. Gives (responder,
    /// payload) pairs.
    pub fn obd(&mut self, to: u16, request: &[u8], timeout_ms: f64) -> Result<Vec<(u16, Vec<u8>)>, String> {
        if request.is_empty() || request.len() > 7 {
            return Err("an OBD request is 1 to 7 bytes (a single frame)".into());
        }
        self.isotp = patina_obd::isotp::Listener::default();
        let mut f = vec![request.len() as u8];
        f.extend_from_slice(request);
        self.send(to, &f);
        let mut stops = BTreeMap::new();
        let (mut t, mut quiet) = (0.0, 0.0);
        while t < timeout_ms {
            self.advance(10.0, &mut stops)?;
            t += 10.0;
            let waiting = self.isotp.waiting();
            if !self.isotp.done.is_empty() && !waiting {
                if to != 0x7df {
                    break;
                }
                quiet += 10.0;
                if quiet >= 150.0 {
                    break;
                }
            }
        }
        Ok(std::mem::take(&mut self.isotp.done))
    }

    /// The monitors over OBD (mode 01 PID 01) from the first module that answers.
    pub fn monitors(&mut self) -> Result<Option<MonitorStatus>, String> {
        let answers = self.obd(0x7df, &[0x01, 0x01], 1000.0)?;
        Ok(answers.iter().find_map(|(_, a)| match a.as_slice() {
            [0x41, 0x01, rest @ ..] => MonitorStatus::from_pid01(rest),
            _ => None,
        }))
    }

    /// Codes over OBD: mode 0x03 stored, 0x07 pending, 0x0A permanent; per responder.
    pub fn codes(&mut self, mode: u8) -> Result<Vec<(u16, Vec<String>)>, String> {
        Ok(self.obd(0x7df, &[mode], 1000.0)?.into_iter().map(|(id, a)| (id, codes_of(&a))).collect())
    }

    /// Turn the key off and run the after-run until the board loses power (or `limit_ms`):
    /// when it powered down, ms from reset, if it did.
    pub fn key_off(&mut self, limit_ms: f64) -> Result<Option<f64>, String> {
        self.sim.key_off();
        let limit = self.sim.machine.cycle + cycles(limit_ms);
        while self.sim.power_off_ms.is_none() && self.sim.machine.cycle < limit {
            if let Some(stop) = self.sim.run_powered(cycles(100.0)) {
                return Err(format!("stopped in the after-run: {stop:?}"));
            }
        }
        Ok(self.sim.power_off_ms)
    }

    /// The controller's EEPROM and RAM as they are now (save it after [`Session::key_off`]
    /// for the next drive).
    pub fn state(&self) -> EcuState {
        EcuState::of(&self.sim)
    }

    /// Addresses whose writes are kept, and stop addresses (for showing what is set).
    /// The bytes whose writes and reads are reported, and the stop addresses.
    pub fn traced(&self) -> (BTreeSet<u32>, BTreeSet<u32>, BTreeSet<u32>) {
        (self.probes.writes.clone(), self.probes.reads.clone(), self.sim.machine.stop_at.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isotp_gathers_a_multi_frame_answer_and_asks_for_the_rest() {
        let mut t = patina_obd::isotp::Listener::default();
        assert_eq!(t.take(0x7e8, &[0x10, 0x0a, 0x43, 0x04, 0x04, 0x55, 0x06, 0x05]), Some(0x7e0));
        assert_eq!(t.take(0x7e8, &[0x21, 0x06, 0x05, 0x01, 0x39, 0, 0, 0]), None);
        assert_eq!(t.done, vec![(0x7e8, vec![0x43, 0x04, 0x04, 0x55, 0x06, 0x05, 0x06, 0x05, 0x01, 0x39])]);
        assert_eq!(codes_of(&t.done[0].1), ["P0455", "P0605", "P0605", "P0139"]);
        assert_eq!(t.take(0x7e9, &[0x03, 0x41, 0x0d, 0x20, 0, 0, 0, 0]), None);
        assert_eq!(t.done[1], (0x7e9, vec![0x41, 0x0d, 0x20]));
        // Not an OBD responder: ignored.
        assert_eq!(t.take(0x1f9, &[0x10, 0x20]), None);
    }

    #[test]
    fn monitors_name_the_supported_incomplete_ones() {
        let m = MonitorStatus::from_pid01(&[0x82, 0x07, 0x65, 0x25]).expect("four bytes");
        assert!(m.mil);
        assert_eq!(m.codes, 2);
        assert_eq!(m.not_ready, ["Catalyst", "Evaporative system", "Oxygen sensor"]);
    }

    #[test]
    fn a_schedule_sets_each_input_from_its_time_on() {
        let s = Schedule {
            pedal: vec![(0.0, 0.1), (500.0, 0.3)],
            speed_kmh: vec![(200.0, 60.0), (800.0, -1.0)],
            range: vec![(100.0, Range::Drive)],
            ..Schedule::default()
        };
        let mut i = Inputs::default();
        s.apply(&mut i, 50.0);
        assert_eq!((i.pedal, i.range, i.speed_kmh), (0.1, Range::Park, None));
        s.apply(&mut i, 600.0);
        assert_eq!((i.pedal, i.range, i.speed_kmh), (0.3, Range::Drive, Some(60.0)));
        s.apply(&mut i, 900.0);
        assert_eq!(i.speed_kmh, None);
    }
}
