//! The car's thread: the emulator, its commands, paced to wall-clock time (or not), and what
//! it hands out.

use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, Sender, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

use patina_re::board::{Board, driven};
use patina_re::{Image, plant::engine::Controls, rig::EcuState, sh::sh7058::board::CPU_HZ};

use patina_sim::Range;

use super::CarSpec;
use super::report::{CarLog, Record};
use super::view::{CylinderState, Evap, GearboxView, PinState, Power, RamValue, Shift, Snapshot, Solenoid, stat};
use crate::session::{CAUGHT_RPM, CRANK_MAX_MS, CRANK_MIN_MS};
use crate::vehicle::{Bus, Drive};

/// Longest slice of emulated time run between polls, so frames and controls are picked up
/// promptly (ms).
pub(super) const SLICE_MS: f64 = 10.0;
/// The slice while a tester talks on the diagnostic wire: its frames reach the controller,
/// and the controller's answers leave, within about a millisecond of the controller's time.
/// With 10 ms slices an exchange can take 10–20 ms of it (a frame waits for the slice it
/// arrived in, the answer for the end of the next), more than the VK56DE ECM's boot loader
/// allows between a flow control and the next consecutive frame (it resets itself after about
/// 15 ms: KNOWLEDGE §2c).
const WIRE_SLICE_MS: f64 = 1.0;
/// How long after the tester's last frame the wire counts as busy (wall-clock).
const WIRE_BUSY: Duration = Duration::from_secs(2);
/// Further behind wall-clock time than this, the emulator drops the time it cannot make up
/// (and counts it as lag) rather than racing to catch up.
const MAX_BEHIND_MS: f64 = 250.0;

pub(super) enum Cmd {
    Frame(u16, Vec<u8>),
    J1850(Vec<u8>),
    Controls(Controls),
    Drive(Drive),
    Lever(String),
    Connect(String, bool),
    Key(bool),
    Start,
    Starter(bool),
    /// Write the controller's state, the inside view and the flight recorder to a folder.
    Capture(PathBuf, String, Sender<Result<Vec<PathBuf>, String>>),
    Log(Option<PathBuf>, Sender<Result<(), String>>),
    Quit,
}

pub(super) struct Runner {
    pub(super) spec: CarSpec,
    /// Emulated cycles per second of the rig's CPU.
    hz: f64,
    /// The buses (from the spec, or the controller's diagnostic one alone), attached to every
    /// boot's emulator: the other controllers outlive a power-down.
    pub(super) buses: Vec<Rc<RefCell<Bus>>>,
    image: Image,
    pub(super) sim: Option<Board>,
    pub(super) kept: EcuState,
    snap: Arc<Mutex<Snapshot>>,
    wire: Sender<(u16, Vec<u8>)>,
    wire_j1850: Sender<Vec<u8>>,
    pub(super) view: Snapshot,
    /// Crank until this cycle (or the engine runs).
    crank_until: Option<u64>,
    starter_held: bool,
    pins_seen: u64,
    /// Per pin: the cycle it last changed.
    rose: BTreeMap<String, u64>,
    /// The selector's position for a controller that shifts its own transmission.
    lever: String,
    /// Paced to wall-clock time (else as fast as it runs).
    paced: bool,
    pub(super) recorder: Arc<Mutex<VecDeque<Record>>>,
    /// The next record's time since boot, ms.
    pub(super) next_record_ms: f64,
    /// When a tester's frame last came in on the diagnostic wire.
    wire_heard: Option<Instant>,
    pub(super) log: Option<CarLog>,
}

