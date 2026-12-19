//! A CPU32 controller's board as data, and the rig built from it: the counterpart of
//! [`crate::sh::sh7058::board::Board`] for the MC68336 family (GM P01 / P59).
//!
//! The board names the clocks, the external chips on chip selects that the firmware needs
//! answers from (free-running counters, identification registers, status bits), and what
//! each of the TPU's function numbers does ([`crate::cpu32::tpu::Kind`]). Every entry carries its
//! evidence grade. Code knows the kinds of thing a board has; which values a given board has
//! is data (a controller definition's `[sim]` section).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use crate::Image;
use crate::cpu32::crank::{Crank, CrankSpec};
use crate::cpu32::emu::Machine;
use crate::cpu32::mc68336::{FixedSpi, Mc68336, Registers};
use crate::cpu32::tpu::{Kind, TpuModel};
use crate::plant::actuator::{SerialThrottle, ThrottleLink};
use crate::plant::drivetrain::{Drivetrain, DrivetrainSpec};
use crate::plant::engine::{Controls, Engine, EngineSpec};
use crate::sh::emu::Stop;

/// A 16-bit free-running counter in an external chip.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Counter {
    pub address: u32,
    pub hz: f64,
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub note: String,
}

/// A word register that always reads `value`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fixed {
    pub address: u32,
    pub value: u16,
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub note: String,
}

/// Word registers [start, end) whose reads keep only `mask` of what was written.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadMask {
    pub start: u32,
    pub end: u32,
    pub mask: u16,
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub note: String,
}

/// An external chip on a chip select, as registers.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chip {
    pub name: String,
    pub start: u32,
    pub len: u32,
    #[serde(default)]
    pub counters: Vec<Counter>,
    #[serde(default)]
    pub fixed: Vec<Fixed>,
    #[serde(default)]
    pub read_masks: Vec<ReadMask>,
    #[serde(default)]
    pub inputs: Vec<InputPins>,
    #[serde(default)]
    pub note: String,
}

/// Input pins on an external chip's byte register (driven from outside the board).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputPins {
    pub address: u32,
    pub mask: u8,
    /// Their levels until something drives them.
    #[serde(default)]
    pub levels: u8,
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub note: String,
}

/// An output the firmware switches: bit `bit` of byte register `address` (a port of the
/// CPU's, an external chip's or a RAM image of one), on at level `on`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputPin {
    pub name: String,
    pub address: u32,
    pub bit: u8,
    #[serde(default = "one")]
    pub on: u8,
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub note: String,
}

fn one() -> u8 {
    1
}

/// A selector position: the levels the range switch puts on its input pins.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RangePosition {
    pub lever: String,
    pub levels: u8,
}

/// A switch the selector moves (a range switch, a pressure switch on the manual valve): input
/// pins on a byte register, their levels per selector position.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RangeSwitch {
    pub name: String,
    pub address: u32,
    pub mask: u8,
    pub positions: Vec<RangePosition>,
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub note: String,
}

/// A shaft's speed sensor: `pulses_per_rev` pulses a turn, accumulated by a TPU channel (an
/// edge count in `count_mask` of parameter word `count_word`, the TCR1 time of the last edge
/// in word `time_word`) or counted by one of the board's frequency inputs (`frequency`, by
/// name).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SpeedSensor {
    pulses_per_rev: f64,
    #[serde(default)]
    pub tpu_channel: Option<usize>,
    #[serde(default)]
    pub count_word: u8,
    #[serde(default = "low_byte")]
    count_mask: u16,
    #[serde(default = "one")]
    pub time_word: u8,
    /// The clock the edge time counts, Hz (TCR1 when not given).
    #[serde(default)]
    time_hz: Option<f64>,
    #[serde(default)]
    pub frequency: Option<String>,
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub note: String,
}

fn low_byte() -> u16 {
    0xff
}

/// A PWM output as two word registers: the period and the on time (same units).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PwmRegisters {
    period_address: u32,
    on_address: u32,
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub note: String,
}

/// The transmission's wiring to the board: the shift solenoids (named as the transmission
/// definition names them), the range switch, the shaft speed sensors and the converter
/// clutch's PWM.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransmissionIo {
    pub solenoids: Vec<OutputPin>,
    /// The switches the selector moves; the first one's positions are the selector's.
    pub range: Vec<RangeSwitch>,
    #[serde(default)]
    output_speed: Option<SpeedSensor>,
    #[serde(default)]
    input_speed: Option<SpeedSensor>,
    #[serde(default)]
    converter_clutch: Option<PwmRegisters>,
    #[serde(default)]
    pub note: String,
}

