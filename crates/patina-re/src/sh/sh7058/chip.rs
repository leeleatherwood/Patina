//! The SH705x chip's on-chip peripherals, as [`crate::sh::emu::Device`]s for running a whole image.
//!
//! Built only as far as firmware is seen to use them: [`Io`] is the register file every
//! peripheral register falls back to — reads give what was last written (or the reset value)
//! — and it counts each register's reads and writes, which shows what a boot run uses and
//! where it waits.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::plant::engine::{ChipView, EngineIo, InputId};
use crate::sh::emu::{Device, Irq, Transfer};

/// Start of the peripheral area on the SH7058 / SH7059 (on-chip RAM ends below it).
pub const IO_BASE: u32 = 0xffff_c000;
/// Start of the SH7058's 48 KB on-chip RAM (it ends at [`IO_BASE`]), inside the SH-2 family's
/// on-chip area ([`crate::sh::ONCHIP_BASE`]).
pub const RAM_BASE: u32 = 0xffff_0000;
const _: () = assert!(RAM_BASE >= crate::sh::ONCHIP_BASE && RAM_BASE < IO_BASE);

/// Reads and writes of one register.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Use {
    pub reads: u64,
    pub writes: u64,
    /// The last value written.
    pub last: Option<u32>,
}

/// Peripheral registers as plain storage, with their use counted.
#[derive(Debug, Clone)]
pub struct Io {
    /// The I/O area from [`IO_BASE`] up, flat (every access goes through here: a map was
    /// a measurable share of the emulator's time).
    regs: Vec<u8>,
    /// Anything below it.
    other: BTreeMap<u32, u8>,
    pub uses: BTreeMap<u32, Use>,
}

impl Default for Io {
    fn default() -> Io {
        Io { regs: vec![0; (u32::MAX - IO_BASE) as usize + 1], other: BTreeMap::new(), uses: BTreeMap::new() }
    }
}

impl Io {
    pub fn new() -> Io {
        Io::default()
    }

    fn byte(&self, addr: u32) -> u8 {
        match addr.checked_sub(IO_BASE) {
            Some(k) => self.regs[k as usize],
            None => self.other.get(&addr).copied().unwrap_or(0),
        }
    }

    /// Set a register's value (a reset value, or a status the hardware reports).
    pub fn set(&mut self, addr: u32, size: u8, value: u32) {
        for i in 0..u32::from(size) {
            let (a, b) = (addr.wrapping_add(i), (value >> (8 * (u32::from(size) - 1 - i))) as u8);
            match a.checked_sub(IO_BASE) {
                Some(k) => self.regs[k as usize] = b,
                None => {
                    self.other.insert(a, b);
                }
            }
        }
    }

    pub fn get(&self, addr: u32, size: u8) -> u32 {
        (0..u32::from(size)).fold(0, |v, i| (v << 8) | u32::from(self.byte(addr.wrapping_add(i))))
    }
}

impl Device for Io {
    fn holds(&self, addr: u32) -> bool {
        addr >= IO_BASE
    }
    fn read(&mut self, addr: u32, size: u8, _cycle: u64) -> u32 {
        self.uses.entry(addr).or_default().reads += 1;
        self.get(addr, size)
    }
    fn write(&mut self, addr: u32, size: u8, value: u32, _cycle: u64) {
        let u = self.uses.entry(addr).or_default();
        u.writes += 1;
        u.last = Some(value);
        self.set(addr, size, value);
    }
}

// ---------------------------------------------------------------------------------------- SH7058

/// Register addresses and interrupt vectors of the SH7058 (from a community register header;
/// checked against what firmware does with them, not against the Renesas manual).
pub mod sh7058 {
    pub(crate) const IPR: u32 = 0xffff_ed00; // IPRA..IPRL, 16-bit each
    /// The interrupt control register: bit 15 (NMIL, read only) is the level on the NMI pin,
    /// bit 8 the NMI edge, bits 7–0 the IRQ0–7 sense [M: SH7058S / SH7059 hardware manual
    /// REJ09B0177 §7.3.2].
    pub(crate) const ICR: u32 = 0xffff_ed18;
    pub(crate) const CMSTR: u32 = 0xffff_f710;
    pub(crate) const CMT: [u32; 2] = [0xffff_f712, 0xffff_f718]; // CMCSR, CMCNT (+2), CMCOR (+4)
    pub(crate) const CMT_VECTOR: [u8; 2] = [188, 192];
    pub const SCI: [u32; 5] = [0xffff_f000, 0xffff_f008, 0xffff_f010, 0xffff_f018, 0xffff_f020];
    pub(crate) const SCI_VECTOR: [u8; 5] = [200, 204, 208, 212, 216]; // ERI, RXI, TXI, TEI follow
    /// A/D units: result registers (16-bit, 10 bits left-justified), first channel, count,
    /// ADCSR, ADCR, vector.
    pub(crate) const AD: [(u32, usize, usize, u32, u32, u8); 3] = [
        (0xffff_f800, 0, 12, 0xffff_f818, 0xffff_f819, 190),
        (0xffff_f820, 12, 12, 0xffff_f838, 0xffff_f839, 194),
        (0xffff_f840, 24, 8, 0xffff_f858, 0xffff_f859, 196),
    ];
    pub const TSTR1: u32 = 0xffff_f401;
    /// The advanced pulse controller's POPCR (hardware manual section 12): a pin PULS0–7 whose
    /// bit is set in the low byte goes high at ATU11's compare A, one whose bit is set in the
    /// high byte goes low at its compare B (the VK56DE ECM's coils).
    pub const POPCR: u32 = 0xffff_f700;
    /// Where pins PULS0–7 read back: port data register and bit (as the VK56DE ECM reads them
    /// to see whether a coil is charging: 0x2EFA2).
    pub(crate) const PULS_PINS: [(u32, u16); 8] = [
        (0xffff_f746, 1 << 8),
        (0xffff_f746, 1 << 9),
        (0xffff_f746, 1 << 10),
        (0xffff_f746, 1 << 11),
        (0xffff_f746, 1 << 12),
        (0xffff_f738, 1 << 15),
        (0xffff_f746, 1 << 13),
        (0xffff_f764, 1 << 0),
    ];
    pub(crate) const ATU0_TCNT: u32 = 0xffff_f430;
    /// Port data registers, A to L.
    pub(crate) const PORTS: [u32; 11] =
        [0xffff_f726, 0xffff_f738, 0xffff_f73e, 0xffff_f746, 0xffff_f754, 0xffff_f74e, 0xffff_f764, 0xffff_f72c, 0xffff_f76c, 0xffff_f778, 0xffff_f75e];

    /// Interrupt sources by priority field: (first vector, last vector, IPR register (0 =
    /// IPRA), field (0 = bits 15–12)).
    pub const PRIORITIES: [(u8, u8, u32, u32); 46] = [
        (64, 67, 0, 0),
        (68, 71, 1, 0), // IRQ0-7 (one per field: see priority_field)
        (72, 73, 2, 0),
        (74, 75, 2, 0),
        (76, 79, 2, 1),
        (80, 83, 2, 2),
        (84, 87, 2, 3),
        (88, 91, 3, 0),
        (92, 95, 3, 1),
        (96, 99, 3, 2),
        (100, 103, 3, 3),
        (104, 107, 4, 0),
        (108, 111, 4, 1),
        (112, 115, 4, 2),
        (116, 119, 4, 3),
        (120, 123, 5, 0),
        (124, 127, 5, 1),
        (128, 131, 5, 2),
        (132, 135, 5, 3),
        (136, 139, 6, 0),
        (140, 143, 6, 1),
        (144, 147, 6, 2),
        (148, 151, 6, 3),
        (152, 155, 7, 0),
        (156, 159, 7, 1),
        (160, 163, 7, 2),
        (164, 167, 7, 3),
        (168, 171, 8, 0),
        (172, 175, 8, 1),
        (176, 179, 8, 2),
        (180, 183, 8, 3),
        (184, 187, 9, 0),
        (188, 191, 9, 1),
        (192, 195, 9, 2),
        (196, 199, 9, 3),
        (200, 203, 10, 0),
        (204, 207, 10, 1),
        (208, 211, 10, 2),
        (212, 215, 10, 3),
        (216, 219, 11, 0),
        (220, 223, 11, 1),
        (224, 227, 11, 2),
        (228, 231, 11, 3),
        (0, 0, 0, 0),
        (0, 0, 0, 0),
        (0, 0, 0, 0),
    ];

    /// Which IPR register (0 = IPRA) and field (0 = bits 15–12) holds a source's level.
    pub(crate) fn priority_field(vector: u8) -> Option<(u32, u32)> {
        if (64..=71).contains(&vector) {
            let k = u32::from(vector - 64);
            return Some((k / 4, k % 4));
        }
        PRIORITIES.iter().find(|p| p.1 > 0 && (p.0..=p.1).contains(&vector)).map(|p| (p.2, p.3))
    }
}

/// A free-running 16-bit up-counter with compare registers (an ATU-II channel, as far as
/// modelled): it counts while its start bit is set, at a rate its clock-select field picks;
/// each compare register sets its flag in the status register when the counter reaches it
/// (wrapping), and the flag's interrupt is requested while enabled in the interrupt-enable
/// register. Flags clear when written 0.
#[derive(Debug, Clone)]
pub struct Timer16 {
    tcnt: u32,
    /// Compare registers with their status flag and interrupt vector.
    pub compares: Vec<(u32, u16, u8)>,
    tsr: u32,
    pub tier: u32,
    /// Start register and bit.
    pub start: (u32, u8),
    /// The control register whose low three bits select the clock: φ'/2^n, φ' the
    /// prescaled peripheral clock.
    tcr: Option<u32>,
    from: Option<u64>,
    div: u64,
    /// Counter value at `from`.
    base: u16,
    /// Channel name ("1", "3", ...), for pin names.
    pub name: &'static str,
    /// Per compare register: the TIOR byte and bit shift of its 3-bit I/O field (0xx: compare,
    /// output 1 = low, 2 = high, 3 = toggle on match; 1xx: input capture, 4 rising, 5 falling,
    /// 6-7 both edges). None: always a compare without output.
    io_fields: Vec<Option<(u32, u32)>>,
    /// The last match reported per compare (its cycle), so each is reported once.
    matched: Vec<u64>,
}

