//! Running a whole controller image on its simulated board: the CPU ([`crate::sh::emu::Machine`]) from
//! reset, the chip's peripherals ([`super::chip::Sh7058`]), the board's serial EEPROM, pins driven
//! and analog inputs set as given, and CAN frames fed in on schedule. What the firmware does
//! comes out as CAN frames sent, serial bytes, interrupts taken and registers used.
//!
//! Time: one instruction per cycle at [`CPU_HZ`]. Calibrated on a VK56DE ECM, whose 10 ms CAN
//! messages come out every 10.25 ms of emulated time (its own tick constant).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use crate::Image;
use crate::plant::engine::Engine;
use crate::sh::emu::{Machine, Stop};
use crate::sh::sh7058::chip::{AnalogMux, CanFrame, Eeprom25, Input, Loopback, PinWave, PwmSense, Repeater, Responder, Sh7058, ShiftRegister, SpiWiring};
use crate::sh::sh7058::flash::{self, FlashCtl, FlashOp, Routine};

/// How far ahead the engine's edges are given to the chip.
const ENGINE_STEP: u64 = CPU_HZ / 2000;

pub const CPU_HZ: u64 = 40_000_000;

/// Cycles in `ms` milliseconds.
pub fn cycles(ms: f64) -> u64 {
    (ms * CPU_HZ as f64 / 1000.0) as u64
}

/// Another controller on a CAN bus with the simulated one: a transmission, a body module.
pub trait CanPeer {
    /// Called every millisecond of emulated time (`ms` counts them) with the frames the
    /// firmware sent since the last call (controller, frame) and the engine's speed, if an
    /// engine is attached; puts frames for the firmware to receive in `out`.
    fn tick(&mut self, ms: u64, sent: &[(usize, CanFrame)], engine_rpm: Option<f64>, out: &mut Vec<(usize, CanFrame)>);
    /// Torque the peer loads the engine's crank with, N·m (a transmission's converter).
    fn load_nm(&self) -> f64 {
        0.0
    }
    /// The intake valve lift it commands the engine to, 0–1 of full lift (a valve lift
    /// module): None if it commands none.
    fn lift_command(&self) -> Option<f64> {
        None
    }
    /// The engine's intake valve lift now, 0–1, given before each `tick` on an engine with
    /// variable lift (for a module that reports it).
    fn engine_lift(&mut self, _lift: f64) {}
}

impl<P: CanPeer> CanPeer for Rc<RefCell<P>> {
    fn tick(&mut self, ms: u64, sent: &[(usize, CanFrame)], engine_rpm: Option<f64>, out: &mut Vec<(usize, CanFrame)>) {
        self.borrow_mut().tick(ms, sent, engine_rpm, out);
    }
    fn load_nm(&self) -> f64 {
        self.borrow().load_nm()
    }
    fn lift_command(&self) -> Option<f64> {
        self.borrow().lift_command()
    }
    fn engine_lift(&mut self, lift: f64) {
        self.borrow_mut().engine_lift(lift);
    }
}

/// Serde for a time in cycles written in milliseconds (data says `period_ms = 20`).
pub mod as_ms {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(cycles: &u64, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_f64(*cycles as f64 * 1000.0 / super::CPU_HZ as f64)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
        Ok(super::cycles(f64::deserialize(d)?))
    }
}