/// What one TPU function number does.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TpuFunction {
    pub function: u8,
    pub kinds: Vec<Kind>,
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub note: String,
}

/// The board of a CPU32 controller.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Board32 {
    /// The chip family emulated (`mc68336`); in a controller definition, `[sim].cpu`.
    #[serde(default)]
    pub cpu: String,
    /// Emulated instructions per second (converts the instruction clock to time).
    pub ips: f64,
    /// System clock, Hz (the TPU's timebases, the QSPI's bit rate).
    pub fsys: f64,
    /// The periodic timer's reference, Hz.
    pub fref: f64,
    #[serde(default)]
    clock_evidence: String,
    #[serde(default)]
    pub chips: Vec<Chip>,
    #[serde(default)]
    pub tpu: Vec<TpuFunction>,
    /// Analog inputs held at a voltage (the supply, a fixed divider).
    #[serde(default)]
    pub analog: Vec<AnalogIn>,
    /// The crank decoder, if the board's firmware is to see an engine turn.
    #[serde(default)]
    pub crank: Option<CrankSpec>,
    /// Frequency inputs counted by external chips.
    #[serde(default)]
    pub frequencies: Vec<FrequencyIn>,
    /// A throttle module the firmware commands over a serial link: with an engine, it sets
    /// the engine's plate.
    #[serde(default)]
    serial_throttle: Option<SerialThrottle>,
    /// Other chips on the QSPI, answering a fixed word.
    #[serde(default)]
    pub spi: Vec<FixedSpi>,
    /// The QADC channel the ignition switch's voltage is read on: with the key off it reads
    /// 0 V while the board stays powered (its after-run).
    #[serde(default)]
    pub ignition: Option<usize>,
    /// RAM kept while the board is unpowered (on its standby supply): (start, bytes).
    #[serde(default)]
    pub kept_ram: Vec<[u32; 2]>,
    /// The engine the crank belongs to, wired ([`Board32::fit_engine`]): from the engine
    /// definition, not the board's data.
    #[serde(skip)]
    pub engine: Option<EngineSpec>,
    /// The transmission's wiring to the board, if it drives one.
    #[serde(default)]
    pub transmission: Option<TransmissionIo>,
    /// The drivetrain behind the engine (from a vehicle definition): [`Board32::fit_drivetrain`].
    #[serde(skip)]
    pub drivetrain: Option<DrivetrainSpec>,
}

/// The wheels' names as a CPU32 board's crank decoder reads them (`[sim.wiring] wheels`).
const CRANK_WHEEL: &str = "crank";
const CAM_WHEEL: &str = "cam";

/// A frequency input an external chip counts: the edges so far in one register, the time of
/// the last edge (in ticks of `clock_hz`) in another, both 16-bit.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrequencyIn {
    pub name: String,
    count_address: u32,
    time_address: u32,
    clock_hz: f64,
    /// The signal's frequency at start, Hz (set it on the rig's input to change it).
    #[serde(default)]
    pub hz: f64,
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub note: String,
}

/// A running frequency input: its registers as the firmware reads them.
pub struct Frequency {
    pub spec: FrequencyIn,
    /// The signal's frequency now, Hz.
    pub hz: f64,
    ips: f64,
    /// Edges counted, and the time of the last, up to `at` seconds.
    edges: f64,
    last_edge: f64,
    at: f64,
}

impl Frequency {
    pub fn new(spec: FrequencyIn, ips: f64) -> Frequency {
        let hz = spec.hz;
        Frequency { spec, hz, ips, edges: 0.0, last_edge: 0.0, at: 0.0 }
    }

    fn advance(&mut self, cycle: u64) {
        let now = cycle as f64 / self.ips;
        if now > self.at && self.hz > 0.0 {
            let whole = (self.edges + (now - self.at) * self.hz).floor();
            if whole > self.edges.floor() {
                // The last whole edge's time.
                self.last_edge = self.at + (whole - self.edges) / self.hz;
            }
            self.edges += (now - self.at) * self.hz;
        }
        self.at = self.at.max(now);
    }
}

impl crate::sh::emu::Device for Frequency {
    fn holds(&self, addr: u32) -> bool {
        let w = addr & !1;
        w == self.spec.count_address || w == self.spec.time_address
    }