/// The ATU's prescaled clock φ' in CPU cycles: peripheral clock / (PSCR + 1), PSCR = 1.
const ATU_PRESCALE: u64 = PCLK_DIV * 2;

impl Timer16 {
    pub fn new(tcnt: u32, compares: Vec<(u32, u16, u8)>, tsr: u32, tier: u32, start: (u32, u8), tcr: Option<u32>) -> Timer16 {
        let n = compares.len();
        Timer16 {
            tcnt,
            compares,
            tsr,
            tier,
            start,
            tcr,
            from: None,
            div: ATU_PRESCALE,
            base: 0,
            name: "",
            io_fields: vec![None; n],
            matched: vec![u64::MAX; n],
        }
    }

    /// Name the channel and give its compares' I/O fields.
    fn with_io(mut self, name: &'static str, io_fields: Vec<Option<(u32, u32)>>) -> Timer16 {
        self.name = name;
        self.io_fields = io_fields;
        self
    }

    /// Compare `j`'s I/O mode (see `io_fields`).
    pub fn mode(&self, io: &Io, j: usize) -> u32 {
        self.io_fields[j].map_or(0, |(a, sh)| (io.get(a, 1) >> sh) & 7)
    }

    /// The cycle compare `j` matches (or matched) counting from the base.
    fn match_cycle(&self, io: &Io, j: usize) -> Option<u64> {
        let from = self.from?;
        Some(from + self.distance(io.get(self.compares[j].0, 2) as u16) * self.div)
    }

    fn elapsed(&self, cycle: u64) -> u64 {
        self.from.map_or(0, |f| (cycle - f) / self.div)
    }

    fn value(&self, cycle: u64) -> u16 {
        (u64::from(self.base) + self.elapsed(cycle)) as u16
    }

    /// Counts from `base` to compare value `g` (a full turn when equal).
    fn distance(&self, g: u16) -> u64 {
        match g.wrapping_sub(self.base) {
            0 => 0x1_0000,
            d => u64::from(d),
        }
    }

    /// Flags set by compare matches since the counter was last taken as base.
    fn flags(&self, io: &Io, cycle: u64) -> u16 {
        if self.from.is_none() {
            return 0;
        }
        let n = self.elapsed(cycle);
        (0..self.compares.len())
            .filter(|&j| self.mode(io, j) < 4 && n >= self.distance(io.get(self.compares[j].0, 2) as u16))
            .fold(0, |f, j| f | self.compares[j].1)
    }

    fn next(&self, io: &Io, cycle: u64) -> Option<u64> {
        let from = self.from?;
        let n = self.elapsed(cycle);
        (0..self.compares.len())
            .filter(|&j| self.mode(io, j) < 4)
            .map(|j| self.distance(io.get(self.compares[j].0, 2) as u16))
            .filter(|&d| d > n)
            .min()
            .map(|d| from + d * self.div)
    }

    /// Take the counter's present value as the base, so later compares count from it.
    fn rebase(&mut self, cycle: u64) {
        if let Some(f) = self.from {
            self.base = self.value(cycle);
            // From the last whole count, so the part of a count already run is not lost (it
            // would slow this counter against the others).
            self.from = Some(cycle - (cycle - f) % self.div);
        }
    }
}

/// A timer input pin the outside world drives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Input {
    /// ATU0 input capture A-D (TIA0-TID0).
    Atu0(u8),
    /// A compare register of `timers[t]` set to input capture.
    Capture(usize, usize),
}

/// Bit 31 of an [`InputId`] marks a capture register: its timer in bits 16–30, its compare in
/// bits 0–15. Clear, the ATU0 input's letter (0 = A).
const CAPTURE_ID: u32 = 0x8000_0000;

impl Input {
    /// The input as the engine holds it.
    fn id(self) -> InputId {
        InputId(match self {
            Input::Atu0(k) => u32::from(k),
            Input::Capture(t, j) => CAPTURE_ID | (t as u32) << 16 | j as u32,
        })
    }

    /// The input an [`Input::id`] stands for.
    fn from_id(InputId(id): InputId) -> Input {
        if id & CAPTURE_ID == 0 { Input::Atu0(id as u8) } else { Input::Capture((id >> 16 & 0x7fff) as usize, (id & 0xffff) as usize) }
    }
}

/// An output pin changing level: a compare-match output or a one-shot pulse.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PinEvent {
    pub cycle: u64,
    /// "TO1A" (channel 1 compare A), "TO8C" (channel 8 one-shot C), ...
    pub pin: String,
    pub high: bool,
}

/// An ATU8 one-shot pulse channel: started by software (DSTR) or by a channel 1 / 2 compare
/// match (TCNR), it drives its pin high while its down-counter runs to zero, then sets its
/// flag and clears its start bit.
#[derive(Debug, Clone, Copy, Default)]
struct OneShot {
    /// Running: started at, ends at.
    run: Option<(u64, u64)>,
}

/// A CAN frame (standard identifier).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CanFrame {
    /// Cycle it was sent (or is to be received) at.
    pub cycle: u64,
    pub id: u16,
    pub data: Vec<u8>,
}

/// An HCAN2 CAN controller (32 mailboxes), as far as modelled: a frame is sent the moment
/// the firmware sets its mailbox's transmit-pending bit (no bus arbitration or errors), and
/// frames given to it are delivered to a receive mailbox holding their identifier. A frame
/// whose mailbox still holds an unread one waits without holding up other identifiers; a newer
/// frame of the same identifier replaces it (an overrun, as the hardware loses one).
#[derive(Debug, Clone)]
pub struct Hcan {
    pub base: u32,
    /// Receive-message and mailbox-empty interrupt vectors.
    pub vectors: (u8, u8),
    pub sent: Vec<CanFrame>,
    pub to_receive: std::collections::VecDeque<CanFrame>,
    /// Frames given to it that no receive mailbox took.
    pub dropped: Vec<CanFrame>,
    /// Frames replaced by a newer one of the same identifier while their mailbox was full.
    pub overrun: usize,
    /// No waiting frame lands before this cycle: one frame time after the firmware last
    /// emptied a mailbox, as the next frame has to cross the bus.
    quiet_until: u64,
    /// When the last frame given to it finishes crossing the bus: a frame lands one frame time
    /// after it is given, frames given together one frame time apart, as on the wire.
    last_arrival: u64,
}

impl Hcan {
    pub fn new(base: u32, vectors: (u8, u8)) -> Hcan {
        Hcan { base, vectors, sent: Vec::new(), to_receive: Default::default(), dropped: Vec::new(), overrun: 0, quiet_until: 0, last_arrival: 0 }
    }
    /// One frame's time on the bus, in CPU cycles: about 110 bits at 500 kbit/s (40 MHz).
    pub const FRAME_CYCLES: u64 = 8_800;
    const TXPR: u32 = 0x20;
    const TXACK: u32 = 0x30;
    const ABACK: u32 = 0x38;
    pub const RXPR: u32 = 0x40;
    /// Remote frame receive pending.
    const RFPR: u32 = 0x48;
    pub const MBIMR: u32 = 0x50;
    /// Unread message status (a mailbox overwritten before it was read).
    const UMSR: u32 = 0x58;
    /// Interrupt request register: bit 1 a received message waits in an unmasked mailbox,
    /// bit 8 a transmission finished or was aborted (both read-only, cleared with the
    /// mailbox bits behind them); the other bits clear when written 1.
    pub const IRR: u32 = 0x8;
    /// Master control register: bit 0 reset request, bit 1 halt request (no reception).
    const MCR: u32 = 0x0;
    pub fn mailbox(&self, n: u32) -> u32 {
        self.base + 0x100 + 0x20 * n
    }
}

/// Read a 32-bit mailbox bitmap (high word: mailboxes 31–16, low word: 15–0).
fn bitmap(io: &Io, at: u32) -> u32 {
    io.get(at, 2) << 16 | io.get(at + 2, 2)
}

/// A chip on a clock-synchronous serial channel (SPI), selected by a port pin.
pub trait SyncSerialDevice: std::fmt::Debug {
    /// The byte clocked back while `out` is clocked out.
    fn exchange(&mut self, out: u8) -> u8;
    /// Chip select released: the command ends.
    fn deselect(&mut self);
    /// What it stores, for a memory (an EEPROM's contents), to carry to a later run.
    fn contents(&self) -> Option<&[u8]> {
        None
    }
    /// The last command it took whole, for a device that latches one (a shift register's
    /// outputs).
    fn last_command(&self) -> Option<&[u8]> {
        None
    }
    /// A copy of it in its present state, for a copy of the board ([`crate::sh::sh7058::board::Sim::fork`]);
    /// None for a device that cannot be copied (one sharing state with something else).
    fn fork(&self) -> Option<Box<dyn SyncSerialDevice>> {
        None
    }
}

/// A 25-series SPI EEPROM: READ 0x03, WRITE 0x02, WREN 0x06, WRDI 0x04, RDSR 0x05, with
/// `address_bytes` address bytes after the command (writes complete at once).
#[derive(Debug, Clone)]
pub struct Eeprom25 {
    pub data: Vec<u8>,
    pub address_bytes: u8,
    write_enabled: bool,
    cmd: Option<u8>,
    addr: u32,
    got: u8,
    /// Commands seen (command, address), for seeing what the firmware uses.
    pub log: Vec<(u8, u32)>,
}

impl Eeprom25 {
    /// An EEPROM of `size` bytes holding `contents` (blank, 0xff, past them).
    pub fn new(size: usize, address_bytes: u8, contents: &[u8]) -> Eeprom25 {
        let mut data = vec![0xff; size];
        let n = contents.len().min(size);
        data[..n].copy_from_slice(&contents[..n]);
        Eeprom25 { data, address_bytes, write_enabled: false, cmd: None, addr: 0, got: 0, log: Vec::new() }
    }
}

/// A device that answers each byte with the next of a repeating sequence, whatever it is
/// sent: a monitoring chip's "alive" pattern.
#[derive(Debug, Clone, Default)]
pub struct Repeater {
    pub pattern: Vec<u8>,
    next: usize,
}

impl Repeater {
    pub fn new(pattern: Vec<u8>) -> Repeater {
        Repeater { pattern, next: 0 }
    }
}