/// The board around the chip, and what the outside world does to it. Boards are data: a
/// controller definition's `[sim.board]` (see [`crate::rig`]).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Board {
    /// Port pins driven: (data register, pins, levels).
    pub pins: Vec<(u32, u16, u16)>,
    /// Analog inputs (channel, 10-bit reading).
    pub analog: Vec<(usize, u16)>,
    /// The external analog multiplexer, if the board has one, and readings at its positions
    /// (channel, position, 10-bit reading).
    pub mux: Option<AnalogMux>,
    pub muxed: Vec<(usize, u32, u16)>,
    /// Analog inputs that read a port output back.
    pub looped: Vec<Loopback>,
    /// Shift-register SPI devices: serial channel and select pin (data register, mask; low
    /// selects).
    pub shift_registers: Vec<(usize, u32, u16)>,
    /// Square waves on timer inputs: (input name, e.g. "TI3D", period in ms).
    pub pulses: Vec<(String, f64)>,
    /// Devices on clock-synchronous serial channels with no select pin, answering each byte
    /// with the next of a repeating pattern: (channel, pattern).
    pub repeaters: Vec<(usize, Vec<u8>)>,
    /// Devices on a select pin answering commands with fixed replies (driver chips' status).
    pub responders: Vec<ResponderWiring>,
    pub eeprom: Option<EepromWiring>,
    /// CAN frames to receive: controller, first cycle, repeat period in cycles (0: once), id,
    /// data. Set for a run, not part of a board's data.
    #[serde(skip)]
    pub can_in: Vec<(usize, u64, u64, u16, Vec<u8>)>,
    /// Port inputs reading back PWM-driven loads.
    pub pwm_senses: Vec<PwmSense>,
    /// The key-on input: data register and pin (high with the key on), held high from reset.
    pub key: Option<(u32, u16)>,
    /// The output holding the controller's power relay on (high: held): after key-off the
    /// board stays powered while it is high.
    pub power_hold: Option<(u32, u16)>,
    /// An external watchdog fed by toggling an output.
    pub watchdog: Option<Watchdog>,
    /// Port inputs driven by square waves.
    pub waves: Vec<PinWave>,
    /// Registers whose bits drive outputs (register, bits), logged as pins.
    pub outputs: Vec<(u32, u16)>,
    /// Switches outside the board wired to port inputs, set by name ([`Sim::set_switch`]):
    /// off at reset. One named `starter` follows the engine's starter motor (the start
    /// signal), set by the board itself.
    pub switches: Vec<Switch>,
}

/// A switch on a port input, named for what it reports (e.g. `park_neutral`: the selector in
/// P or N).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Switch {
    pub name: String,
    /// Data register and pin.
    pub pin: (u32, u16),
    /// The pin is high while the switch is on (else low while on).
    pub on_high: bool,
}

/// A watchdog outside the processor, fed by toggling a port output: left unfed `timeout_ms`,
/// it resets the processor. With the key off that powers the board down, as the reset lets
/// the power relay output go; with the key on the processor starts again from reset
/// ([`Sim::reset_due`]), as a boot loader has it do to start the software it has written.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Watchdog {
    pub register: u32,
    pub mask: u16,
    pub timeout_ms: f64,
    /// How long it waits for the first feed after a reset, when longer than `timeout_ms` (the
    /// firmware's start-up feeds it late).
    #[serde(default)]
    pub start_ms: Option<f64>,
}

impl Watchdog {
    /// Whether it has been left unfed past its timeout at `cycle`, last fed at `fed_at` (0:
    /// never since reset).
    pub fn starved(&self, cycle: u64, fed_at: u64) -> bool {
        let limit = if fed_at == 0 { self.start_ms.unwrap_or(self.timeout_ms).max(self.timeout_ms) } else { self.timeout_ms };
        cycle.saturating_sub(fed_at) > cycles(limit)
    }
}

impl Default for Board {
    fn default() -> Board {
        Board::bare()
    }
}

impl Board {
    /// The chip alone: nothing wired to it.
    pub fn bare() -> Board {
        Board {
            pins: Vec::new(),
            analog: Vec::new(),
            mux: None,
            muxed: Vec::new(),
            looped: Vec::new(),
            shift_registers: Vec::new(),
            pulses: Vec::new(),
            repeaters: Vec::new(),
            responders: Vec::new(),
            eeprom: None,
            can_in: Vec::new(),
            key: None,
            power_hold: None,
            pwm_senses: Vec::new(),
            watchdog: None,
            waves: Vec::new(),
            outputs: Vec::new(),
            switches: Vec::new(),
        }
    }
}

