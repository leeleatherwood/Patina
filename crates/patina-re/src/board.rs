//! A controller image on its emulated board, whichever chip it is: the [`Target`] the
//! bring-up report reads, and the [`Board`] the virtual car and the simulation sessions run.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::Serialize;

use crate::cpu32::board::Rig32;
use crate::plant::engine::{Controls, Engine};
use crate::rig::EcuState;
use crate::sh::emu::{Access, Stop};
use crate::sh::sh7058::board::Sim;
use crate::{Image, Insn};

/// What an address is to the controller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Region {
    /// In the image (flash): constants and code.
    Image,
    Ram,
    /// A peripheral register, with the unit of the chip (or board) model that behaves for it;
    /// `None`: kept as plain storage.
    Register(Option<String>),
    Unmapped,
}

impl Region {
    pub fn describe(&self) -> String {
        match self {
            Region::Image => "image".into(),
            Region::Ram => "RAM".into(),
            Region::Register(Some(u)) => format!("register ({u})"),
            Region::Register(None) => "register, not modelled (plain storage)".into(),
            Region::Unmapped => "unmapped".into(),
        }
    }
}

/// A frame on one of the controller's networks: a CAN frame (`bus` its CAN controller, `id`
/// its identifier), or a J1850 frame (`id` its three header bytes, `data` the rest).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Frame {
    pub bus: usize,
    pub id: u32,
    pub data: Vec<u8>,
}

/// The network the controller's diagnostic connector is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wire {
    /// CAN, on this CAN controller of the chip.
    Can(usize),
    J1850,
}

/// A controller image running on its board, as the bring-up report sees it.
pub trait Target {
    /// Emulated cycles per second.
    fn hz(&self) -> f64;
    fn cycle(&self) -> u64;
    /// Run `n` cycles; the reason when the CPU stopped for good.
    fn run(&mut self, n: u64) -> Option<String>;
    fn pc(&self) -> u32;
    fn vbr(&self) -> u32;
    fn asleep(&self) -> bool;
    /// The instructions run last, oldest first ([`Target::keep_history`] of them).
    fn history(&self) -> Vec<u32>;
    fn keep_history(&mut self, n: usize);
    /// Interrupts and exceptions taken: vector → count.
    fn taken(&self) -> BTreeMap<u8, u64>;
    fn peek(&self, addr: u32, size: u8) -> Option<u32>;
    /// Keep the reads made by instructions in `span` from now on (`None`: stop); returns
    /// those kept so far, taken out.
    fn read_span(&mut self, span: Option<(u32, u32)>) -> Vec<Access>;
    fn image(&self) -> &Image;
    fn decode(&self, addr: u32) -> Option<Insn>;
    /// The vector numbers that are hardware interrupts.
    fn interrupt_vectors(&self) -> Vec<u8>;
    fn region(&self, addr: u32) -> Region;
    /// Peripheral registers used: (address, reads, writes).
    fn registers(&self) -> Vec<(u32, u64, u64)>;
    /// A mark that changes each time the board's watchdog is fed (`None`: none known).
    fn feed_mark(&self) -> Option<u64>;
    /// The watchdog's timeout, ms, when the board says.
    fn watchdog_ms(&self) -> Option<f64>;
    /// Whether the processor is due a reset (a watchdog run out with the key on).
    fn reset_due(&self) -> bool;
    /// Frames sent since last taken.
    fn take_frames(&mut self) -> Vec<Frame>;
    fn wire(&self) -> Option<Wire>;
    /// A frame for the controller to receive (CAN: on controller `bus`).
    fn send(&mut self, f: &Frame);
    /// Watch an address range: writes (and reads too with `reads`) kept with pc, value, time.
    fn watch(&mut self, from: u32, len: u32, reads: bool);
    /// The watched accesses so far, taken out: (writes, reads).
    fn take_watched(&mut self) -> (Vec<Access>, Vec<Access>);
}

/// The emulated controller: an SH7058 board ([`Sim`]) or an MC68336 one ([`Rig32`]), as the
/// rig's chip decides.
pub enum Board {
    Sh(Box<Sim>),
    Cpu32(Box<Rig32>),
}