impl SyncSerialDevice for Repeater {
    fn exchange(&mut self, _out: u8) -> u8 {
        let Some(&b) = self.pattern.get(self.next) else { return 0xff };
        self.next = (self.next + 1) % self.pattern.len();
        b
    }
    fn deselect(&mut self) {}
    fn fork(&self) -> Option<Box<dyn SyncSerialDevice>> {
        Some(Box::new(self.clone()))
    }
}

/// A device that answers commands with fixed replies (a driver chip's status registers): the
/// reply to the last byte of one selection is clocked out at the start of the next, as an SPI
/// device can only answer a command after it has heard it. Bytes past the first, and the reply
/// to a command it does not know, read 0xff.
#[derive(Debug, Clone, Default)]
pub struct Responder {
    /// (command, reply).
    pub answers: Vec<(u8, u8)>,
    /// What it clocks out next: the reply to the last command.
    reply: Option<u8>,
    /// The bytes clocked out in this selection, and the last byte heard.
    sent: usize,
    heard: Option<u8>,
}

impl Responder {
    pub fn new(answers: Vec<(u8, u8)>) -> Responder {
        Responder { answers, ..Responder::default() }
    }
}

impl SyncSerialDevice for Responder {
    fn exchange(&mut self, out: u8) -> u8 {
        let back = if self.sent == 0 { self.reply.unwrap_or(0xff) } else { 0xff };
        self.sent += 1;
        self.heard = Some(out);
        back
    }
    fn deselect(&mut self) {
        if let Some(c) = self.heard.take() {
            self.reply = self.answers.iter().find(|a| a.0 == c).map(|a| a.1);
        }
        self.sent = 0;
    }
    fn fork(&self) -> Option<Box<dyn SyncSerialDevice>> {
        Some(Box::new(self.clone()))
    }
}

/// A shift-register SPI device (an output driver's control register, for instance): while
/// selected it clocks out the bytes it was sent in the previous selection, so the firmware
/// reads back what it last wrote.
#[derive(Debug, Clone, Default)]
pub struct ShiftRegister {
    pub last: Vec<u8>,
    current: Vec<u8>,
}

impl SyncSerialDevice for ShiftRegister {
    fn exchange(&mut self, out: u8) -> u8 {
        let back = self.last.get(self.current.len()).copied().unwrap_or(0);
        self.current.push(out);
        back
    }
    fn deselect(&mut self) {
        if !self.current.is_empty() {
            self.last = std::mem::take(&mut self.current);
        }
    }
    fn last_command(&self) -> Option<&[u8]> {
        Some(&self.last)
    }
    fn fork(&self) -> Option<Box<dyn SyncSerialDevice>> {
        Some(Box::new(self.clone()))
    }
}

impl SyncSerialDevice for Eeprom25 {
    fn contents(&self) -> Option<&[u8]> {
        Some(&self.data)
    }
    fn fork(&self) -> Option<Box<dyn SyncSerialDevice>> {
        Some(Box::new(self.clone()))
    }
    fn exchange(&mut self, out: u8) -> u8 {
        let n = self.data.len().max(1) as u32;
        match self.cmd {
            None => {
                self.cmd = Some(out);
                self.addr = 0;
                self.got = 0;
                match out {
                    0x06 => self.write_enabled = true,
                    0x04 => self.write_enabled = false,
                    _ => {}
                }
                0xff
            }
            Some(0x05) => u8::from(self.write_enabled) << 1,
            Some(c @ (0x02 | 0x03)) if self.got < self.address_bytes => {
                self.addr = (self.addr << 8) | u32::from(out);
                self.got += 1;
                if self.got == self.address_bytes && self.log.len() < 10_000 {
                    self.log.push((c, self.addr));
                }
                0xff
            }
            Some(0x03) => {
                let v = self.data[(self.addr % n) as usize];
                self.addr += 1;
                v
            }
            Some(0x02) => {
                if self.write_enabled {
                    self.data[(self.addr % n) as usize] = out;
                }
                self.addr += 1;
                0xff
            }
            _ => 0xff,
        }
    }
    fn deselect(&mut self) {
        if self.cmd == Some(0x02) {
            self.write_enabled = false;
        }
        self.cmd = None;
    }
}

/// An SPI device wired to a serial channel, selected while a port pin is low.
#[derive(Debug)]
pub struct SpiWiring {
    pub channel: usize,
    /// The select pin: port data register and bit mask.
    pub select: (u32, u16),
    pub device: Box<dyn SyncSerialDevice>,
    selected: bool,
}

impl SpiWiring {
    /// A device selected by `select` (low selects); a mask of 0: always selected (no pin).
    pub fn new(channel: usize, select: (u32, u16), device: Box<dyn SyncSerialDevice>) -> SpiWiring {
        SpiWiring { channel, select, device, selected: select.1 == 0 }
    }

    /// A copy, if its device can be copied ([`SyncSerialDevice::fork`]).
    pub fn fork(&self) -> Option<SpiWiring> {
        Some(SpiWiring { channel: self.channel, select: self.select, device: self.device.fork()?, selected: self.selected })
    }
}

/// Copying a wiring copies its device: only for devices that can be copied (the board's own:
/// EEPROM, shift registers, repeaters). [`crate::sh::sh7058::board::Sim::fork`] checks before it copies a chip.
impl Clone for SpiWiring {
    fn clone(&self) -> SpiWiring {
        self.fork().expect("an SPI device that cannot be copied (SyncSerialDevice::fork)")
    }
}

/// A serial channel: bytes the firmware sends, and bytes waiting for it to receive.
#[derive(Debug, Default, Clone, Serialize)]
pub struct Serial {
    pub sent: Vec<u8>,
    pub to_receive: std::collections::VecDeque<u8>,
    /// RDRF was read as 1: writing it 0 now takes the byte.
    #[serde(skip)]
    rdrf_read: bool,
}

/// An analog input that reads one port output back: `high` while
/// `register & mask` is set (the data register as last written), else `low`; behind the
/// board's multiplexer, only at `position` (its other positions read what is wired there).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Loopback {
    pub channel: usize,
    pub register: u32,
    pub mask: u32,
    pub high: u16,
    pub low: u16,
    #[serde(default)]
    pub position: Option<u32>,
}

/// A port input reading back a load switched by a low-side driver on a PWM output (a
/// solenoid's driver, say): the pin is pulled up through the load, so it reads low while the
/// driver is on more than half the time (`duty` register ≥ half the `cycle` register), else
/// high.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PwmSense {
    pub register: u32,
    pub mask: u16,
    pub duty: u32,
    pub cycle: u32,
}

/// A port input driven by a square wave (another chip's heartbeat, say): high for the first
/// half of each `period` cycles from reset, low for the second.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PinWave {
    pub register: u32,
    pub mask: u16,
    /// In cycles; in data, `period_ms`.
    #[serde(rename = "period_ms", with = "crate::sh::sh7058::board::as_ms")]
    pub period: u64,
}

/// External analog multiplexers sharing their select pins: which of their inputs reaches the
/// A/D channels behind them is set by port pins, `(register >> shift) & mask` (the data
/// register as last written). `channels`: the A/D inputs behind one; the others read plain
/// whatever the pins select.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnalogMux {
    pub register: u32,
    pub shift: u32,
    pub mask: u32,
    pub channels: Vec<usize>,
}

/// The SH7058's peripherals as far as they are modelled: interrupt priorities, the NMI pin's
/// level, compare-match timers, the ATU0 free-running counter, serial channels, A/D
/// converters, auto-requested DMA and port inputs;
/// every other register is plain storage ([`Io`]). The CPU clock is one instruction per
/// cycle; peripherals run at half of it.
#[derive(Debug, Default, Clone)]
pub struct Sh7058 {
    pub io: Io,
    /// Cycle each compare-match timer counted from, while running.
    cmt_from: [Option<u64>; 2],
    atu_from: Option<u64>,
    pub serial: [Serial; 5],
    /// 10-bit readings of the 32 analog inputs.
    pub analog: [u16; 32],
    /// An external multiplexer in front of some analog inputs, switched by port pins.
    pub mux: Option<AnalogMux>,
    /// Readings at multiplexer positions: (channel, position) → 10-bit reading. An input
    /// with none at the position selected reads its `analog` value.
    pub muxed: BTreeMap<(usize, u32), u16>,
    /// Analog inputs wired back from port outputs (a loopback the firmware checks).
    pub looped: Vec<Loopback>,
    /// Levels driven onto port pins: data register → (pins driven, their levels).
    pub pins: BTreeMap<u32, (u16, u16)>,
    /// Port inputs reading back PWM-driven loads.
    pub pwm_senses: Vec<PwmSense>,
    /// Port inputs driven by square waves.
    pub waves: Vec<PinWave>,
    /// Registers whose bits are output pins (register, bits): each change is logged as pin
    /// "F700.3" (the address's low 16 bits in hex, the bit).
    pub outputs: Vec<(u32, u16)>,
    /// An output watched for changes (a watchdog's feed): data register and pin, its last
    /// level and the cycle it last changed.
    pub fed: Option<(u32, u16)>,
    fed_level: bool,
    pub fed_at: u64,
    /// Chips on clock-synchronous serial channels.
    pub spi: Vec<SpiWiring>,
    pub timers: Vec<Timer16>,
    pub can: Vec<Hcan>,
    /// Input edges due: cycle → (input, rising).
    pub edges: BTreeMap<u64, Vec<(Input, bool)>>,
    /// Output pin changes, in order (the oldest dropped past `PIN_LOG`).
    pub pin_log: std::collections::VecDeque<PinEvent>,
    /// Output pin changes ever logged.
    pub pin_events: u64,
    /// Levels of compare-match output pins (for toggles).
    pin_level: BTreeMap<String, bool>,
    /// Levels of the pulse controller's pins PULS0–7 (bit k: PULSk).
    puls: u8,
    oneshots: [OneShot; 16],
    /// The next cycle a timer's compare matches: flags are worked out only then.
    due: u64,
    /// The interrupt requested, worked out again after a register write or when `irq_until`
    /// passes (the next timer event); none can change in between.
    irq: Option<Irq>,
    irq_until: u64,
    /// The watchdog timer, counting: since (cycle, count), cycles per count.
    wdt: Option<(u64, u8, u64)>,
    /// The level on the NMI pin, as ICR bit 15 reads it. High from [`Sh7058::new`]: nothing on
    /// a board pulls it low until something requests a non-maskable interrupt [I].
    pub nmi_high: bool,
    /// DMA transfers started and not yet taken by the machine ([`Device::take_transfer`]).
    transfers: std::collections::VecDeque<Transfer>,
}