/// A chip on a serial channel and select pin that answers each command with a fixed reply
/// ([`Responder`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResponderWiring {
    /// The serial channel it is on.
    pub channel: usize,
    /// Its select pin: port data register and bit mask (selected while low).
    pub select: (u32, u16),
    /// (command, reply): the reply is clocked out in the selection after the command's.
    pub answers: Vec<(u8, u8)>,
}

/// The board's serial EEPROM.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EepromWiring {
    /// The serial channel it is on.
    pub channel: usize,
    /// Its select pin: port data register and bit mask (selected while low).
    pub select: (u32, u16),
    pub size: usize,
    pub address_bytes: u8,
    /// Contents (blank, 0xff, past them): a dump of a vehicle's own. Set for a run.
    #[serde(skip)]
    pub contents: Vec<u8>,
}

/// A CAN message the firmware sent: how often, and its last contents.
#[derive(Debug, Clone, Serialize)]
pub struct Sent {
    pub controller: usize,
    pub id: u16,
    pub count: usize,
    /// Mean time between sends.
    pub period_ms: f64,
    pub first_ms: f64,
    pub last: Vec<u8>,
}

/// What a run did.
#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub stop: Option<Stop>,
    pub pc: u32,
    pub ms: f64,
    pub interrupts: BTreeMap<u8, u64>,
    pub can_sent: Vec<Sent>,
    /// Frames fed in that no receive mailbox held.
    pub can_dropped: usize,
    /// Frames fed in that a newer one of the same identifier replaced before the firmware
    /// read its mailbox.
    can_overrun: usize,
    /// Each controller's mailboxes: (number, identifier, configuration: 0 send, 2 receive).
    pub mailboxes: Vec<Vec<(u32, u16, u32)>>,
    /// Bytes sent per serial channel.
    pub serial_sent: Vec<usize>,
    /// Peripheral registers by use, most used first: (address, reads, writes).
    pub registers: Vec<(u32, u64, u64)>,
    /// The last instructions run, when the run stopped on an error.
    pub last_pcs: Vec<u32>,
}

/// A running board.
pub struct Sim {
    pub machine: Machine,
    pub chip: Rc<RefCell<Sh7058>>,
    /// The on-chip flash's controller and the routines the code has downloaded from it
    /// ([`crate::sh::sh7058::flash`]): what reprograms the image.
    pub flash: Rc<RefCell<FlashCtl>>,
    /// The engine the controller runs, if any.
    pub engine: Option<Engine>,
    /// Other controllers on its CAN buses.
    pub peers: Vec<Box<dyn CanPeer>>,
    /// Frames of each controller already given to the peers.
    peer_seen: Vec<usize>,
    ms: u64,
    can_in: Vec<(usize, u64, u64, u16, Vec<u8>)>,
    /// The board's square waves: input, period, next falling edge.
    pulses: Vec<(Input, u64, u64)>,
    /// The board's key input and power-hold output ([`Board::key`], [`Board::power_hold`]).
    pub key: Option<(u32, u16)>,
    pub power_hold: Option<(u32, u16)>,
    /// The board's named switches ([`Board::switches`]).
    pub switches: Vec<Switch>,
    /// The key is on (until [`Sim::key_off`]).
    pub ignition: bool,
    /// When the board lost power after key-off, ms from reset.
    pub power_off_ms: Option<f64>,
    pub watchdog: Option<Watchdog>,
    /// The board lost power to its watchdog (not by releasing its power relay).
    pub watchdog_bit: bool,
    /// The CAN controller its diagnostic connector is on, when known (a rig's).
    pub diagnostic_can: Option<usize>,
    /// The last run stopped at a `stop_at` address: the next one runs past it.
    resume: bool,
    /// A flash routine running: its entry, the cycle it ends at and its result.
    flash_busy: Option<(u32, u64, u32)>,
}