    fn read(&mut self, addr: u32, size: u8, cycle: u64) -> u32 {
        self.advance(cycle);
        let w = if addr & !1 == self.spec.count_address { self.edges.floor() as u64 as u16 } else { (self.last_edge * self.spec.clock_hz) as u64 as u16 };
        match (size, addr & 1) {
            (1, 0) => u32::from(w >> 8),
            (1, _) => u32::from(w & 0xff),
            _ => u32::from(w),
        }
    }

    fn write(&mut self, _addr: u32, _size: u8, _value: u32, cycle: u64) {
        self.advance(cycle);
    }
}

/// An A/D input held at a voltage: what the board feeds it when nothing else does.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnalogIn {
    pub name: String,
    /// The QADC channel.
    pub channel: usize,
    /// Volts at the pin (0 to the 5 V reference).
    pub volts: f64,
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub note: String,
}

/// A CPU32 image on its board: the machine and handles on its hardware.
pub struct Rig32 {
    pub machine: Machine,
    pub chip: Rc<RefCell<Mc68336>>,
    pub chips: Vec<Rc<RefCell<Registers>>>,
    pub tpu: Rc<RefCell<TpuModel>>,
    /// The crank wheel (set its `rpm`).
    pub crank: Option<Rc<RefCell<Crank>>>,
    /// The frequency inputs, by name (set their `hz`).
    pub frequencies: Vec<Rc<RefCell<Frequency>>>,
    /// The engine turning the crank (its `controls` are the driver's): with one, the crank
    /// turns at the engine's speed, the sensors read it, and each reference's injector pulse
    /// and spark go into the cylinder the reference is for.
    pub engine: Option<Engine>,
    /// The throttle module on its serial link, if the board has one.
    pub throttle: Option<ThrottleLink>,
    /// The ignition switch ([`Rig32::key`]).
    key_on: bool,
    ignition: Option<usize>,
    /// The ignition input's reading when the key went off, given back at key on.
    ignition_reading: u16,
    kept_ram: Vec<[u32; 2]>,
    /// The crank's firings taken in, and the sparks still to come: (crank degrees to go,
    /// cylinder, advance, injector pulse ms; negative: the injector fires on its own time).
    consumed: u64,
    sparks: Vec<(f64, u8, f64, f64)>,
    /// Injections still to come, when the outputs say when the injectors fire: (crank
    /// degrees to go, cylinder, its index in the firing order).
    injections: Vec<(f64, u8, u8)>,
    /// The drivetrain behind the engine (its `lever` and `brake` are the driver's: set the
    /// lever with [`Rig32::set_lever`]), and its wiring to the board.
    pub drivetrain: Option<Drivetrain>,
    transmission: Option<TransmissionIo>,
    /// The speed sensors' pulses so far (output, input): (fractional pulses, count).
    pulses: [(f64, u32); 2],
}

/// With an engine, the rig steps it every this many emulated seconds.
const ENGINE_STEP_S: f64 = 0.0005;

/// Chips there is an emulator for.
const CHIPS: &[&str] = &["mc68336"];

impl Board32 {
    /// Put a drivetrain behind the engine: its shift solenoids must be wired on the board
    /// ([`TransmissionIo`]), and the range switch must have a P.
    pub fn fit_drivetrain(&mut self, spec: DrivetrainSpec) -> Result<(), String> {
        let io = self.transmission.as_ref().ok_or("a drivetrain on a board that wires no transmission ([sim.board.transmission])")?;
        let t = &spec.transmission;
        let sol = t.solenoids.as_ref().ok_or_else(|| format!("transmission '{}' has no shift solenoids table", t.id))?;
        for n in &sol.names {
            if !io.solenoids.iter().any(|p| &p.name == n) {
                return Err(format!("the board wires no shift solenoid '{n}' (transmission '{}')", t.id));
            }
        }
        let first = io.range.first().ok_or("the transmission wiring has no range switch")?;
        if !first.positions.iter().any(|p| p.lever == "P") {
            return Err("the range switch has no position P".into());
        }
        for s in &io.range[1..] {
            if let Some(p) = first.positions.iter().find(|p| !s.positions.iter().any(|q| q.lever == p.lever)) {
                return Err(format!("switch '{}' has no levels for position {}", s.name, p.lever));
            }
        }
        for s in [&io.output_speed, &io.input_speed].into_iter().flatten() {
            if let Some(f) = &s.frequency {
                if !self.frequencies.iter().any(|x| &x.name == f) {
                    return Err(format!("a speed sensor on frequency input '{f}', which the board does not have"));
                }
            }
        }
        if self.engine.is_none() {
            return Err("a drivetrain needs the engine on the board first".into());
        }
        self.drivetrain = Some(spec);
        Ok(())
    }