/// The watchdog timer's registers: WTCSR / WTCNT written as one word at 0xFFFFEC10 (high byte
/// 0xA5: WTCSR, 0x5A: WTCNT), RSTCSR at 0xFFFFEC12 (0xA5: clear WOVF, 0x5A: RSTE / RSTS) [W:
/// the SH7055 / SH7058 family's; the 9GC4B uses it so, 0x2A1AE].
pub mod wdt {
    pub const WTCSR: u32 = 0xffff_ec10;
    pub(crate) const WTCNT: u32 = 0xffff_ec11;
    pub const RSTCSR: u32 = 0xffff_ec12;
    /// Peripheral-clock divisors by WTCSR's CKS bits [I].
    pub(crate) const DIV: [u64; 8] = [2, 64, 128, 256, 512, 1024, 4096, 8192];
}

/// The direct memory access controller [M: SH7058S / SH7059 hardware manual REJ09B0177 §10.2]:
/// DMAOR (16-bit: bit 0 DME, 1 NMIF, 2 AE), and four channels 0x10 apart, each SAR, DAR,
/// DMATCR (24-bit count, 0 meaning 2^24) and CHCR (32-bit: RS4–0 bits 20–16, SM bits 13–12,
/// DM bits 9–8 — 0 fixed, 1 increment, 2 decrement —, TS bits 5–4 — byte, word, longword —,
/// TM bit 3, IE bit 2, TE bit 1, DE bit 0).
pub mod dmac {
    pub const DMAOR: u32 = 0xffff_ecb0;
    pub const CHANNELS: [u32; 4] = [0xffff_ecc0, 0xffff_ecd0, 0xffff_ece0, 0xffff_ecf0];
    pub(crate) const SAR: u32 = 0;
    pub(crate) const DAR: u32 = 4;
    pub(crate) const DMATCR: u32 = 8;
    pub(crate) const CHCR: u32 = 0xc;
    /// RS4–0 for an auto-request: the transfer starts once enabled.
    pub(crate) const AUTO_REQUEST: u32 = 0x1f;
}

const PCLK_DIV: u64 = 2;

/// Output pin changes kept.
const PIN_LOG: usize = 200_000;

/// ATU-II channel 0 (32-bit input capture) and channel 8 (one-shot pulses) registers.
pub mod atu {
    pub(crate) const TIOR0: u32 = 0xffff_f42a;
    pub(crate) const TSR0: u32 = 0xffff_f42c;
    pub(crate) const TIER0: u32 = 0xffff_f42e;
    /// ICR0A-D.
    pub(crate) const ICR0: [u32; 4] = [0xffff_f434, 0xffff_f438, 0xffff_f43c, 0xffff_f420];
    /// Offset base registers of channels 1 and 2: catch their counter A at a TIA0 capture.
    pub(crate) const OSBR1: u32 = 0xffff_f456;
    pub(crate) const DCNT8: u32 = 0xffff_f640;
    pub(crate) const TCNR: u32 = 0xffff_f662;
    pub(crate) const DSTR: u32 = 0xffff_f666;
    pub const TCR8: u32 = 0xffff_f668;
    pub(crate) const TSR8: u32 = 0xffff_f66a;
    pub(crate) const TIER8: u32 = 0xffff_f66c;
}

impl Sh7058 {
    /// The names its output pins are logged under in `pin_log`: each timer compare's
    /// (`TO1A`…), the one-shot pulses' (`TO8A`–`TO8P`), the pulse controller's
    /// (`PULS0`–`PULS7`), and each bit of a board's output registers (`F754.2`).
    pub fn output_pins(&self, outputs: &[(u32, u16)]) -> Vec<String> {
        let mut pins = Vec::new();
        for t in self.timers.iter().filter(|t| !t.name.is_empty()) {
            pins.extend((0..t.compares.len()).map(|j| format!("TO{}{}", t.name, (b'A' + j as u8) as char)));
        }
        pins.extend((0..self.oneshots.len()).map(|k| format!("TO8{}", (b'A' + k as u8) as char)));
        pins.extend((0..8).map(|k| format!("PULS{k}")));
        for &(r, bits) in outputs {
            pins.extend((0..16).filter(|b| bits >> b & 1 == 1).map(|b| format!("{:X}.{b}", r & 0xffff)));
        }
        pins
    }

    pub fn new() -> Sh7058 {
        let mut c = Sh7058 { analog: [0x200; 32], nmi_high: true, ..Default::default() };
        for &b in &sh7058::SCI {
            c.io.set(b + 4, 1, 0x84); // SSR: TDRE, TEND
            c.io.set(b + 1, 1, 0xff); // BRR
        }
        for &b in &sh7058::CMT {
            c.io.set(b + 4, 2, 0xffff);
        }
        // ATU-II channel 1, counter A: TCNTA, GRA..GRH (IMFA..IMFH, vectors 96–103), TSRA,
        // TIERA, TCRA; started by TSTR1 bit 1.
        // I/O fields: TIORA holds A (bits 2-0) and B (6-4), TIORB C and D, TIORC E and F,
        // TIORD G and H; TIORA is the odd byte of each pair.
        let fields = |tiorb: u32, n: usize| -> Vec<Option<(u32, u32)>> {
            let pairs = [tiorb + 1, tiorb, tiorb + 3, tiorb + 2];
            (0..n).map(|j| Some((pairs[j / 2], 4 * (j as u32 % 2)))).collect()
        };
        let gr1: Vec<(u32, u16, u8)> = (0..8).map(|k| (0xffff_f444 + 2 * k, 1u16 << k, 96 + k as u8)).collect();
        c.timers.push(Timer16::new(0xffff_f440, gr1, 0xffff_f45e, 0xffff_f462, (0xffff_f401, 1), Some(0xffff_f45d)).with_io("1", fields(0xffff_f458, 8)));
        // Channel 1, counter B: TCNT1B 0xf442 against OCR1 0xf454, its flag TSR1B 0xf460
        // bit 0, enabled by TIER1B 0xf464 bit 0, vector 96 (shared with IMFA); clock from
        // 0xf45c [O: the 9GC4B's boot loader runs its tick so (0xCB8: OCR1 = 0x4E2, TIER1B = 1,
        // IPRD bits 7-4 = 15), its handler at vector 96 (0xCF0) clears TSR1B and TCNT1B;
        // register roles and the clock register I]. Started with counter A by TSTR1 bit 1.
        c.timers.push(
            Timer16::new(0xffff_f442, vec![(0xffff_f454, 1, 96)], 0xffff_f460, 0xffff_f464, (0xffff_f401, 1), Some(0xffff_f45c)).with_io("1B", vec![None]),
        );
        // Channel 2, counter A: GRA..GRH (vectors 108–115), TSRA 0xf62c, TIERA 0xf630, TCRA
        // 0xf62b; started by TSTR1 bit 2.
        let gr2: Vec<(u32, u16, u8)> = (0..8).map(|k| (0xffff_f604 + 2 * k, 1u16 << k, 108 + k as u8)).collect();
        c.timers.push(Timer16::new(0xffff_f600, gr2, 0xffff_f62c, 0xffff_f630, (0xffff_f401, 2), Some(0xffff_f62b)).with_io("2", fields(0xffff_f626, 8)));
        // Channels 3, 4 and 5: TCNT and GRA..GRD each, one status and one interrupt-enable
        // register shared (0xf480, 0xf482: bits 0–3, 5–8, 10–13 for compares A–D); started by
        // TSTR1 bits 4, 5, 6.
        for (k, base) in [0xffff_f4a0u32, 0xffff_f4c0, 0xffff_f4e0].into_iter().enumerate() {
            let gr: Vec<(u32, u16, u8)> = (0..4).map(|j| (base + 2 + 2 * j, 1u16 << (5 * k as u32 + j), 120 + 8 * k as u8 + j as u8)).collect();
            let name = ["3", "4", "5"][k];
            c.timers.push(Timer16::new(base, gr, 0xffff_f480, 0xffff_f482, (0xffff_f401, 4 + k as u8), Some(base + 0xc)).with_io(name, fields(base + 0xa, 4)));
        }
        c.can = vec![Hcan::new(0xffff_d000, (222, 223)), Hcan::new(0xffff_d800, (230, 231))];
        // Channel 11: TCNT, GRA / GRB, TSR, TIER, TCR; started by TSTR3 bit 0.
        c.timers.push(
            Timer16::new(0xffff_f5c0, vec![(0xffff_f5c2, 1, 184), (0xffff_f5c4, 2, 186)], 0xffff_f5ca, 0xffff_f5cc, (0xffff_f402, 0), Some(0xffff_f5c8))
                .with_io("11", vec![Some((0xffff_f5c6, 0)), Some((0xffff_f5c6, 4))]),
        );
        c
    }

    /// The 10-bit reading of analog input `ch`, through the multiplexer where it has one.
    pub fn reading(&self, ch: usize) -> u16 {
        let at = self.mux.as_ref().filter(|m| m.channels.contains(&ch)).map(|m| (self.io.get(m.register, 2) >> m.shift) & m.mask);
        if let Some(l) = self.looped.iter().find(|l| l.channel == ch && (l.position.is_none() || l.position == at)) {
            return if self.io.get(l.register, 2) & l.mask != 0 { l.high } else { l.low };
        }
        if let Some(at) = at
            && let Some(&v) = self.muxed.get(&(ch, at))
        {
            return v;
        }
        self.analog[ch]
    }