impl Sim {
    /// The board with `image` in flash, at reset.
    pub fn new(image: &Image, board: &Board) -> Sim {
        let mut chip = Sh7058::new();
        let off = board.switches.iter().map(|s| (s.pin.0, s.pin.1, if s.on_high { 0 } else { s.pin.1 }));
        let key = board.key.iter().map(|k| (k.0, k.1, k.1));
        for (dr, mask, level) in board.pins.iter().copied().chain(off).chain(key) {
            let (m, l) = chip.pins.get(&dr).copied().unwrap_or((0, 0));
            chip.pins.insert(dr, (m | mask, (l & !mask) | (level & mask)));
        }
        for &(ch, v) in &board.analog {
            if let Some(a) = chip.analog.get_mut(ch) {
                *a = v;
            }
        }
        chip.mux = board.mux.clone();
        chip.looped = board.looped.clone();
        chip.pwm_senses = board.pwm_senses.clone();
        chip.fed = board.watchdog.map(|w| (w.register, w.mask));
        chip.waves = board.waves.clone();
        chip.outputs = board.outputs.clone();
        for &(ch, at, v) in &board.muxed {
            chip.muxed.insert((ch, at), v);
        }
        if let Some(e) = &board.eeprom {
            chip.spi.push(SpiWiring::new(e.channel, e.select, Box::new(Eeprom25::new(e.size, e.address_bytes, &e.contents))));
        }
        for (channel, pattern) in &board.repeaters {
            chip.spi.push(SpiWiring::new(*channel, (0, 0), Box::new(Repeater::new(pattern.clone()))));
        }
        for r in &board.responders {
            chip.spi.push(SpiWiring::new(r.channel, r.select, Box::new(Responder::new(r.answers.clone()))));
        }
        for &(channel, dr, mask) in &board.shift_registers {
            chip.spi.push(SpiWiring::new(channel, (dr, mask), Box::<ShiftRegister>::default()));
        }
        let pulses = board.pulses.iter().filter_map(|(name, ms)| Some((chip.input(name)?, cycles(*ms).max(2), cycles(*ms)))).collect();
        let chip = Rc::new(RefCell::new(chip));
        let mut machine = Machine::new(image);
        // Before the chip, which holds every register above IO_BASE.
        let flash = Rc::new(RefCell::new(FlashCtl::default()));
        machine.add_device(Box::new(flash.clone()));
        machine.add_device(Box::new(chip.clone()));
        // The last instructions, for a fault report; set `machine.history_len` for more.
        machine.history_len = 40;
        machine.reset();
        Sim {
            machine,
            chip,
            flash,
            can_in: board.can_in.clone(),
            engine: None,
            peers: Vec::new(),
            peer_seen: Vec::new(),
            ms: 0,
            pulses,
            key: board.key,
            switches: board.switches.clone(),
            power_hold: board.power_hold,
            ignition: true,
            power_off_ms: None,
            watchdog: board.watchdog,
            watchdog_bit: false,
            diagnostic_can: None,
            resume: false,
            flash_busy: None,
        }
    }