    /// Put `engine` on the board: the decoder's teeth from the wheel wired as `crank` (evenly
    /// spaced, none missing), the cam's window from the one wired as `cam` (its first tooth's
    /// rising and falling edges, to the nearest crank tooth), the cylinders and their top dead
    /// centres from the engine's firing order and `tdc`.
    pub fn fit_engine(&mut self, engine: EngineSpec) -> Result<(), String> {
        let c = self.crank.as_mut().ok_or("an engine on a board without a crank decoder")?;
        let crank = engine.wheels.iter().find(|w| w.input == CRANK_WHEEL).ok_or("the engine's wiring names no 'crank' wheel")?;
        if !crank.missing.is_empty() || !crank.at.is_empty() || crank.ratio != 1.0 || crank.positions == 0 {
            return Err("the crank decoder takes evenly spaced teeth on a wheel turning with the crank".into());
        }
        c.teeth = crank.positions;
        let tooth = 360.0 / f64::from(c.teeth);
        if let Some(cam) = c.cam.as_mut() {
            let w = engine.wheels.iter().find(|w| w.input == CAM_WHEEL).ok_or("the board reads a cam: the engine's wiring names no 'cam' wheel")?;
            let edges = w.edges();
            let rise = edges.iter().find(|e| e.1).ok_or("the cam wheel has no tooth")?.0;
            let fall = edges
                .iter()
                .map(|e| e.0)
                .filter(|&a| !edges.iter().any(|e| e.1 && e.0 == a))
                .min_by(|x, y| (x - rise).rem_euclid(720.0).total_cmp(&(y - rise).rem_euclid(720.0)))
                .ok_or("the cam wheel has no falling edge")?;
            cam.rise = (rise / tooth).round() as u32;
            cam.high = ((fall - rise).rem_euclid(720.0) / tooth).round() as u32;
        }
        if engine.firing_order.is_empty() {
            return Err("the engine has no firing order".into());
        }
        self.engine = Some(engine);
        Ok(())
    }