    /// Move frames waiting to be received into free receive mailboxes holding their
    /// identifier; frames no mailbox holds are dropped. A frame whose mailbox is full keeps
    /// waiting (the newest of its identifier only) without holding up the others.
    fn deliver(&mut self, cycle: u64) {
        for k in 0..self.can.len() {
            if cycle < self.can[k].quiet_until || self.can[k].to_receive.is_empty() {
                continue;
            }
            let mut waiting: std::collections::VecDeque<CanFrame> = Default::default();
            // In reset or halt the controller takes no part in the bus: frames pass it by.
            if self.io.get(self.can[k].base + Hcan::MCR, 2) & 3 != 0 {
                let lost: Vec<CanFrame> = self.can[k].to_receive.drain(..).collect();
                self.can[k].dropped.extend(lost);
                continue;
            }
            while let Some(f) = self.can[k].to_receive.pop_front() {
                // Still crossing the bus: it and those behind it wait, untouched.
                if f.cycle > cycle {
                    waiting.push_back(f);
                    waiting.extend(self.can[k].to_receive.drain(..));
                    break;
                }
                let c = &self.can[k];
                let rxpr = bitmap(&self.io, c.base + Hcan::RXPR);
                let txpr_boxes = self.mailboxes(k).filter(|&(_, _, mbc)| mbc == 0).map(|b| b.0).collect::<Vec<_>>();
                let target = self.mailboxes(k).find(|&(n, id, mbc)| id == f.id && mbc != 0 && !txpr_boxes.contains(&n));
                let c = &self.can[k];
                match target {
                    Some((n, _, _)) if rxpr >> n & 1 == 0 => {
                        let mb = c.mailbox(n);
                        for (i, b) in f.data.iter().enumerate().take(8) {
                            self.io.set(mb + 8 + i as u32, 1, u32::from(*b));
                        }
                        let ctrll = self.io.get(mb + 4, 2);
                        self.io.set(mb + 4, 2, (ctrll & !0xf) | f.data.len().min(8) as u32);
                        let at = c.base + Hcan::RXPR + if n >= 16 { 0 } else { 2 };
                        self.io.set(at, 2, self.io.get(at, 2) | 1 << (n % 16));
                    }
                    // The mailbox still holds the last one.
                    Some(_) => {
                        if let Some(i) = waiting.iter().position(|w| w.id == f.id && w.cycle <= cycle) {
                            waiting.remove(i);
                            self.can[k].overrun += 1;
                        }
                        waiting.push_back(f);
                    }
                    None => self.can[k].dropped.push(f),
                }
            }
            self.can[k].to_receive = waiting;
        }
    }

    /// Controller `k`'s mailboxes: (number, standard identifier, configuration MBC).
    pub fn mailboxes(&self, k: usize) -> impl Iterator<Item = (u32, u16, u32)> + '_ {
        let c = &self.can[k];
        (0..32).map(move |n| {
            let mb = c.mailbox(n);
            ((n), ((self.io.get(mb, 2) >> 4) & 0x7ff) as u16, (self.io.get(mb + 4, 2) >> 8) & 7)
        })
    }

    /// The input named "TIA0".."TID0" or "TI<channel><letter>" (a compare register set to
    /// input capture, e.g. "TI4C").
    pub fn input(&self, name: &str) -> Option<Input> {
        let rest = name.strip_prefix("TI")?;
        if let Some(l) = rest.strip_suffix('0').filter(|l| l.len() == 1) {
            let k = l.as_bytes()[0].checked_sub(b'A')?;
            return (k < 4).then_some(Input::Atu0(k));
        }
        let (ch, l) = rest.split_at(rest.len().checked_sub(1)?);
        let j = usize::from(l.as_bytes()[0].checked_sub(b'A')?);
        let t = self.timers.iter().position(|t| t.name == ch)?;
        (j < self.timers[t].compares.len()).then_some(Input::Capture(t, j))
    }

    /// Drive `input` with an edge at `cycle` (not before the last cycle run).
    pub fn edge(&mut self, cycle: u64, input: Input, rising: bool) {
        self.edges.entry(cycle).or_default().push((input, rising));
        self.irq_until = 0;
    }

    /// Apply the input edges due by `cycle`.
    fn apply_edges(&mut self, cycle: u64) {
        while let Some((&at, _)) = self.edges.first_key_value() {
            if at > cycle {
                break;
            }
            let (_, list) = self.edges.pop_first().unwrap_or_default();
            for (input, rising) in list {
                self.capture(at, input, rising);
            }
            self.irq_until = 0;
        }
    }

    fn capture(&mut self, at: u64, input: Input, rising: bool) {
        match input {
            Input::Atu0(k) => {
                let sel = (self.io.get(atu::TIOR0, 1) >> (2 * k)) & 3;
                if sel == 3 || (sel == 1 && rising) || (sel == 2 && !rising) {
                    let tcnt = self.atu0(at);
                    self.io.set(atu::ICR0[usize::from(k)], 4, tcnt);
                    self.io.set(atu::TSR0, 2, self.io.get(atu::TSR0, 2) | 1 << k);
                    if k == 0 {
                        // Channels 1 and 2 note their counter A at the TIA0 capture.
                        for (t, osbr) in [("1", atu::OSBR1), ("2", 0xffff_f624)] {
                            if let Some(t) = self.timers.iter().find(|x| x.name == t) {
                                self.io.set(osbr, 2, u32::from(t.value(at)));
                            }
                        }
                    }
                }
            }
            Input::Capture(t, j) => {
                let mode = self.timers[t].mode(&self.io, j);
                let edge_ok = matches!(mode, 6 | 7) || (mode == 4 && rising) || (mode == 5 && !rising);
                if edge_ok {
                    let timer = &self.timers[t];
                    self.io.set(timer.compares[j].0, 2, u32::from(timer.value(at)));
                    self.io.set(timer.tsr, 2, self.io.get(timer.tsr, 2) | u32::from(timer.compares[j].1));
                }
            }
        }
    }

    /// The ATU0 free-running counter at `cycle`.
    fn atu0(&self, cycle: u64) -> u32 {
        let base = self.io.get(sh7058::ATU0_TCNT, 4);
        self.atu_from.map_or(base, |f| base.wrapping_add(((cycle - f) / ATU_PRESCALE) as u32))
    }

    fn log_pin(&mut self, cycle: u64, pin: String, high: bool) {
        if self.pin_log.len() == PIN_LOG {
            self.pin_log.pop_front();
        }
        self.pin_events += 1;
        self.pin_log.push_back(PinEvent { cycle, pin, high });
    }

    fn oneshot_div(&self, k: usize) -> u64 {
        let tcr = self.io.get(atu::TCR8, 1);
        ATU_PRESCALE << if k < 8 { tcr & 7 } else { (tcr >> 4) & 7 }
    }

    /// Start one-shot channel `k` at `cycle`.
    fn start_oneshot(&mut self, k: usize, cycle: u64) {
        if self.oneshots[k].run.is_some() {
            return;
        }
        let n = u64::from(self.io.get(atu::DCNT8 + 2 * k as u32, 2));
        self.oneshots[k].run = Some((cycle, cycle + n * self.oneshot_div(k)));
        self.io.set(atu::DSTR, 2, self.io.get(atu::DSTR, 2) | 1 << k);
        self.log_pin(cycle, format!("TO8{}", (b'A' + k as u8) as char), true);
    }

    /// End the one-shot pulses due by `cycle`.
    fn update_oneshots(&mut self, cycle: u64) {
        for k in 0..16 {
            if let Some((_, end)) = self.oneshots[k].run.filter(|r| r.1 <= cycle) {
                self.oneshots[k].run = None;
                self.io.set(atu::DSTR, 2, self.io.get(atu::DSTR, 2) & !(1 << k));
                self.io.set(atu::DCNT8 + 2 * k as u32, 2, 0);
                self.io.set(atu::TSR8, 2, self.io.get(atu::TSR8, 2) | 1 << k);
                self.log_pin(end, format!("TO8{}", (b'A' + k as u8) as char), false);
                self.irq_until = 0;
            }
        }
    }

    /// Give controller `k` a frame to receive.
    pub fn receive(&mut self, k: usize, mut frame: CanFrame) {
        let at = frame.cycle;
        let c = &mut self.can[k];
        // Received whole one frame time after it starts across the bus, which it can only do
        // once the frame before it has.
        frame.cycle = at.max(c.last_arrival) + Hcan::FRAME_CYCLES;
        c.last_arrival = frame.cycle;
        c.to_receive.push_back(frame);
        self.deliver(at);
        self.irq_until = 0;
    }

    /// Latch timers' compare flags into their status registers up to `cycle`.
    fn update_timers(&mut self, cycle: u64) {
        if cycle < self.due {
            return;
        }
        self.due = u64::MAX;
        let mut outputs = Vec::new();
        for t in &mut self.timers {
            let flags = t.flags(&self.io, cycle);
            if flags != 0 {
                let v = self.io.get(t.tsr, 2) as u16 | flags;
                self.io.set(t.tsr, 2, u32::from(v));
                for j in 0..t.compares.len() {
                    let mode = t.mode(&self.io, j);
                    if mode < 4 && u32::from(t.compares[j].1) & u32::from(flags) != 0 {
                        let at = t.match_cycle(&self.io, j).unwrap_or(cycle);
                        if t.matched[j] != at {
                            t.matched[j] = at;
                            outputs.push((at, t.name, j, mode));
                        }
                    }
                }
            }
        }
        outputs.sort();
        for (at, name, j, mode) in outputs {
            let pin = format!("TO{name}{}", (b'A' + j as u8) as char);
            if mode != 0 {
                let level = match mode {
                    1 => false,
                    2 => true,
                    _ => !self.pin_level.get(&pin).copied().unwrap_or(false),
                };
                self.pin_level.insert(pin.clone(), level);
                self.log_pin(at, pin, level);
            }
            // Channel 11's compares drive the pulse controller's pins.
            if name == "11" {
                let popcr = self.io.get(sh7058::POPCR, 2);
                let (bits, high) = if j == 0 { (popcr as u8, true) } else { ((popcr >> 8) as u8, false) };
                let change = bits & if high { !self.puls } else { self.puls };
                for k in (0..8).filter(|k| change >> k & 1 == 1) {
                    self.puls ^= 1 << k;
                    self.log_pin(at, format!("PULS{k}"), high);
                }
                continue;
            }
            // Channel 1 and 2 compares can start their one-shot channel (A-H, I-P).
            let k = match name {
                "1" => j,
                "2" => 8 + j,
                _ => continue,
            };
            if self.io.get(atu::TCNR, 2) >> k & 1 == 1 {
                self.start_oneshot(k, at);
            }
        }
        self.due = self.timers.iter().filter_map(|t| t.next(&self.io, cycle)).min().unwrap_or(u64::MAX);
    }

    fn cmt_div(&self, k: usize) -> u64 {
        PCLK_DIV * [8, 32, 128, 512][(self.io.get(sh7058::CMT[k], 2) & 3) as usize]
    }

    /// The counter of timer `k` at `cycle` and the cycle of its next compare match.
    fn cmt_state(&self, k: usize, cycle: u64) -> Option<(u32, u64)> {
        let from = self.cmt_from[k]?;
        let div = self.cmt_div(k);
        let period = u64::from(self.io.get(sh7058::CMT[k] + 4, 2)) + 1;
        let ticks = (cycle - from) / div;
        Some(((ticks % period) as u32, from + (ticks / period + 1) * period * div))
    }

    /// Bring the timers' match flags, input edges and one-shot pulses up to `cycle`.
    fn update(&mut self, cycle: u64) {
        if let Some((dr, mask)) = self.fed {
            let level = self.io.get(dr, 2) as u16 & mask != 0;
            if level != self.fed_level {
                self.fed_level = level;
                self.fed_at = cycle;
            }
        }
        self.deliver(cycle);
        self.apply_edges(cycle);
        self.update_oneshots(cycle);
        for k in 0..2 {
            if let Some(from) = self.cmt_from[k] {
                let div = self.cmt_div(k);
                let period = u64::from(self.io.get(sh7058::CMT[k] + 4, 2)) + 1;
                if (cycle - from) / div >= period {
                    let csr = sh7058::CMT[k];
                    self.io.set(csr, 2, self.io.get(csr, 2) | 0x80);
                    // Keep counting from the last match.
                    let matches = (cycle - from) / div / period;
                    self.cmt_from[k] = Some(from + matches * period * div);
                }
            }
        }
    }

    fn level(&self, vector: u8) -> u8 {
        sh7058::priority_field(vector).map_or(0, |(reg, field)| ((self.io.get(sh7058::IPR + 2 * reg, 2) >> (12 - 4 * field)) & 0xf) as u8)
    }
}