    /// A copy of the whole board as it is now — processor, memory, chip, flash controller,
    /// devices, engine —
    /// that runs on from here independently of this one (a checkpoint: run the copy, keep the
    /// original to go back to). The peers are the caller's (often shared with it through
    /// `Rc`): it copies them and passes the copies, in the order of [`Sim::peers`]. Err if a
    /// device on the board cannot be copied ([`crate::sh::sh7058::chip::SyncSerialDevice::fork`]) or the peers
    /// are not one for one.
    pub fn fork(&self, peers: Vec<Box<dyn CanPeer>>) -> Result<Sim, String> {
        if peers.len() != self.peers.len() {
            return Err(format!("{} peers given for {}", peers.len(), self.peers.len()));
        }
        let chip = self.chip.borrow();
        if let Some(w) = chip.spi.iter().find(|w| w.device.fork().is_none()) {
            return Err(format!("the SPI device on channel {} cannot be copied", w.channel));
        }
        let chip = Rc::new(RefCell::new(chip.clone()));
        let flash = Rc::new(RefCell::new(self.flash.borrow().clone()));
        let mut machine = self.machine.clone();
        // In the order Sim::new adds them: the flash controller before the chip.
        machine.add_device(Box::new(flash.clone()));
        machine.add_device(Box::new(chip.clone()));
        Ok(Sim {
            machine,
            chip,
            flash,
            flash_busy: self.flash_busy,
            engine: self.engine.clone(),
            peers,
            peer_seen: self.peer_seen.clone(),
            ms: self.ms,
            can_in: self.can_in.clone(),
            pulses: self.pulses.clone(),
            key: self.key,
            power_hold: self.power_hold,
            switches: self.switches.clone(),
            ignition: self.ignition,
            power_off_ms: self.power_off_ms,
            watchdog: self.watchdog,
            diagnostic_can: self.diagnostic_can,
            watchdog_bit: self.watchdog_bit,
            resume: self.resume,
        })
    }

    /// Turn the key off: the key input goes low, the controllers on the ignition feed (the
    /// peers) fall silent and a held engine stops. The board stays powered while the
    /// firmware holds its power relay ([`Sim::run_powered`]).
    pub fn key_off(&mut self) {
        if let Some((dr, mask)) = self.key {
            let mut chip = self.chip.borrow_mut();
            let (m, l) = chip.pins.get(&dr).copied().unwrap_or((0, 0));
            chip.pins.insert(dr, (m | mask, l & !mask));
        }
        self.ignition = false;
        if let Some(e) = &mut self.engine {
            e.controls.starter = false;
            if e.controls.hold_rpm.is_some() {
                e.controls.hold_rpm = Some(0.0);
            }
        }
    }

    /// Set the switch named `name` on or off; false when the board has no such switch.
    pub fn set_switch(&mut self, name: &str, on: bool) -> bool {
        let Some(s) = self.switches.iter().find(|s| s.name == name) else { return false };
        let (dr, mask) = s.pin;
        let mut chip = self.chip.borrow_mut();
        let (m, l) = chip.pins.get(&dr).copied().unwrap_or((0, 0));
        let level = if on == s.on_high { mask } else { 0 };
        chip.pins.insert(dr, (m | mask, (l & !mask) | level));
        true
    }

    /// Turn the key back on while the board still has power (in its after-run): the key
    /// input goes high and the peers come back. A board that has lost power starts again from
    /// reset instead (a new [`Sim`] with the state it kept).
    pub fn key_on(&mut self) {
        if let Some((dr, mask)) = self.key {
            let mut chip = self.chip.borrow_mut();
            let (m, l) = chip.pins.get(&dr).copied().unwrap_or((0, 0));
            chip.pins.insert(dr, (m | mask, l | mask));
        }
        self.ignition = true;
    }

    /// Whether the processor is being reset with the key on: the chip's own watchdog armed to
    /// reset and overflowed, or the board's watchdog left unfed. The board starts again from
    /// reset, its RAM and flash as they are (the owner of the `Sim` restarts it).
    pub fn reset_due(&self) -> bool {
        let chip = self.chip.borrow();
        chip.watchdog_reset(self.machine.cycle) || (self.ignition && self.watchdog.is_some_and(|w| w.starved(self.machine.cycle, chip.fed_at)))
    }

    /// Whether its own code has programmed or erased its flash since it started.
    pub fn reprogrammed(&self) -> bool {
        self.flash.borrow().ops.iter().any(|o| !matches!(o, FlashOp::Init { .. }))
    }

    /// Whether the board has power: the key is on, or the firmware holds its power relay.
    pub fn powered(&self) -> bool {
        self.ignition || self.power_hold.is_none_or(|(dr, mask)| self.chip.borrow().io.get(dr, 2) as u16 & mask != 0)
    }