    /// The rig for `image` on this board, reset and ready to run.
    pub fn build(&self, image: &Image) -> Result<Rig32, String> {
        if !CHIPS.contains(&self.cpu.as_str()) {
            return Err(format!("no emulator for chip {:?} (have {CHIPS:?})", self.cpu));
        }
        let functions: BTreeMap<u8, Vec<Kind>> = self.tpu.iter().map(|f| (f.function, f.kinds.clone())).collect();
        let tpu = Rc::new(RefCell::new(TpuModel::new(functions)));
        let mut c = Mc68336::new(Box::new(tpu.clone()));
        c.ips = self.ips;
        c.fsys = self.fsys;
        c.fref = self.fref;
        for a in &self.analog {
            let slot = c.analog.get_mut(a.channel).ok_or_else(|| format!("analog input {}: no channel {}", a.name, a.channel))?;
            *slot = (a.volts / 5.0 * 1023.0).round().clamp(0.0, 1023.0) as u16;
        }
        let chip = Rc::new(RefCell::new(c));
        let mut machine = Machine::new(image);
        machine.add_device(Box::new(chip.clone()));
        let mut lowest = 0x00ff_f000;
        // The crank decoder's registers sit among an external chip's: it goes first.
        let crank = self.crank.as_ref().map(|spec| {
            lowest = lowest.min(spec.period.address).min(spec.reference.ack_address);
            for l in spec.cam.iter().flat_map(|c| &c.levels) {
                lowest = lowest.min(l.address);
            }
            Rc::new(RefCell::new(Crank::new(spec.clone(), chip.clone(), self.ips)))
        });
        if let Some(c) = &crank {
            if c.borrow().spec.teeth == 0 {
                return Err("the crank decoder has no teeth: give the board an engine (Board32::fit_engine)".into());
            }
            if let Some(e) = &self.engine {
                let mut c = c.borrow_mut();
                c.firing_order = e.firing_order.clone();
                c.tdc = e.tdc;
            }
            machine.add_device(Box::new(c.clone()));
            if let Some(p) = c.borrow().position_spi() {
                chip.borrow_mut().spi.push(Box::new(p));
            }
        }
        for s in &self.spi {
            chip.borrow_mut().spi.push(Box::new(s.clone()));
        }
        let mut frequencies = Vec::new();
        for f in &self.frequencies {
            lowest = lowest.min(f.count_address).min(f.time_address);
            let d = Rc::new(RefCell::new(Frequency::new(f.clone(), self.ips)));
            machine.add_device(Box::new(d.clone()));
            frequencies.push(d);
        }
        let mut chips = Vec::new();
        for spec in &self.chips {
            let mut r = Registers::new(&spec.name, spec.start, spec.len);
            r.counters = spec.counters.iter().map(|k| (k.address, self.ips / k.hz)).collect();
            r.fixed = spec.fixed.iter().map(|f| (f.address, f.value)).collect();
            r.read_masks = spec.read_masks.iter().map(|m| (m.start, m.end, m.mask)).collect();
            r.inputs = spec.inputs.iter().map(|p| (p.address, p.mask, p.levels)).collect();
            let r = Rc::new(RefCell::new(r));
            machine.add_device(Box::new(r.clone()));
            lowest = lowest.min(spec.start);
            chips.push(r);
        }
        if let (Some(c), Some(o)) = (&crank, self.crank.as_ref().and_then(|c| c.outputs.as_ref())) {
            let chip = chips.iter().find(|r| r.borrow().name == o.chip).ok_or_else(|| format!("crank outputs: no external chip '{}'", o.chip))?;
            c.borrow_mut().outputs_chip = Some(chip.clone());
        }
        machine.devices_from = lowest;
        machine.reset();
        let engine = self.engine.clone().map(|spec| {
            let mut e = Engine::detached(spec, 0.0, self.ips as u64);
            e.controls = Controls::default();
            e
        });
        let throttle = self.serial_throttle.clone().map(ThrottleLink::new);
        Ok(Rig32 {
            machine,
            chip,
            chips,
            tpu,
            crank,
            frequencies,
            engine,
            throttle,
            key_on: true,
            ignition: self.ignition,
            ignition_reading: 0,
            kept_ram: self.kept_ram.clone(),
            consumed: 0,
            sparks: Vec::new(),
            injections: Vec::new(),
            drivetrain: None,
            transmission: self.transmission.clone(),
            pulses: [(0.0, 0); 2],
        })
        .and_then(|mut rig| {
            if let Some(spec) = self.drivetrain.clone() {
                rig.drivetrain = Some(Drivetrain::new(spec)?);
                rig.set_lever("P")?;
            }
            Ok(rig)
        })
    }
}

impl Rig32 {
    /// A byte as the CPU reads it: an external chip's register reads what was last written
    /// there (or its fill), anything else the machine's memory.
    pub fn peek(&self, addr: u32) -> Option<u8> {
        match self.chips.iter().find(|c| crate::sh::emu::Device::holds(&*c.borrow(), addr)) {
            Some(c) => {
                let c = c.borrow();
                Some(c.values.get(&addr).copied().unwrap_or(c.fill))
            }
            None => self.machine.peek(addr, 1).map(|b| b as u8),
        }
    }

    /// Seconds of emulated time so far.
    pub fn seconds(&self) -> f64 {
        self.chip.borrow().seconds(self.machine.cycle)
    }

    /// Run for `secs` of emulated time (or until the CPU stops for good).
    pub fn run_for(&mut self, secs: f64) -> Stop {
        let ips = self.chip.borrow().ips;
        self.run_cycles((secs * ips) as u64)
    }

    /// Emulated cycles (instructions) per second.
    pub fn hz(&self) -> f64 {
        self.chip.borrow().ips
    }

    /// Run `n` emulated cycles (or until the CPU stops for good).
    pub fn run_cycles(&mut self, n: u64) -> Stop {
        let ips = self.chip.borrow().ips;
        let until = self.machine.cycle + n;
        let slice = if self.engine.is_some() { (ENGINE_STEP_S * ips) as u64 } else { 100_000 };
        while self.machine.cycle < until {
            let chunk = (until - self.machine.cycle).min(slice);
            let at = self.machine.cycle;
            let stop = self.machine.run(chunk);
            self.actuate(ips);
            self.turn();
            self.drive((self.machine.cycle - at) as f64 / ips);
            // The key off: the sensors read the engine's supply, the switch passes none.
            if let (false, Some(ch)) = (self.key_on, self.ignition) {
                if let Some(a) = self.chip.borrow_mut().analog.get_mut(ch) {
                    *a = 0;
                }
            }
            if stop != Stop::StepLimit {
                return stop;
            }
        }
        Stop::StepLimit
    }