impl Device for Sh7058 {
    fn holds(&self, addr: u32) -> bool {
        addr >= IO_BASE
    }

    fn read(&mut self, addr: u32, size: u8, cycle: u64) -> u32 {
        self.update(cycle);
        self.update_timers(cycle);
        for t in &self.timers {
            if addr == t.tcnt && size == 2 {
                self.io.uses.entry(addr).or_default().reads += 1;
                return u32::from(t.value(cycle));
            }
        }
        self.io.uses.entry(addr).or_default().reads += 1;
        if (wdt::WTCSR..wdt::WTCSR + 2).contains(&addr) {
            self.wdt_interval(cycle);
            let (csr, count) = (self.io.get(wdt::WTCSR, 1), u32::from(self.wdt_count(cycle)));
            return match (addr, size) {
                (wdt::WTCSR, 1) => csr,
                (wdt::WTCNT, 1) => count,
                _ => (csr << 8) | count,
            };
        }
        if (addr..addr + u32::from(size)).contains(&sh7058::ICR) {
            // NMIL (bit 15, the high byte's bit 7) reads the pin; the rest is as written.
            let shift = 8 * (addr + u32::from(size) - 1 - sh7058::ICR);
            let v = self.io.get(addr, size) & !(0x80 << shift);
            return v | (u32::from(self.nmi_high) << 7 << shift);
        }
        for k in 0..2 {
            if addr == sh7058::CMT[k] + 2 && size == 2 {
                return self.cmt_state(k, cycle).map_or(self.io.get(addr, 2), |s| s.0);
            }
        }
        if addr == sh7058::ATU0_TCNT && size == 4 {
            return self.atu0(cycle);
        }
        if (atu::DCNT8..atu::DCNT8 + 32).contains(&addr) && size == 2 {
            let k = ((addr - atu::DCNT8) / 2) as usize;
            if let Some((_, end)) = self.oneshots[k].run {
                return ((end.saturating_sub(cycle)) / self.oneshot_div(k)) as u32;
            }
        }
        for &(dr, first, n, csr, _, _) in &sh7058::AD {
            if (dr..dr + 2 * n as u32).contains(&addr) && size == 2 {
                return u32::from(self.reading(first + ((addr - dr) / 2) as usize) & 0x3ff) << 6;
            }
            if addr == csr {
                // Conversions finish at once.
                return self.io.get(addr, 1) | 0x80;
            }
        }
        for c in &self.can {
            if addr == c.base + Hcan::IRR && size == 2 {
                let masked = bitmap(&self.io, c.base + Hcan::MBIMR);
                let rx = if bitmap(&self.io, c.base + Hcan::RXPR) & !masked != 0 { 2 } else { 0 };
                let tx = if (bitmap(&self.io, c.base + Hcan::TXACK) | bitmap(&self.io, c.base + Hcan::ABACK)) != 0 { 0x100 } else { 0 };
                return (self.io.get(addr, 2) & !0x102) | rx | tx;
            }
        }
        for (k, &b) in sh7058::SCI.iter().enumerate() {
            if addr == b + 5 {
                return u32::from(self.serial[k].to_receive.front().copied().unwrap_or(0));
            }
            if addr == b + 4 {
                let rdrf = if self.serial[k].to_receive.is_empty() { 0 } else { 0x40 };
                self.serial[k].rdrf_read |= rdrf != 0;
                return (self.io.get(addr, 1) & !0x40) | rdrf;
            }
        }
        let mut v = self.io.get(addr, size);
        for i in 0..u32::from(size) {
            let dr = (addr + i) & !1;
            let mut driven = self.pins.get(&dr).copied();
            for s in self.pwm_senses.iter().filter(|s| s.register == dr) {
                let on = 2 * self.io.get(s.duty, 2) >= self.io.get(s.cycle, 2).max(1);
                let (m, l) = driven.unwrap_or((0, 0));
                driven = Some((m | s.mask, if on { l & !s.mask } else { l | s.mask }));
            }
            for (k, &(_, m)) in sh7058::PULS_PINS.iter().enumerate().filter(|(_, p)| p.0 == dr) {
                let (dm, l) = driven.unwrap_or((0, 0));
                driven = Some((dm | m, if self.puls >> k & 1 == 1 { l | m } else { l & !m }));
            }
            for w in self.waves.iter().filter(|w| w.register == dr) {
                let high = cycle % w.period.max(2) < w.period.max(2) / 2;
                let (m, l) = driven.unwrap_or((0, 0));
                driven = Some((m | w.mask, if high { l | w.mask } else { l & !w.mask }));
            }
            if let Some((mask, level)) = driven {
                let shift = 8 * (u32::from(size) - 1 - i);
                let (m, l) = if (addr + i).is_multiple_of(2) { (mask >> 8, level >> 8) } else { (mask & 0xff, level & 0xff) };
                v = (v & !(u32::from(m) << shift)) | (u32::from(l & m) << shift);
            }
        }
        v
    }