    /// Run `n` cycles as [`Sim::run`], ending early when the board loses power (after
    /// key-off, the firmware released its power relay): [`Sim::power_off_ms`] says when.
    pub fn run_powered(&mut self, n: u64) -> Option<Stop> {
        let end = self.machine.cycle + n;
        let step = cycles(1.0);
        while self.machine.cycle < end {
            let starved = !self.ignition && self.watchdog.is_some_and(|w| w.starved(self.machine.cycle, self.chip.borrow().fed_at));
            if starved || !self.powered() {
                self.watchdog_bit = starved;
                self.power_off_ms.get_or_insert(self.machine.cycle as f64 / step as f64);
                return None;
            }
            if let Some(s) = self.run(step.min(end - self.machine.cycle)) {
                return Some(s);
            }
        }
        None
    }

    /// Run `n` cycles (or until the CPU stops on an error).
    pub fn run(&mut self, n: u64) -> Option<Stop> {
        let end = self.machine.cycle + n;
        // The board's square waves, scheduled to the end of this run.
        {
            let mut chip = self.chip.borrow_mut();
            for (input, period, next) in &mut self.pulses {
                while *next <= end {
                    chip.edge(*next, *input, false);
                    chip.edge(*next + *period / 2, *input, true);
                    *next += *period;
                }
            }
        }
        let mut next_in = self.can_in.iter().map(|f| f.1).min().unwrap_or(u64::MAX);
        let mut next_turn = self.machine.cycle;
        let ms_cycles = cycles(1.0);
        let mut next_ms = if self.peers.is_empty() { u64::MAX } else { (self.ms + 1) * ms_cycles };
        while self.machine.cycle < end {
            if self.machine.cycle >= next_ms {
                self.ms += 1;
                next_ms = (self.ms + 1) * ms_cycles;
                self.tick_peers();
            }
            if self.machine.cycle >= next_turn {
                let mut starter = None;
                if let Some(e) = &mut self.engine {
                    next_turn = self.machine.cycle + ENGINE_STEP;
                    e.turn(&mut *self.chip.borrow_mut(), next_turn + ENGINE_STEP);
                    // The start signal: a `starter` switch follows the starter motor.
                    starter = Some(e.controls.starter);
                } else {
                    next_turn = u64::MAX;
                }
                if let Some(on) = starter {
                    self.set_switch("starter", on);
                }
            }
            if self.machine.cycle >= next_in {
                let now = self.machine.cycle;
                let mut chip = self.chip.borrow_mut();
                for f in &mut self.can_in {
                    if f.1 <= now {
                        chip.receive(f.0, CanFrame { cycle: now, id: f.3, data: f.4.clone() });
                        f.1 = if f.2 > 0 { f.1 + f.2 } else { u64::MAX };
                    }
                }
                next_in = self.can_in.iter().map(|f| f.1).min().unwrap_or(u64::MAX);
            }
            // A downloaded flash routine called: run it here and return.
            if self.machine.at_stop() && self.flash_call() {
                continue;
            }
            // An address asked to stop at (`Machine::stop_at`): stop before it runs. Run on
            // and it is passed.
            if self.machine.at_stop() && !std::mem::take(&mut self.resume) {
                self.resume = true;
                return Some(Stop::StopAddress { at: self.machine.pc });
            }
            self.resume = false;
            // Asleep, the CPU skips ahead to the next thing the chip or the board does. Until
            // then nothing above has anything to do: the CPU runs on to it (or to a stop
            // address, or a write the flash controller may act on).
            self.machine.wake_by = next_ms.min(next_turn).min(next_in).min(end).min(self.flash_busy.map_or(u64::MAX, |b| b.1));
            if let Err(s) = self.machine.run_to(self.machine.wake_by) {
                return Some(s);
            }
            if self.flash.borrow().requested.is_some() {
                self.flash_download();
            }
        }
        None
    }