    /// Move the selector to `lever` (one of the range switch's positions): the drivetrain's
    /// manual valve follows, the switch puts the position's levels on its pins.
    pub fn set_lever(&mut self, lever: &str) -> Result<(), String> {
        let io = self.transmission.as_ref().ok_or("the board wires no transmission")?;
        if !self.levers().iter().any(|l| l == lever) {
            return Err(format!("the selector has no position '{lever}' (it has {})", self.levers().join(", ")));
        }
        for s in &io.range {
            let Some(p) = s.positions.iter().find(|p| p.lever == lever) else { continue };
            let (addr, mask, levels) = (s.address, s.mask, p.levels);
            let chip = self.chips.iter().find(|c| {
                let c = c.borrow();
                addr >= c.start && addr < c.start + c.len
            });
            chip.ok_or_else(|| format!("switch '{}': its register {addr:#x} is on no external chip", s.name))?.borrow_mut().set_inputs(addr, mask, levels);
        }
        if let Some(d) = self.drivetrain.as_mut() {
            d.lever = lever.to_string();
        }
        Ok(())
    }

    /// The selector positions the range switch has.
    pub fn levers(&self) -> Vec<String> {
        self.transmission.as_ref().and_then(|t| t.range.first()).map(|r| r.positions.iter().map(|p| p.lever.clone()).collect()).unwrap_or_default()
    }

    /// A byte as the firmware last left it at `addr`: a port of the SCIM's, an external
    /// chip's register, or RAM.
    fn output_byte(&self, addr: u32) -> u8 {
        if (0xff_fa00..0xff_fa80).contains(&(addr & crate::cpu32::ADDR_MASK)) {
            return self.chip.borrow().scim[(addr & 0x7f) as usize];
        }
        for c in &self.chips {
            let c = c.borrow();
            if addr >= c.start && addr < c.start + c.len {
                return c.values.get(&addr).copied().unwrap_or(c.fill);
            }
        }
        self.machine.peek(addr, 1).map_or(0, |b| b as u8)
    }

    /// A word an external chip was last written at `addr` (0 when on none).
    fn chip_word(&self, addr: u32) -> u16 {
        self.chips
            .iter()
            .find(|c| {
                let c = c.borrow();
                addr >= c.start && addr < c.start + c.len
            })
            .map_or(0, |c| c.borrow().word(addr))
    }

    /// The shift solenoids as the firmware drives them, in the transmission definition's
    /// order, and the converter clutch's PWM duty (0–1).
    pub fn transmission_outputs(&self) -> (Vec<bool>, f64) {
        let (Some(io), Some(d)) = (&self.transmission, &self.drivetrain) else { return (Vec::new(), 0.0) };
        let names = d.spec.transmission.solenoids.as_ref().map(|s| s.names.clone()).unwrap_or_default();
        let on = names
            .iter()
            .map(|n| io.solenoids.iter().find(|p| &p.name == n).is_some_and(|p| (self.output_byte(p.address) >> (p.bit & 7)) & 1 == p.on & 1))
            .collect();
        let duty = io.converter_clutch.as_ref().map_or(0.0, |c| {
            let period = f64::from(self.chip_word(c.period_address));
            if period > 0.0 { (f64::from(self.chip_word(c.on_address)) / period).clamp(0.0, 1.0) } else { 0.0 }
        });
        (on, duty)
    }