    fn write(&mut self, addr: u32, size: u8, value: u32, cycle: u64) {
        if size == 2 && (addr == wdt::WTCSR || addr == wdt::RSTCSR) {
            self.write_wdt(addr, value, cycle);
            return;
        }
        self.update(cycle);
        self.update_timers(cycle);
        // Any register write can move a compare or change a request: work them out again.
        self.due = 0;
        self.irq_until = 0;
        for k in 0..self.timers.len() {
            let (start, bit) = self.timers[k].start;
            if addr == start && size == 1 {
                let on = value >> bit & 1 == 1;
                let div = self.timers[k].tcr.map_or(ATU_PRESCALE, |r| ATU_PRESCALE << (self.io.get(r, 1) & 7));
                let t = &mut self.timers[k];
                match (on, t.from) {
                    (true, None) => {
                        t.from = Some(cycle);
                        t.div = div;
                    }
                    (false, Some(_)) => {
                        t.base = t.value(cycle);
                        t.from = None;
                    }
                    _ => {}
                }
            }
            let t = &mut self.timers[k];
            if addr == t.tcnt && size == 2 {
                t.base = value as u16;
                t.from = t.from.map(|_| cycle);
            }
            // A compare register written: later matches count from the counter as it is now.
            if t.compares.iter().any(|c| c.0 == addr) {
                t.rebase(cycle);
            }
        }
        // CAN controllers: transmit-pending bits send at once; acknowledge, receive-pending,
        // unread-message and interrupt-request bits clear when written 1.
        for k in 0..self.can.len() {
            let b = self.can[k].base;
            if size == 2 && (b + Hcan::TXPR..b + Hcan::TXPR + 4).contains(&addr) {
                let first = if addr == b + Hcan::TXPR { 16 } else { 0 };
                for bit in 0..16 {
                    if value >> bit & 1 == 1 {
                        let n = first + bit;
                        let mb = self.can[k].mailbox(n);
                        let id = ((self.io.get(mb, 2) >> 4) & 0x7ff) as u16;
                        let dlc = (self.io.get(mb + 4, 2) & 0xf).min(8);
                        let data = (0..dlc).map(|i| self.io.get(mb + 8 + i, 1) as u8).collect();
                        self.can[k].sent.push(CanFrame { cycle, id, data });
                        let ack = b + Hcan::TXACK + (addr - b - Hcan::TXPR);
                        self.io.set(ack, 2, self.io.get(ack, 2) | 1 << bit);
                    }
                }
                self.io.uses.entry(addr).or_default().writes += 1;
                return;
            }
            // A reset request clears the controller's message and flag registers (and frames
            // in flight), leaving the reset flag IRR bit 0 set: a software reset after start-up
            // must not leave the last transmissions' acknowledgements (IRR bit 8) behind.
            if size == 2 && addr == b + Hcan::MCR && value & 1 != 0 {
                for reg in [Hcan::TXPR, Hcan::TXACK, Hcan::ABACK, Hcan::RXPR, Hcan::RFPR, Hcan::UMSR] {
                    self.io.set(b + reg, 2, 0);
                    self.io.set(b + reg + 2, 2, 0);
                }
                self.io.set(b + Hcan::IRR, 2, 1);
                let lost: Vec<CanFrame> = self.can[k].to_receive.drain(..).collect();
                self.can[k].dropped.extend(lost);
            }
            if size == 2 && addr == b + Hcan::IRR {
                self.io.set(addr, 2, self.io.get(addr, 2) & !value);
                self.io.uses.entry(addr).or_default().writes += 1;
                return;
            }
            for reg in [Hcan::TXACK, Hcan::ABACK, Hcan::RXPR, Hcan::RFPR, Hcan::UMSR] {
                if size == 2 && (addr == b + reg || addr == b + reg + 2) {
                    self.io.set(addr, 2, self.io.get(addr, 2) & !value);
                    self.io.uses.entry(addr).or_default().writes += 1;
                    if reg == Hcan::RXPR {
                        self.can[k].quiet_until = cycle + Hcan::FRAME_CYCLES;
                    }
                    return;
                }
            }
        }
        // Writing a running one-shot channel's down counter reloads it: the pulse now ends that
        // many counts on (the VK56DE ECM's injection routine 0x2E302 reads what is left of a
        // running pulse, adds its new one and writes the sum back: tip-in fuel lengthens an
        // open injector) [O, the firmware's use].
        if (atu::DCNT8..atu::DCNT8 + 32).contains(&addr) && size == 2 {
            let k = ((addr - atu::DCNT8) / 2) as usize;
            if let Some((from, _)) = self.oneshots[k].run {
                let end = cycle + u64::from(value & 0xffff) * self.oneshot_div(k);
                self.oneshots[k].run = Some((from, end));
                self.irq_until = 0;
            }
        }
        if addr == atu::DSTR && size == 2 {
            let u = self.io.uses.entry(addr).or_default();
            u.writes += 1;
            u.last = Some(value);
            for k in 0..16 {
                if value >> k & 1 == 1 {
                    self.start_oneshot(k, cycle);
                }
            }
            return;
        }
        if (addr == atu::TSR0 || addr == atu::TSR8) && size == 2 {
            let u = self.io.uses.entry(addr).or_default();
            u.writes += 1;
            u.last = Some(value);
            self.io.set(addr, 2, self.io.get(addr, 2) & value);
            return;
        }
        // Status registers: flags clear when written 0; a cleared flag re-arms at the compare's
        // next match (several channels can share one register).
        if size == 2 && self.timers.iter().any(|t| t.tsr == addr) {
            let cur = self.io.get(addr, 2);
            let u = self.io.uses.entry(addr).or_default();
            u.writes += 1;
            u.last = Some(value);
            self.io.set(addr, 2, cur & value);
            for t in self.timers.iter_mut().filter(|t| t.tsr == addr) {
                t.rebase(cycle);
            }
            return;
        }
        if addr == sh7058::CMSTR {
            for (k, from) in self.cmt_from.iter_mut().enumerate() {
                let on = value >> k & 1 == 1;
                match (on, *from) {
                    (true, None) => *from = Some(cycle),
                    (false, Some(_)) => *from = None,
                    _ => {}
                }
            }
        }
        if addr == sh7058::TSTR1 && value & 1 == 1 && self.atu_from.is_none() {
            self.atu_from = Some(cycle);
        }
        for k in 0..2 {
            let csr = sh7058::CMT[k];
            if addr == csr && size == 2 {
                // Flags clear when written 0 (after being read as 1); the rest is stored.
                let flags = self.io.get(csr, 2) & 0x80 & value;
                let u = self.io.uses.entry(addr).or_default();
                u.writes += 1;
                u.last = Some(value);
                self.io.set(csr, 2, (value & !0x80) | flags);
                return;
            }
            if addr == csr + 2 && size == 2 {
                self.cmt_from[k] = self.cmt_from[k].map(|_| cycle.saturating_sub(u64::from(value) * self.cmt_div(k)));
            }
        }
        for (k, &b) in sh7058::SCI.iter().enumerate() {
            if addr == b + 4 && size == 1 {
                let old = self.io.get(addr, 1);
                // Clearing TDRE sends the byte in TDR; the transmitter is ready again at once.
                // A flag clears when written 0 after being read as 1.
                if self.serial[k].rdrf_read && value & 0x40 == 0 {
                    self.serial[k].to_receive.pop_front();
                    self.serial[k].rdrf_read = false;
                }
                if old & 0x80 != 0 && value & 0x80 == 0 {
                    let out = self.io.get(b + 3, 1) as u8;
                    self.serial[k].sent.push(out);
                    // Clock-synchronous with the receiver on: a byte comes back for each sent.
                    let (smr, scr) = (self.io.get(b, 1), self.io.get(b + 2, 1));
                    if smr & 0x80 != 0 && scr & 0x10 != 0 {
                        let back = self.spi.iter_mut().find(|w| w.channel == k && w.selected).map_or(0xff, |w| w.device.exchange(out));
                        self.serial[k].to_receive.push_back(back);
                    }
                }
                let u = self.io.uses.entry(addr).or_default();
                u.writes += 1;
                u.last = Some(value);
                self.io.set(addr, 1, (value & 0x38) | 0x84);
                return;
            }
        }
        // DMA: TE, NMIF and AE clear when written 0 and are never set by a write; a write that
        // leaves a channel enabled starts it.
        let chcr = dmac::CHANNELS.iter().map(|&b| b + dmac::CHCR).find(|&r| (r..r + 4).contains(&addr));
        let held = match chcr {
            Some(r) => Some((r, 4, 0x2)),
            None => (dmac::DMAOR..dmac::DMAOR + 2).contains(&addr).then_some((dmac::DMAOR, 2, 0x6)),
        };
        if let Some((r, n, flags)) = held {
            let set = self.io.get(r, n) & flags;
            self.io.write(addr, size, value, cycle);
            let now = self.io.get(r, n);
            self.io.set(r, n, (now & !flags) | (now & set));
            self.start_dma();
            return;
        }
        let before: Vec<u32> = self.outputs.iter().map(|&(r, _)| self.io.get(r, 2)).collect();
        self.io.write(addr, size, value, cycle);
        for (k, &(r, mask)) in self.outputs.clone().iter().enumerate() {
            let now = self.io.get(r, 2);
            let changed = (before[k] ^ now) & u32::from(mask);
            for bit in (0..16).filter(|b| changed >> b & 1 == 1) {
                self.log_pin(cycle, format!("{:X}.{bit}", r & 0xffff), now >> bit & 1 == 1);
            }
        }
        // Select pins: a device is selected while its pin is low.
        for w in &mut self.spi {
            let (dr, mask) = w.select;
            if mask != 0 && (dr..dr + 2).contains(&addr) || (addr..addr + u32::from(size)).contains(&dr) {
                let low = self.io.get(dr, 2) as u16 & mask == 0;
                if w.selected && !low {
                    w.device.deselect();
                }
                w.selected = low;
            }
        }
    }

    fn interrupt(&mut self, cycle: u64) -> Option<Irq> {
        if cycle < self.irq_until {
            return self.irq;
        }
        self.update(cycle);
        self.update_timers(cycle);
        self.irq = self.requested();
        self.irq_until = self.next_event(cycle).unwrap_or(u64::MAX).max(cycle + 1);
        self.irq
    }

    fn interrupt_until(&self, _cycle: u64) -> u64 {
        self.irq_until
    }

    fn next_event(&self, cycle: u64) -> Option<u64> {
        let timers = self.timers.iter().filter_map(|t| t.next(&self.io, cycle));
        let edges = self.edges.keys().next().copied();
        let oneshots = self.oneshots.iter().filter_map(|o| o.run.map(|r| r.1));
        let frames = self.can.iter().filter_map(|c| {
            let arrival = c.to_receive.iter().map(|f| f.cycle).find(|&a| a > cycle);
            let quiet = (!c.to_receive.is_empty() && c.quiet_until > cycle).then_some(c.quiet_until);
            arrival.into_iter().chain(quiet).min()
        });
        (0..2).filter_map(|k| self.cmt_state(k, cycle).map(|s| s.1)).chain(timers).chain(edges).chain(oneshots).chain(frames).min()
    }

    fn take_transfer(&mut self) -> Option<Transfer> {
        self.transfers.pop_front()
    }
}

impl Sh7058 {
    fn write_wdt(&mut self, addr: u32, value: u32, cycle: u64) {
        let (key, v) = ((value >> 8) as u8, value as u8);
        let u = self.io.uses.entry(addr).or_default();
        u.writes += 1;
        u.last = Some(value);
        match (addr, key) {
            (wdt::WTCSR, 0xa5) => {
                self.wdt_interval(cycle);
                let count = self.wdt_count(cycle);
                // OVF (bit 7) clears when written 0; a write never sets it.
                let ovf = self.io.get(wdt::WTCSR, 1) & u32::from(v) & 0x80;
                self.io.set(wdt::WTCSR, 1, u32::from(v & 0x7f) | ovf);
                self.wdt = (v & 0x20 != 0).then(|| (cycle, count, wdt::DIV[usize::from(v & 7)] * PCLK_DIV));
            }
            (wdt::WTCSR, 0x5a) => {
                self.io.set(wdt::WTCNT, 1, u32::from(v));
                if let Some(w) = &mut self.wdt {
                    *w = (cycle, v, w.2);
                }
            }
            (wdt::RSTCSR, 0xa5) if v & 0x80 == 0 => self.io.set(wdt::RSTCSR + 1, 1, self.io.get(wdt::RSTCSR + 1, 1) & 0x7f),
            (wdt::RSTCSR, 0x5a) => self.io.set(wdt::RSTCSR + 1, 1, (self.io.get(wdt::RSTCSR + 1, 1) & 0x80) | u32::from(v & 0x60)),
            _ => {}
        }
    }

    /// Start each channel an auto-request enables (DE set, TE clear, DMAOR's DME set and NMIF
    /// and AE clear): its whole count moves at once, carried out by the machine
    /// ([`Device::take_transfer`]), and its registers are left as the finished transfer leaves
    /// them (SAR and DAR moved on, DMATCR 0, TE set). Channels in channel order [I: the
    /// manual's fixed priority, 0 first]. Not modelled: other request sources (serial, A/D,
    /// ATU, HCAN, SSU: a channel waiting on one never starts), the end interrupt (IE), indirect
    /// addressing (DI) and source reload (RO).
    fn start_dma(&mut self) {
        use dmac::*;
        let or = self.io.get(DMAOR, 2);
        if or & 1 == 0 || or & 6 != 0 {
            return;
        }
        for &b in &CHANNELS {
            let chcr = self.io.get(b + CHCR, 4);
            if chcr & 3 != 1 || (chcr >> 16) & 0x1f != AUTO_REQUEST {
                continue;
            }
            let size: u8 = match (chcr >> 4) & 3 {
                0 => 1,
                1 => 2,
                2 => 4,
                _ => continue,
            };
            let step = |mode: u32| match mode {
                0 => Some(0),
                1 => Some(i32::from(size)),
                2 => Some(-i32::from(size)),
                _ => None,
            };
            let (Some(src_step), Some(dst_step)) = (step((chcr >> 12) & 3), step((chcr >> 8) & 3)) else { continue };
            let n = self.io.get(b + DMATCR, 4) & 0xff_ffff;
            let count = if n == 0 { 1 << 24 } else { n };
            let (src, dst) = (self.io.get(b + SAR, 4), self.io.get(b + DAR, 4));
            self.transfers.push_back(Transfer { src, dst, size, count, src_step, dst_step });
            let moved = |step: i32| step.wrapping_mul(count as i32);
            self.io.set(b + SAR, 4, src.wrapping_add_signed(moved(src_step)));
            self.io.set(b + DAR, 4, dst.wrapping_add_signed(moved(dst_step)));
            self.io.set(b + DMATCR, 4, 0);
            self.io.set(b + CHCR, 4, chcr | 2);
        }
    }