    /// Carry out a download the code asked the flash controller for: the result byte (DPFR)
    /// at the address, and the routine's entry points answered from now on.
    fn flash_download(&mut self) {
        let Some((base, dpfr, routine)) = self.flash.borrow_mut().requested.take() else { return };
        self.machine.set_memory(base, &[dpfr]);
        if let Some(r) = routine {
            let mut f = self.flash.borrow_mut();
            f.loaded.insert(base, r);
            f.ready.remove(&base);
            self.machine.stop_at.insert(base + 16);
            self.machine.stop_at.insert(base + 32);
        }
    }

    /// The CPU is at a downloaded flash routine's entry: run it (initialise, program a line,
    /// erase a block) on the image, give its result in r0, return to the caller once its time
    /// has passed. Meanwhile the CPU stays at the entry taking interrupts, as on the chip (a
    /// loader's tick feeds its watchdog, its CAN interrupt answers while a block erases).
    /// False when the address is not one.
    fn flash_call(&mut self) -> bool {
        if let Some((_, until, result)) = self.flash_busy.filter(|b| b.0 == self.machine.pc) {
            if self.machine.cycle >= until {
                self.flash_busy = None;
                self.machine.wake();
                self.machine.r[0] = result;
                self.machine.pc = self.machine.pr;
            } else {
                self.machine.wait_for_interrupt();
                // Run on: the next step sleeps until an interrupt or the routine's end.
                let _ = self.machine.step();
            }
            return true;
        }
        let Some((base, routine, init)) = self.flash.borrow().entry(self.machine.pc) else { return false };
        let (r4, r5) = (self.machine.r[4], self.machine.r[5]);
        let size = self.machine.image().bytes.len() as u32;
        let (result, ms, op) = if init {
            let result = u32::from(r4 == 0) * flash::SF;
            if result == 0 {
                self.flash.borrow_mut().ready.insert(base, routine);
            }
            (result, 0.05, FlashOp::Init { routine, fpefeq: r4, result })
        } else {
            let (ready, unlocked) = {
                let f = self.flash.borrow();
                (f.ready.contains_key(&base), f.unlocked())
            };
            match routine {
                Routine::Program => {
                    let result = if !ready {
                        flash::SF
                    } else if !unlocked {
                        flash::SF | flash::FK
                    } else if r5 % flash::LINE as u32 != 0 || r5.saturating_add(flash::LINE as u32) > size {
                        flash::SF | flash::WA
                    } else {
                        let data: Vec<u8> = (0..flash::LINE as u32).map(|i| self.machine.peek(r4.wrapping_add(i), 1).unwrap_or(0xff) as u8).collect();
                        let old = &self.machine.image().bytes[r5 as usize..r5 as usize + flash::LINE];
                        let new: Vec<u8> = old.iter().zip(&data).map(|(o, d)| o & d).collect();
                        let ok = new == data;
                        self.machine.set_memory(r5, &new);
                        if ok { 0 } else { flash::SF | flash::WD }
                    };
                    (result, flash::PROGRAM_MS, FlashOp::Program { from: r4, to: r5, result })
                }
                Routine::Erase => {
                    let span = self.flash.borrow().block(r4).filter(|&(_, end)| end <= size);
                    let (result, ms) = match span {
                        _ if !ready => (flash::SF, 0.0),
                        _ if !unlocked => (flash::SF | flash::FK, 0.0),
                        None => (flash::SF | flash::WA, 0.0),
                        Some((lo, hi)) => {
                            self.machine.set_memory(lo, &vec![0xff; (hi - lo) as usize]);
                            (0, f64::from(hi - lo) / 1024.0 * flash::ERASE_MS_PER_KB)
                        }
                    };
                    (result, ms, FlashOp::Erase { block: r4, result })
                }
            }
        };
        self.flash.borrow_mut().ops.push(op);
        self.flash_busy = Some((self.machine.pc, self.machine.cycle + cycles(ms), result));
        true
    }