    /// The drivetrain up to now: stepped with the engine's speed and the firmware's outputs,
    /// its load on the engine, its shafts' speeds on the sensors.
    fn drive(&mut self, dt: f64) {
        if self.drivetrain.is_none() {
            return;
        }
        let (solenoids, duty) = self.transmission_outputs();
        let rpm = self.engine.as_ref().map_or(0.0, |e| e.rpm);
        let Some(d) = self.drivetrain.as_mut() else { return };
        // The converter clutch applies with the PWM's duty [I].
        let load = d.step(dt, rpm, &solenoids, duty);
        let shafts = [d.output_rpm.abs(), d.turbine_rpm.abs()];
        if let Some(e) = self.engine.as_mut() {
            e.peer_load_nm = load;
        }
        let Some(io) = self.transmission.clone() else { return };
        let cycle = self.machine.cycle;
        for (k, sensor) in [io.output_speed, io.input_speed].into_iter().enumerate() {
            let Some(s) = sensor else { continue };
            let hz = shafts[k] / 60.0 * s.pulses_per_rev;
            if let Some(name) = &s.frequency {
                if let Some(f) = self.frequencies.iter().find(|f| f.borrow().spec.name == *name) {
                    f.borrow_mut().hz = hz;
                }
                continue;
            }
            let Some(ch) = s.tpu_channel else { continue };
            let (frac, count) = &mut self.pulses[k];
            *frac += hz * dt;
            let n = frac.floor();
            if n < 1.0 {
                continue;
            }
            *frac -= n;
            *count = count.wrapping_add(n as u32);
            // The last pulse came `frac` pulses ago.
            let mut chip = self.chip.borrow_mut();
            let edge = cycle.saturating_sub((*frac / hz * chip.ips) as u64);
            let stamp = match s.time_hz {
                Some(hz) => (edge as f64 / chip.ips * hz) as u64 as u16,
                None => chip.tcr1_at(edge),
            };
            let mask = s.count_mask;
            if let Some(w) = chip.tpu.params.get_mut(ch) {
                let c = &mut w[usize::from(s.count_word & 7)];
                *c = (*c & !mask) | ((*count as u16) << mask.trailing_zeros() & mask);
                w[usize::from(s.time_word & 7)] = stamp;
            }
        }
    }

    /// The serial throttle up to now: commands taken and answered, the plate moved, and the
    /// engine's plate set from it.
    fn actuate(&mut self, ips: f64) {
        let Some(t) = self.throttle.as_mut() else { return };
        let pedal = self.engine.as_ref().map_or(0.0, |e| e.controls.pedal);
        t.tick(&mut self.tpu.borrow_mut(), self.machine.cycle, ips, pedal);
        if let Some(e) = self.engine.as_mut() {
            e.driven_plate = Some(t.opening());
        }
    }

    /// Bring the engine up to now: its speed, its sensors on the board's inputs, the crank at
    /// its speed, and the firmware's outputs into its cylinders — each reference's injector
    /// pulse and spark go to the cylinder whose top dead centre comes next; the spark burns
    /// what the port gave the cylinder, then the pulse fuels its next cycle.
    fn turn(&mut self) {
        let Some(e) = self.engine.as_mut() else {
            return;
        };
        let cycle = self.machine.cycle;
        let turned = e.step(cycle);
        let mut chip = self.chip.borrow_mut();
        for s in &e.spec.sensors {
            let Some(q) = e.quantity(s) else { continue };
            match &s.frequency {
                Some(name) => {
                    if let Some(f) = self.frequencies.iter().find(|f| f.borrow().spec.name == *name) {
                        f.borrow_mut().hz = s.volts(q).max(0.0);
                    }
                }
                None => {
                    if let Some(a) = chip.analog.get_mut(s.channel) {
                        *a = (s.volts(q) / 5.0 * 1023.0).round().clamp(0.0, 1023.0) as u16;
                    }
                }
            }
        }
        let now = chip.seconds(cycle);
        drop(chip);
        for p in &mut self.sparks {
            p.0 -= turned;
        }
        for p in &mut self.injections {
            p.0 -= turned;
        }
        let mut injected = Vec::new();
        if let Some(c) = &self.crank {
            let mut c = c.borrow_mut();
            let new = (c.fired - self.consumed).min(c.firings.len() as u64) as usize;
            self.consumed = c.fired;
            let start = c.firings.len() - new;
            let timed = c.injection_btdc();
            for f in c.firings.iter().skip(start) {
                let since = (now - f.at).max(0.0) * e.rpm * 6.0;
                match timed {
                    // The pulse goes in when the injector fires, for the cylinder's next burn.
                    Some(b) => {
                        self.sparks.push((f.spark_after - since, f.cylinder, f.spark_btdc, -1.0));
                        let to_tdc = f.spark_after + f.spark_btdc;
                        self.injections.push((to_tdc + 720.0 - b.clamp(0.0, 720.0) - since, f.cylinder, f.index));
                    }
                    None => self.sparks.push((f.spark_after - since, f.cylinder, f.spark_btdc, f.injector_ms)),
                }
            }
            self.injections.retain(|&(left, cylinder, index)| {
                if left > 0.0 {
                    return true;
                }
                injected.push((cylinder, c.injector_ms(index)));
                false
            });
            c.set_rpm(e.rpm, cycle);
        }
        // With the key off the injectors and coils have no supply (they are on the ignition
        // feed [I]): what the firmware still commands goes nowhere.
        let fed = self.key_on;
        self.sparks.retain(|&(left, cylinder, advance, ms)| {
            if left > 0.0 {
                return true;
            }
            if fed {
                e.spark(cycle, cylinder, advance, 0.0);
                if ms >= 0.0 {
                    e.inject(usize::from(cylinder) - 1, ms, cycle);
                }
            }
            false
        });
        if fed {
            for (cylinder, ms) in injected {
                e.inject(usize::from(cylinder) - 1, ms, cycle);
            }
        }
    }