impl Runner {
    pub(super) fn new(
        mut spec: CarSpec,
        snap: Arc<Mutex<Snapshot>>,
        wire: Sender<(u16, Vec<u8>)>,
        wire_j1850: Sender<Vec<u8>>,
        paced: bool,
        recorder: Arc<Mutex<VecDeque<Record>>>,
    ) -> Runner {
        let image = Image::new(spec.image.clone());
        let mut view = Snapshot { controls: spec.controls, vehicle: spec.vehicle.clone(), ..Snapshot::default() };
        let mut buses = std::mem::take(&mut spec.buses);
        let hz = spec.rig.board32.as_ref().map_or(CPU_HZ as f64, |b| b.ips);
        if spec.rig.board32.is_some() {
            // J1850 on the wire; the CAN buses of a vehicle do not reach this board.
            if spec.state_dir.is_some() && spec.rig.board32.as_ref().is_some_and(|b| b.kept_ram.is_empty()) {
                view.events.push("this board keeps no state between runs".into());
                spec.state_dir = None;
            }
            if !buses.is_empty() {
                view.events.push("a CPU32 board's data link is J1850: the vehicle's CAN buses are left out".into());
                buses.clear();
            }
            view.vehicle = None;
        } else if buses.is_empty() {
            buses.push(Bus::new("can", spec.rig.diagnostic_can, spec.rig.controller_name.clone()).with_wire());
        }
        let buses = buses.into_iter().map(|b| Rc::new(RefCell::new(b))).collect();
        let kept = match &spec.state_dir {
            Some(d) => EcuState::load(d).unwrap_or_else(|e| {
                view.events.push(format!("saved state not read: {e}"));
                EcuState::default()
            }),
            None => EcuState::default(),
        };
        if let Some(d) = &spec.state_dir {
            let what: Vec<&str> = [("EEPROM", kept.eeprom.is_some()), ("RAM", kept.ram.is_some()), ("reprogrammed flash", kept.flash.is_some())]
                .iter()
                .filter(|x| x.1)
                .map(|x| x.0)
                .collect();
            view.events.push(if what.is_empty() {
                format!("no saved state in {}: a new unit", d.display())
            } else {
                format!("{} from {}", what.join(" and "), d.display())
            });
        }
        Runner {
            spec,
            hz,
            buses,
            image,
            sim: None,
            kept,
            snap,
            wire,
            wire_j1850,
            view,
            crank_until: None,
            starter_held: false,
            pins_seen: 0,
            rose: BTreeMap::new(),
            lever: "P".into(),
            paced,
            recorder,
            next_record_ms: 0.0,
            wire_heard: None,
            log: None,
        }
    }

    /// Emulated cycles in `ms`.
    pub(super) fn cycles(&self, ms: f64) -> u64 {
        (ms * self.hz / 1000.0) as u64
    }

    pub(super) fn ms(&self, cycles: u64) -> f64 {
        cycles as f64 * 1000.0 / self.hz
    }

    pub(super) fn event(&mut self, e: String) {
        self.view.events.push(e);
        let n = self.view.events.len();
        if n > 20 {
            self.view.events.drain(..n - 20);
        }
    }

    /// Key on from cold: the board from reset with the state it kept.
    pub(super) fn boot(&mut self) {
        let started = if self.spec.rig.board32.is_some() {
            self.spec.rig.start32_with(&self.image, &self.kept).map(|r| Board::Cpu32(Box::new(r)))
        } else {
            self.spec.rig.start(&self.image, &self.kept).map(|mut sim| {
                for b in &self.buses {
                    sim.peers.push(Box::new(b.clone()));
                }
                self.view.drive.switches(&mut sim);
                Board::Sh(Box::new(sim))
            })
        };
        match started {
            Ok(mut board) => {
                if let Some(e) = board.engine_mut() {
                    e.controls = Controls { starter: false, ..driven(e, self.view.controls) };
                }
                self.sim = Some(board);
                self.view.power = Power::On;
                self.view.boots += 1;
                self.pins_seen = 0;
                self.next_record_ms = 0.0;
                self.rose.clear();
                self.view.pins.clear();
                self.crank_until = self.spec.auto_start.then(|| self.cycles(CRANK_MAX_MS));
                self.select();
            }
            Err(e) => {
                self.view.power = Power::Stopped(e.clone());
                self.event(format!("could not start: {e}"));
            }
        }
    }

    /// A board whose controller shifts its own transmission: the selector on its range
    /// switch, the brake on its drivetrain.
    fn select(&mut self) {
        let Some(Board::Cpu32(r)) = self.sim.as_mut() else { return };
        if r.drivetrain.is_none() {
            return;
        }
        if let Err(e) = r.set_lever(&self.lever) {
            let e = format!("selector: {e}");
            self.event(e);
            return;
        }
        if let Some(d) = r.drivetrain.as_mut() {
            d.brake = self.view.drive.brake;
        }
    }