    /// Take the frames the firmware sent on CAN controller `k` that the peers have already
    /// been given (all of them without peers): memory stays flat over a long run, and no peer
    /// misses one.
    pub fn take_sent(&mut self, k: usize) -> Vec<CanFrame> {
        let mut chip = self.chip.borrow_mut();
        let Some(c) = chip.can.get_mut(k) else { return Vec::new() };
        let n = if self.peers.is_empty() { c.sent.len() } else { self.peer_seen.get(k).copied().unwrap_or(0).min(c.sent.len()) };
        if let Some(seen) = self.peer_seen.get_mut(k) {
            *seen -= n;
        }
        c.sent.drain(..n).collect()
    }

    /// Give the peers what the firmware sent and the firmware what they send.
    fn tick_peers(&mut self) {
        let mut chip = self.chip.borrow_mut();
        self.peer_seen.resize(chip.can.len(), 0);
        let mut sent = Vec::new();
        for (k, c) in chip.can.iter().enumerate() {
            sent.extend(c.sent[self.peer_seen[k]..].iter().map(|f| (k, f.clone())));
            self.peer_seen[k] = c.sent.len();
        }
        let rpm = self.engine.as_ref().map(|e| e.rpm);
        let lift = self.engine.as_ref().and_then(|e| e.intake_lift());
        let mut out = Vec::new();
        // The other controllers are on the ignition feed.
        if self.ignition {
            for p in &mut self.peers {
                if let Some(l) = lift {
                    p.engine_lift(l);
                }
                p.tick(self.ms, &sent, rpm, &mut out);
            }
        }
        let now = self.machine.cycle;
        for (k, mut f) in out {
            if k < chip.can.len() {
                f.cycle = now;
                chip.receive(k, f);
            }
        }
        if let Some(e) = &mut self.engine {
            e.peer_load_nm = self.peers.iter().map(|p| p.load_nm()).sum();
            e.lift_command = if self.ignition { self.peers.iter().find_map(|p| p.lift_command()) } else { None };
        }
    }

    pub fn report(&self, stop: Option<Stop>) -> Report {
        let chip = self.chip.borrow();
        let ms = |c: u64| c as f64 * 1000.0 / CPU_HZ as f64;
        let mut can_sent = Vec::new();
        for (k, c) in chip.can.iter().enumerate() {
            let mut by: BTreeMap<u16, Vec<&CanFrame>> = BTreeMap::new();
            for f in &c.sent {
                by.entry(f.id).or_default().push(f);
            }
            for (id, fs) in by {
                let (first, last) = (fs[0], fs[fs.len() - 1]);
                let period = if fs.len() > 1 { ms(last.cycle - first.cycle) / (fs.len() - 1) as f64 } else { 0.0 };
                can_sent.push(Sent {
                    controller: k,
                    id,
                    count: fs.len(),
                    period_ms: (period * 100.0).round() / 100.0,
                    first_ms: (ms(first.cycle) * 100.0).round() / 100.0,
                    last: last.data.clone(),
                });
            }
        }
        let mut registers: Vec<(u32, u64, u64)> = chip.io.uses.iter().map(|(a, u)| (*a, u.reads, u.writes)).collect();
        registers.sort_by_key(|r| std::cmp::Reverse(r.1 + r.2));
        registers.truncate(60);
        Report {
            stop: stop.clone(),
            pc: self.machine.pc,
            ms: ms(self.machine.cycle),
            interrupts: self.machine.taken.clone(),
            can_sent,
            can_dropped: chip.can.iter().map(|c| c.dropped.len()).sum(),
            can_overrun: chip.can.iter().map(|c| c.overrun).sum(),
            mailboxes: (0..chip.can.len()).map(|k| chip.mailboxes(k).filter(|b| b.1 != 0).collect()).collect(),
            serial_sent: chip.serial.iter().map(|s| s.sent.len()).collect(),
            registers,
            last_pcs: if stop.is_some() { self.machine.history.iter().copied().collect() } else { Vec::new() },
        }
    }
}