impl Board {
    /// Instructions run.
    pub fn cycle(&self) -> u64 {
        match self {
            Board::Sh(s) => s.machine.cycle,
            Board::Cpu32(r) => r.machine.cycle,
        }
    }

    pub fn engine(&self) -> Option<&Engine> {
        match self {
            Board::Sh(s) => s.engine.as_ref(),
            Board::Cpu32(r) => r.engine.as_ref(),
        }
    }

    pub fn engine_mut(&mut self) -> Option<&mut Engine> {
        match self {
            Board::Sh(s) => s.engine.as_mut(),
            Board::Cpu32(r) => r.engine.as_mut(),
        }
    }

    /// The byte at `addr` as the code reads it (devices aside); `None` where unset.
    /// How many analog inputs the chip has.
    pub fn analog_inputs(&self) -> usize {
        match self {
            Board::Sh(s) => s.chip.borrow().analog.len(),
            Board::Cpu32(r) => r.chip.borrow().analog.len(),
        }
    }

    /// The positions of the board's analog multiplexer in front of input `channel` (0: none
    /// there).
    pub fn mux_positions(&self, channel: usize) -> u32 {
        match self {
            Board::Sh(s) => s.chip.borrow().mux.as_ref().filter(|m| m.channels.contains(&channel)).map_or(0, |m| m.mask + 1),
            Board::Cpu32(_) => 0,
        }
    }

    /// The analog inputs behind the board's multiplexer.
    pub fn mux_channels(&self) -> Vec<usize> {
        match self {
            Board::Sh(s) => s.chip.borrow().mux.as_ref().map_or(Vec::new(), |m| m.channels.clone()),
            Board::Cpu32(_) => Vec::new(),
        }
    }

    /// Whether the board wires analog input `channel` back from a port output at every
    /// position of its multiplexer: it reads the port, not what is set on it.
    pub fn analog_looped(&self, channel: usize) -> bool {
        match self {
            Board::Sh(s) => s.chip.borrow().looped.iter().any(|l| l.channel == channel && l.position.is_none()),
            Board::Cpu32(_) => false,
        }
    }

    /// The 10-bit reading set on analog input `channel` (at `position` of the board's
    /// multiplexer: None when the position has no reading of its own and falls back to the
    /// channel's).
    pub fn analog(&self, channel: usize, position: Option<u32>) -> Option<u16> {
        match (self, position) {
            (Board::Sh(s), Some(p)) => s.chip.borrow().muxed.get(&(channel, p)).copied(),
            (Board::Sh(s), None) => s.chip.borrow().analog.get(channel).copied(),
            (Board::Cpu32(r), None) => r.chip.borrow().analog.get(channel).copied(),
            (Board::Cpu32(_), Some(_)) => None,
        }
    }

    /// Set the 10-bit reading on analog input `channel` (at `position` of the board's
    /// multiplexer); None at a position takes the position's own reading away. An engine
    /// sensor wired there writes over it at its next step: take it off the engine first.
    pub fn set_analog(&mut self, channel: usize, position: Option<u32>, reading: Option<u16>) {
        match (self, position) {
            (Board::Sh(s), Some(p)) => {
                let mut c = s.chip.borrow_mut();
                match reading {
                    Some(v) => c.muxed.insert((channel, p), v),
                    None => c.muxed.remove(&(channel, p)),
                };
            }
            (Board::Sh(s), None) => {
                if let (Some(a), Some(v)) = (s.chip.borrow_mut().analog.get_mut(channel), reading) {
                    *a = v;
                }
            }
            (Board::Cpu32(r), None) => {
                if let (Some(a), Some(v)) = (r.chip.borrow_mut().analog.get_mut(channel), reading) {
                    *a = v;
                }
            }
            (Board::Cpu32(_), Some(_)) => {}
        }
    }

    pub fn peek(&self, addr: u32) -> Option<u8> {
        match self {
            Board::Sh(s) => s.machine.peek(addr, 1).map(|b| b as u8),
            Board::Cpu32(r) => r.peek(addr),
        }
    }