    fn save(&mut self, why: &str) {
        let flash = self.kept.flash.take();
        let Some(board) = &self.sim else { return };
        self.kept = board.state();
        // A flash reprogrammed in an earlier run stays until it is reprogrammed again.
        if self.kept.flash.is_none() {
            self.kept.flash = flash;
        } else {
            self.event("its flash was reprogrammed: it runs the new image from now on".into());
        }
        if let Some(d) = &self.spec.state_dir {
            let r = self.kept.save(d);
            self.event(match r {
                Ok(()) => format!("state saved to {} ({why})", d.display()),
                Err(e) => format!("state not saved: {e}"),
            });
        }
    }

    pub(super) fn run(mut self, rx: Receiver<Cmd>) {
        self.boot();
        let mut wall0 = Instant::now();
        let mut emu0 = 0u64;
        let mut busy = Duration::ZERO;
        let mut busy_cycles = 0u64;
        let mut window = (Instant::now(), 0u64);
        let mut last_publish = Instant::now() - Duration::from_secs(1);
        loop {
            // Commands.
            loop {
                match rx.try_recv() {
                    Ok(Cmd::Quit) | Err(TryRecvError::Disconnected) => {
                        self.quit();
                        return;
                    }
                    Ok(cmd) => {
                        if self.handle(cmd) {
                            (wall0, emu0) = (Instant::now(), 0);
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                }
            }
            let running = matches!(self.view.power, Power::On | Power::AfterRun);
            if running {
                self.starter();
                let now = self.sim.as_ref().map_or(0, Board::cycle);
                // Run up to where wall-clock time has got to, a slice at a time (unpaced: a
                // slice every turn).
                let target = if self.paced { emu0 + self.cycles(wall0.elapsed().as_secs_f64() * 1000.0) } else { now + self.cycles(SLICE_MS) };
                if target > now + self.cycles(MAX_BEHIND_MS) {
                    let behind = target - now;
                    self.view.lag_ms += self.ms(behind);
                    (wall0, emu0) = (Instant::now(), now);
                } else if target > now {
                    let busy_wire = self.wire_heard.is_some_and(|t| t.elapsed() < WIRE_BUSY);
                    let slice = (target - now).min(self.cycles(if busy_wire { WIRE_SLICE_MS } else { SLICE_MS }));
                    let t = Instant::now();
                    if self.step(slice) {
                        // Restarted from reset: pace from here.
                        (wall0, emu0) = (Instant::now(), 0);
                        continue;
                    }
                    busy += t.elapsed();
                    busy_cycles += self.sim.as_ref().map_or(0, Board::cycle) - now;
                }
                self.collect();
                self.record();
            }
            if window.0.elapsed() >= Duration::from_secs(1) {
                let now = self.sim.as_ref().map_or(0, Board::cycle);
                let emu = now.saturating_sub(window.1) as f64 / self.hz;
                self.view.speed = if running { emu / window.0.elapsed().as_secs_f64() } else { 0.0 };
                if busy_cycles > 0 && !busy.is_zero() {
                    self.view.capacity = busy_cycles as f64 / self.hz / busy.as_secs_f64();
                }
                (busy, busy_cycles) = (Duration::ZERO, 0);
                window = (Instant::now(), now);
            }
            if last_publish.elapsed() >= Duration::from_millis(50) {
                self.publish();
                last_publish = Instant::now();
            }
            // Caught up: wait a little for wall-clock time.
            let now = self.sim.as_ref().map_or(0, Board::cycle);
            if !running || (self.paced && emu0 + self.cycles(wall0.elapsed().as_secs_f64() * 1000.0) <= now + self.cycles(1.0)) {
                thread::sleep(Duration::from_millis(1));
            }
        }
    }

    /// Carry out a command. True when it booted the board (key on from off).
    pub(super) fn handle(&mut self, cmd: Cmd) -> bool {
        match cmd {
            Cmd::Frame(id, data) => {
                self.wire_heard = Some(Instant::now());
                self.deliver(id, data);
            }
            Cmd::J1850(frame) => {
                self.wire_heard = Some(Instant::now());
                if let Some(Board::Cpu32(r)) = self.sim.as_mut().filter(|_| self.view.power == Power::On) {
                    r.receive(&frame);
                    self.view.j1850_received += 1;
                }
            }
            Cmd::Controls(c) => {
                self.view.controls = c;
                if let Some(e) = self.sim.as_mut().and_then(Board::engine_mut) {
                    e.controls = driven(e, c);
                }
            }
            Cmd::Drive(d) => {
                if d.range != self.view.drive.range {
                    self.lever = d.range.letter().into();
                }
                self.view.drive = d;
                if let Some(Board::Sh(sim)) = self.sim.as_mut() {
                    d.switches(sim);
                }
                for b in &self.buses {
                    b.borrow_mut().drive(&d);
                }
                self.select();
            }
            Cmd::Lever(l) => {
                self.lever = l;
                self.view.drive.range = Range::from_lever(&self.lever);
                self.select();
            }
            Cmd::Log(path, reply) => {
                // Finish the log being written, if any, before starting another.
                self.log = None;
                for b in &self.buses {
                    b.borrow_mut().tap(false);
                }
                let _ = reply.send(match path {
                    Some(p) => self.start_log(&p),
                    None => Ok(()),
                });
            }
            Cmd::Capture(dir, note, reply) => {
                self.publish();
                let _ = reply.send(self.capture(&dir, &note));
            }
            Cmd::Connect(name, on) => {
                let mut found = false;
                for b in &self.buses {
                    found |= b.borrow_mut().connect(&name, on);
                }
                if found {
                    self.event(format!("{name} {}", if on { "plugged into its bus" } else { "unplugged from its bus" }));
                }
            }
            Cmd::Key(true) => match self.view.power {
                Power::Off => {
                    self.boot();
                    self.event("key on: the ECM boots".into());
                    return true;
                }
                Power::AfterRun => {
                    if let Some(board) = self.sim.as_mut() {
                        board.key_on();
                    }
                    self.view.power = Power::On;
                    self.event("key on during the after-run".into());
                }
                _ => {}
            },
            Cmd::Key(false) => {
                if self.view.power == Power::On {
                    self.crank_until = None;
                    self.starter_held = false;
                    match self.sim.as_mut() {
                        Some(Board::Sh(s)) => {
                            s.key_off();
                            self.view.power = Power::AfterRun;
                            self.event("key off: the after-run".into());
                        }
                        Some(Board::Cpu32(r)) if self.spec.rig.board32.as_ref().is_some_and(|b| b.ignition.is_some()) => {
                            r.key(false);
                            self.view.power = Power::AfterRun;
                            self.event("key off: the after-run".into());
                        }
                        _ => {
                            // No after-run modelled: the board loses power at once.
                            self.view.power = Power::Off;
                            self.event("key off: powered down (no after-run modelled for this board)".into());
                        }
                    }
                }
            }
            Cmd::Start => {
                if self.view.power == Power::On {
                    let now = self.sim.as_ref().map_or(0, Board::cycle);
                    self.crank_until = Some(now + self.cycles(CRANK_MAX_MS));
                }
            }
            Cmd::Starter(on) => self.starter_held = on && self.view.power == Power::On,
            Cmd::Quit => {}
        }
        false
    }

    /// Before the thread ends: the state as it stood, if the board had power.
    fn quit(&mut self) {
        if matches!(self.view.power, Power::On | Power::AfterRun) {
            self.save("on exit, with power on: the RAM as it stood");
        }
        self.publish();
    }

    /// The starter: held, or cranking from a start until the engine catches.
    pub(super) fn starter(&mut self) {
        let now = self.sim.as_ref().map_or(0, Board::cycle);
        if let Some(until) = self.crank_until {
            let rpm = self.sim.as_ref().and_then(Board::engine).map_or(0.0, |e| e.rpm);
            if now >= until || (rpm > CAUGHT_RPM && now > self.cycles(CRANK_MIN_MS)) {
                self.crank_until = None;
            }
        }
        let cranking = self.view.power == Power::On && (self.starter_held || self.crank_until.is_some());
        self.view.cranking = cranking;
        if let Some(e) = self.sim.as_mut().and_then(Board::engine_mut) {
            e.controls.starter = cranking;
        }
    }

    /// Run the board for `slice` cycles; a CPU stop or the board powering itself down is noted.
    /// True when a watchdog reset it with the key on and it started again from reset.
    pub(super) fn step(&mut self, slice: u64) -> bool {
        let after_run = self.view.power == Power::AfterRun;
        let stop = self.sim.as_mut().and_then(|b| b.run(slice, after_run));
        let powered_off = after_run && self.sim.as_ref().is_some_and(Board::powered_down);
        let reset = self.sim.as_ref().is_some_and(Board::reset_due);
        if let Some(stop) = stop {
            self.view.power = Power::Stopped(stop.clone());
            self.event(format!("the CPU stopped: {stop}"));
        } else if reset {
            // What it sent before the reset goes out first.
            self.collect();
            self.save("a watchdog reset it");
            self.boot();
            // A reset, not a key-on.
            self.view.boots -= 1;
            self.view.resets += 1;
            self.event("a watchdog reset the ECM: it starts again from reset".into());
            return true;
        } else if powered_off {
            let by = self.sim.as_ref().map_or("its own power-down", Board::power_down_cause);
            self.view.power = Power::Off;
            self.save("powered down");
            self.event(format!("the ECM powered down ({by})"));
        }
        false
    }

    /// A frame from the wire onto the bus the diagnostic connector is on (the controller and
    /// the others on it hear it at the next millisecond).
    fn deliver(&mut self, id: u16, data: Vec<u8>) {
        let Some(Board::Sh(sim)) = self.sim.as_ref().filter(|_| matches!(self.view.power, Power::On | Power::AfterRun)) else { return };
        let ms = sim.machine.cycle as f64 * 1000.0 / CPU_HZ as f64;
        if let Some(b) = self.buses.iter().find(|b| b.borrow().wire) {
            let k = b.borrow().controller;
            stat(&mut self.view.can_received, (k, id), &data, ms);
            b.borrow_mut().from_wire(id, data);
        }
    }

    /// What the firmware did since last time: frames out (the diagnostic controller's onto
    /// the wire), pin changes.
    pub(super) fn collect(&mut self) {
        if let Some(Board::Cpu32(r)) = &mut self.sim {
            for f in r.take_sent() {
                self.view.j1850_sent += 1;
                self.view.j1850_last.clone_from(&f);
                let _ = self.wire_j1850.send(f);
            }
            return;
        }
        let wire_bus = self.buses.iter().find(|b| b.borrow().wire).cloned();
        let k_wire = wire_bus.as_ref().map(|b| b.borrow().controller);
        let Some(Board::Sh(sim)) = &mut self.sim else { return };
        let n = sim.chip.borrow().can.len();
        for k in 0..n {
            // Taken out, not kept (once the bus has had them): memory stays flat.
            for f in sim.take_sent(k) {
                let ms = f.cycle as f64 * 1000.0 / CPU_HZ as f64;
                stat(&mut self.view.can_sent, (k, f.id), &f.data, ms);
                if Some(k) == k_wire {
                    let _ = self.wire.send((f.id, f.data));
                }
            }
            sim.chip.borrow_mut().can[k].dropped.clear();
        }
        // The other controllers' frames on the wire's bus.
        if let Some(b) = wire_bus {
            for f in b.borrow_mut().take_for_wire() {
                let _ = self.wire.send(f);
            }
        }
        let chip = sim.chip.borrow();
        let new = chip.pin_events.saturating_sub(self.pins_seen) as usize;
        self.pins_seen = chip.pin_events;
        let start = chip.pin_log.len().saturating_sub(new);
        for e in chip.pin_log.iter().skip(start) {
            let p = self.view.pins.entry(e.pin.clone()).or_default();
            p.high = e.high;
            p.changes += 1;
            // The level it leaves, and how long it held it.
            if let Some(from) = self.rose.insert(e.pin.clone(), e.cycle) {
                let w = Some((e.cycle - from) as f64 * 1000.0 / CPU_HZ as f64);
                if e.high { p.last_low_ms = w } else { p.last_high_ms = w }
            }
        }
        drop(chip);
        // The pin log is kept short: what is read is no longer needed.
        let mut chip = sim.chip.borrow_mut();
        if chip.pin_log.len() > 10_000 {
            let drop = chip.pin_log.len() - 10_000;
            chip.pin_log.drain(..drop);
        }
    }

    /// Fill the snapshot from the emulator and hand it out.
    pub(super) fn publish(&mut self) {
        if let Some(Board::Cpu32(r)) = &self.sim {
            self.view.ms = self.ms(r.machine.cycle);
            if let Some(e) = &r.engine {
                self.view.rpm = e.rpm;
                self.view.plate = e.plate;
                self.view.throttle_duty = None;
                self.view.evap = e.evap().map(|(tank_kpa, purge, vent)| Evap { tank_kpa, purge, vent });
                self.view.combustions = e.log.combustions;
                self.view.misfires = e.log.misfires;
                let mut cyl = vec![CylinderState::default(); e.spec.firing_order.len()];
                if let Some(c) = &r.crank {
                    for f in c.borrow().firings.iter().rev().take(2 * cyl.len()) {
                        if let Some(x) = cyl.get_mut(usize::from(f.cylinder).wrapping_sub(1)) {
                            x.injection_ms.get_or_insert(f.injector_ms);
                        }
                    }
                }
                for f in &e.log.firings {
                    if let Some(c) = cyl.get_mut(usize::from(f.cylinder).wrapping_sub(1)) {
                        c.advance_deg = Some(f.advance);
                        c.lambda = f.lambda.is_finite().then_some(f.lambda);
                    }
                }
                self.view.cylinders = cyl;
            }
            self.view.gearbox = r.drivetrain.as_ref().map(|d| {
                let (on, duty) = r.transmission_outputs();
                let names = d.spec.transmission.solenoids.as_ref().map(|s| s.names.clone()).unwrap_or_default();
                GearboxView {
                    transmission: d.spec.transmission.name.clone(),
                    lever: d.lever.clone(),
                    levers: r.levers(),
                    gear: d.gear,
                    shifting: d.shifting(),
                    solenoids: names.into_iter().zip(on).map(|(name, on)| Solenoid { name, on }).collect(),
                    converter_duty: duty,
                    lockup_nm: d.lockup_nm,
                    speed_kmh: d.speed_kmh(),
                    output_rpm: d.output_rpm,
                    turbine_rpm: d.turbine_rpm,
                    brake: d.brake,
                    shifts: d.shifts.iter().map(|&(t_s, from, to)| Shift { t_s, from, to }).collect(),
                }
            });
            let board = self.sim.as_ref();
            self.view.ram = self
                .spec
                .rig
                .ram
                .iter()
                .map(|x| RamValue { name: x.name.clone(), value: x.read(|a| board.and_then(|b| b.peek(a))), unit: x.unit.clone() })
                .collect();
        }
        if let Some(Board::Sh(sim)) = &self.sim {
            self.view.ms = sim.machine.cycle as f64 * 1000.0 / CPU_HZ as f64;
            if let Some(e) = &sim.engine {
                self.view.rpm = e.rpm;
                self.view.plate = e.plate;
                self.view.throttle_duty = e.spec.throttle_motor.map(|m| m.duty(&sim.chip.borrow()));
                self.view.evap = e.evap().map(|(tank_kpa, purge, vent)| Evap { tank_kpa, purge, vent });
                self.view.combustions = e.log.combustions;
                self.view.misfires = e.log.misfires;
                let n = e.spec.firing_order.len().max(e.spec.injectors.len());
                let mut cyl = vec![CylinderState::default(); n];
                for (k, pin) in e.spec.injectors.iter().enumerate() {
                    cyl[k].injection_ms = self.view.pins.get(pin).and_then(PinState::pulse_ms);
                }
                for f in &e.log.firings {
                    if let Some(c) = cyl.get_mut(usize::from(f.cylinder).wrapping_sub(1)) {
                        c.advance_deg = Some(f.advance);
                        c.dwell_ms = Some(f.dwell_ms);
                        c.lambda = f.lambda.is_finite().then_some(f.lambda);
                    }
                }
                self.view.cylinders = cyl;
            }
            self.view.buses = self.buses.iter().map(|b| b.borrow().view()).collect();
            self.view.ram = self
                .spec
                .rig
                .ram
                .iter()
                .map(|r| RamValue { name: r.name.clone(), value: r.read(|a| sim.machine.peek(a, 1).map(|b| b as u8)), unit: r.unit.clone() })
                .collect();
        }
        if let Ok(mut s) = self.snap.lock() {
            *s = self.view.clone();
        }
    }
}