    /// Turn the key: off, the ignition input reads 0 V, the injectors and coils lose their
    /// supply (the engine stops) and the firmware runs its after-run; on, the input reads the
    /// supply again. A board without an ignition input sees no change.
    pub fn key(&mut self, on: bool) {
        let Some(ch) = self.ignition else { return };
        if !on {
            if let Some(e) = self.engine.as_mut() {
                e.controls.starter = false;
            }
        }
        let mut chip = self.chip.borrow_mut();
        if let Some(a) = chip.analog.get_mut(ch) {
            if on && !self.key_on {
                *a = self.ignition_reading;
            } else if !on && self.key_on {
                self.ignition_reading = *a;
                *a = 0;
            }
        }
        self.key_on = on;
    }

    /// The firmware has powered the board down: stopped with every interrupt masked, so
    /// nothing but a reset (the next key on) wakes it [I: how the GM P59 ends its after-run,
    /// 0x54C].
    pub fn powered_down(&self) -> bool {
        self.machine.is_stopped() && self.machine.sr & 0x0700 == 0x0700
    }

    /// The board's kept RAM ([`Board32::kept_ram`]) now, its ranges one after another.
    pub fn kept(&self) -> Vec<u8> {
        self.kept_ram.iter().flat_map(|&[start, len]| (start..start + len).map(|a| self.machine.peek(a, 1).unwrap_or(0) as u8)).collect()
    }

    /// Put kept RAM back (as [`Rig32::kept`] gave it) before the firmware runs; ignored if
    /// its size is not the board's.
    pub fn restore_kept(&mut self, bytes: &[u8]) {
        if bytes.len() as u64 != self.kept_ram.iter().map(|r| u64::from(r[1])).sum::<u64>() {
            return;
        }
        let mut at = 0;
        for &[start, len] in &self.kept_ram {
            self.machine.set_memory(start, &bytes[at..at + len as usize]);
            at += len as usize;
        }
    }

    /// A J1850 frame for the data link controller to receive (header, data; no CRC).
    pub fn receive(&mut self, frame: &[u8]) {
        let mut c = self.chip.borrow_mut();
        let ips = c.ips;
        c.dlc.deliver(frame, self.machine.cycle, ips);
    }

    /// The J1850 frames sent so far.
    pub fn sent(&self) -> Vec<Vec<u8>> {
        self.chip.borrow().dlc.sent.clone()
    }

    /// The J1850 frames sent since last taken, taken out (memory stays flat on a long run).
    pub fn take_sent(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.chip.borrow_mut().dlc.sent)
    }

    /// The frequency input named `name`.
    pub fn frequency(&self, name: &str) -> Option<Rc<RefCell<Frequency>>> {
        self.frequencies.iter().find(|f| f.borrow().spec.name == name).cloned()
    }

    /// The external chip named `name`.
    pub fn external(&self, name: &str) -> Option<Rc<RefCell<Registers>>> {
        self.chips.iter().find(|c| c.borrow().name == name).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sh::emu::Device;

    #[test]
    fn a_frequency_input_counts_edges_and_times_the_last() {
        let spec = FrequencyIn {
            name: "maf".into(),
            count_address: 0xffe0e6,
            time_address: 0xffe066,
            clock_hz: 1000.0,
            hz: 100.0,
            evidence: String::new(),
            note: String::new(),
        };
        let ips = 1_000_000.0;
        let mut f = Frequency::new(spec, ips);
        // 0.105 s: 10 edges, the last at 0.1 s = 100 ticks of the 1 kHz clock.
        assert_eq!(f.read(0xffe0e6, 2, 105_000), 10);
        assert_eq!(f.read(0xffe066, 2, 105_000), 100);
        f.hz = 200.0;
        assert_eq!(f.read(0xffe0e6, 2, 205_000), 30);
        // Half an edge carried over: edge 11 at 0.1075 s, edge 30 at 0.2025 s.
        assert_eq!(f.read(0xffe066, 2, 205_000), 202);
        assert!(f.holds(0xffe067) && !f.holds(0xffe068));
    }
}