    pub fn pin_byte(&mut self, addr: u32, mask: u8, value: u8) {
        match self {
            Board::Sh(s) => s.machine.pin_byte(addr, mask, value),
            Board::Cpu32(r) => r.machine.pin_byte(addr, mask, value),
        }
    }

    pub fn unpin_byte(&mut self, addr: u32) {
        match self {
            Board::Sh(s) => s.machine.unpin_byte(addr),
            Board::Cpu32(r) => r.machine.unpin_byte(addr),
        }
    }

    pub fn set_memory(&mut self, addr: u32, bytes: &[u8]) {
        match self {
            Board::Sh(s) => s.machine.set_memory(addr, bytes),
            Board::Cpu32(r) => r.machine.set_memory(addr, bytes),
        }
    }

    /// The addresses whose writes are kept.
    pub fn watch(&mut self) -> &mut BTreeSet<u32> {
        match self {
            Board::Sh(s) => &mut s.machine.watch,
            Board::Cpu32(r) => &mut r.machine.watch,
        }
    }

    /// The watched writes and the watched reads since the last call.
    pub fn take_watched(&mut self) -> (Vec<Access>, Vec<Access>) {
        let m = match self {
            Board::Sh(s) => (&mut s.machine.watched, &mut s.machine.watched_reads),
            Board::Cpu32(r) => (&mut r.machine.watched, &mut r.machine.watched_reads),
        };
        (std::mem::take(m.0), std::mem::take(m.1))
    }

    pub fn set_watch_reads(&mut self, on: bool) {
        match self {
            Board::Sh(s) => s.machine.watch_reads = on,
            Board::Cpu32(r) => r.machine.watch_reads = on,
        }
    }

    /// The read and write logs (`Machine::read_log`, `Machine::write_log`).
    #[allow(clippy::type_complexity)]
    pub fn logs(&mut self) -> (&mut Option<HashSet<(u32, u32, u8)>>, &mut Option<HashSet<(u32, u32)>>) {
        match self {
            Board::Sh(s) => (&mut s.machine.read_log, &mut s.machine.write_log),
            Board::Cpu32(r) => (&mut r.machine.read_log, &mut r.machine.write_log),
        }
    }

    /// Turn the key on (from the after-run).
    pub fn key_on(&mut self) {
        match self {
            Board::Sh(s) => s.key_on(),
            Board::Cpu32(r) => r.key(true),
        }
    }

    /// Run `n` cycles, on battery after the key is off when `after_run`; why the CPU stopped
    /// for good, if it did.
    pub fn run(&mut self, n: u64, after_run: bool) -> Option<String> {
        match self {
            Board::Sh(s) => if after_run { s.run_powered(n) } else { s.run(n) }.map(|x| format!("{x:?}")),
            Board::Cpu32(r) => match r.run_cycles(n) {
                Stop::StepLimit => None,
                x => Some(format!("{x:?}")),
            },
        }
    }

    /// Whether the controller has powered itself down (after the key went off).
    pub fn powered_down(&self) -> bool {
        match self {
            Board::Sh(s) => s.power_off_ms.is_some(),
            Board::Cpu32(r) => r.powered_down(),
        }
    }

    /// What powered it down.
    pub fn power_down_cause(&self) -> &'static str {
        match self {
            Board::Sh(s) if s.watchdog_bit => "its watchdog",
            Board::Sh(_) => "its power relay",
            Board::Cpu32(_) => "its own power-down",
        }
    }

    /// Whether a watchdog is due to reset it with the key on.
    pub fn reset_due(&self) -> bool {
        matches!(self, Board::Sh(s) if s.reset_due())
    }

    /// What it keeps across a key cycle (EEPROM, RAM).
    pub fn state(&self) -> EcuState {
        match self {
            Board::Sh(s) => EcuState::of(s),
            Board::Cpu32(r) => EcuState::of32(r),
        }
    }
}

/// The engine's controls from the driver's: its own starter kept, and with a cable throttle
/// (no motor for the controller to drive) the plate on the pedal.
pub fn driven(e: &Engine, c: Controls) -> Controls {
    let throttle = if e.spec.throttle_motor.is_none() { c.throttle.max(c.pedal) } else { c.throttle };
    Controls { starter: e.controls.starter, throttle, ..c }
}