    /// The unit of the chip model that gives the register at `addr` its behaviour, or `None`
    /// where the model keeps it as plain storage (a register the firmware reads back as it
    /// wrote it: a status bit it waits for never changes). Only as far as this model goes:
    /// a register inside a modelled unit may still be storage.
    pub fn unit(&self, addr: u32) -> Option<String> {
        use sh7058::*;
        let ipr_end = IPR + 2 * PRIORITIES.iter().map(|p| p.2 + 1).max().unwrap_or(0);
        if (IPR..ipr_end).contains(&addr) {
            return Some("interrupt priorities".into());
        }
        if (ICR..ICR + 2).contains(&addr) {
            return Some("interrupt control (NMI pin level)".into());
        }
        if (dmac::DMAOR..dmac::DMAOR + 2).contains(&addr) {
            return Some("DMA controller".into());
        }
        if let Some(k) = dmac::CHANNELS.iter().position(|&b| (b..b + 0x10).contains(&addr)) {
            return Some(format!("DMA channel {k}"));
        }
        for t in &self.timers {
            let regs = [t.tcnt, t.tcnt + 1, t.tsr, t.tsr + 1, t.tier, t.tier + 1, t.start.0]
                .into_iter()
                .chain(t.tcr)
                .chain(t.compares.iter().flat_map(|c| [c.0, c.0 + 1]))
                .chain(t.io_fields.iter().flatten().map(|f| f.0));
            if regs.into_iter().any(|r| r == addr) {
                return Some(format!("ATU channel {} timer", t.name));
            }
        }
        if addr == CMSTR || addr == CMSTR + 1 {
            return Some("compare-match timer".into());
        }
        if let Some(k) = CMT.iter().position(|&b| (b..b + 6).contains(&addr)) {
            return Some(format!("compare-match timer {k}"));
        }
        if let Some(k) = SCI.iter().position(|&b| (b..b + 8).contains(&addr)) {
            return Some(format!("serial channel {k}"));
        }
        if let Some(k) = AD.iter().position(|&(dr, _, n, csr, cr, _)| (dr..dr + 2 * n as u32).contains(&addr) || addr == csr || addr == cr) {
            return Some(format!("A/D unit {k}"));
        }
        if (ATU0_TCNT..ATU0_TCNT + 4).contains(&addr)
            || [atu::TIOR0, atu::TSR0, atu::TSR0 + 1, atu::TIER0, atu::TIER0 + 1].contains(&addr)
            || atu::ICR0.iter().any(|&r| (r..r + 4).contains(&addr))
        {
            return Some("ATU channel 0 input capture".into());
        }
        if (atu::DCNT8..atu::DCNT8 + 32).contains(&addr)
            || [atu::TCNR, atu::DSTR, atu::TCR8, atu::TSR8, atu::TIER8, atu::OSBR1].iter().any(|&r| (r..r + 2).contains(&addr))
        {
            return Some("ATU channel 8 one-shot pulses".into());
        }
        if (POPCR..POPCR + 2).contains(&addr) {
            return Some("advanced pulse controller".into());
        }
        if (wdt::WTCSR..wdt::RSTCSR + 2).contains(&addr) {
            return Some("watchdog timer".into());
        }
        if let Some(k) = self.can.iter().position(|c| (c.base..c.base + 0x100 + 0x20 * 32).contains(&addr)) {
            return Some(format!("HCAN {k}"));
        }
        if PORTS.iter().any(|&p| (p..p + 2).contains(&addr)) {
            return Some("port data".into());
        }
        None
    }

    /// The watchdog's count at `cycle`.
    /// In interval timer mode (WTCSR WT/IT clear, TME set) the counter wraps from 0xFF to 0
    /// and each wrap sets OVF (WTCSR bit 7) [M: SH7058S / SH7059 hardware manual REJ09B0177
    /// §13.2.2, §13.3.2]: brought up to `cycle`. Its interrupt (ITI) is not modelled: firmware
    /// seen so far polls the flag (the 5EAT TCU's boot block counts seven overflows, 0x820).
    fn wdt_interval(&mut self, cycle: u64) {
        let Some((from, c, per)) = self.wdt else { return };
        if self.io.get(wdt::WTCSR, 1) & 0x40 != 0 {
            return;
        }
        let ticks = cycle.saturating_sub(from) / per;
        let total = u64::from(c) + ticks;
        if total >= 0x100 {
            self.io.set(wdt::WTCSR, 1, self.io.get(wdt::WTCSR, 1) | 0x80);
            self.wdt = Some((from + ticks * per, (total % 0x100) as u8, per));
        }
    }

    fn wdt_count(&self, cycle: u64) -> u8 {
        match self.wdt {
            Some((from, c, per)) => (u64::from(c) + (cycle - from) / per).min(0xff) as u8,
            None => self.io.get(wdt::WTCNT, 1) as u8,
        }
    }

    /// Whether the watchdog has overflowed by `cycle` in watchdog mode with its reset enabled
    /// (WTCSR WT/IT and TME, RSTCSR RSTE): the chip resets itself, as a boot loader does to
    /// start the software it has just written.
    pub fn watchdog_reset(&self, cycle: u64) -> bool {
        let Some((from, c, per)) = self.wdt else { return false };
        self.io.get(wdt::WTCSR, 1) & 0x40 != 0 && self.io.get(wdt::RSTCSR + 1, 1) & 0x40 != 0 && cycle >= from + (0x100 - u64::from(c)) * per
    }

    /// The highest-priority interrupt the registers request now.
    fn requested(&self) -> Option<Irq> {
        let mut best: Option<Irq> = None;
        let mut offer = |vector: u8, level: u8| {
            if level > 0 && best.is_none_or(|b| level > b.level) {
                best = Some(Irq { vector, level });
            }
        };
        for k in 0..2 {
            let csr = self.io.get(sh7058::CMT[k], 2);
            if csr & 0xc0 == 0xc0 {
                offer(sh7058::CMT_VECTOR[k], self.level(sh7058::CMT_VECTOR[k]));
            }
        }
        for (k, &b) in sh7058::SCI.iter().enumerate() {
            let scr = self.io.get(b + 2, 1);
            let v = sh7058::SCI_VECTOR[k];
            if scr & 0x40 != 0 && !self.serial[k].to_receive.is_empty() {
                offer(v + 1, self.level(v + 1));
            }
            if scr & 0x80 != 0 && scr & 0x20 != 0 {
                offer(v + 2, self.level(v + 2)); // TDRE is always set: TXI while enabled
            }
        }
        for c in &self.can {
            let masked = bitmap(&self.io, c.base + Hcan::MBIMR);
            if bitmap(&self.io, c.base + Hcan::RXPR) & !masked != 0 {
                offer(c.vectors.0, self.level(c.vectors.0));
            }
            if bitmap(&self.io, c.base + Hcan::TXACK) & !masked != 0 {
                offer(c.vectors.1, self.level(c.vectors.1));
            }
        }
        for t in &self.timers {
            let (tsr, tier) = (self.io.get(t.tsr, 2), self.io.get(t.tier, 2));
            for &(_, flag, v) in &t.compares {
                if u32::from(flag) & tsr & tier != 0 {
                    offer(v, self.level(v));
                }
            }
        }
        let (tsr0, tier0) = (self.io.get(atu::TSR0, 2), self.io.get(atu::TIER0, 2));
        for k in 0..4 {
            if tsr0 & tier0 >> k & 1 == 1 {
                offer(84 + k as u8, self.level(84 + k as u8));
            }
        }
        let (tsr8, tier8) = (self.io.get(atu::TSR8, 2), self.io.get(atu::TIER8, 2));
        for k in 0..16 {
            if (tsr8 & tier8) >> k & 1 == 1 {
                offer(152 + k as u8, self.level(152 + k as u8));
            }
        }
        for &(_, _, _, csr, _, v) in &sh7058::AD {
            let c = self.io.get(csr, 1);
            if c & 0x40 != 0 && c & 0x80 != 0 {
                offer(v, self.level(v));
            }
        }
        best
    }
}

/// The engine reads the chip's registers, its timer inputs by name and its pin log.
impl ChipView for Sh7058 {
    fn timer_input(&self, name: &str) -> Option<InputId> {
        self.input(name).map(Input::id)
    }

    fn word(&self, addr: u32) -> u16 {
        self.io.get(addr, 2) as u16
    }

    fn pin_changes(&self, seen: u64, each: &mut dyn FnMut(u64, &str, bool)) -> u64 {
        let new = self.pin_events.saturating_sub(seen) as usize;
        let start = self.pin_log.len().saturating_sub(new);
        for e in self.pin_log.iter().skip(start) {
            each(e.cycle, &e.pin, e.high);
        }
        self.pin_events
    }
}

/// The engine's wheels drive the timer inputs, its sensors the analog inputs (or the board's
/// multiplexer's positions).
impl EngineIo for Sh7058 {
    fn input_edge(&mut self, cycle: u64, input: InputId, rising: bool) {
        self.edge(cycle, Input::from_id(input), rising);
    }

    fn set_analog(&mut self, channel: usize, position: Option<u32>, reading: u16) {
        match position {
            Some(p) => {
                self.muxed.insert((channel, p), reading);
            }
            None => {
                if let Some(a) = self.analog.get_mut(channel) {
                    *a = reading;
                }
            }
        }
    }
}
