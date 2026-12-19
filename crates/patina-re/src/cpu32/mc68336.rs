//! The on-chip peripherals of Motorola's MC68336 / MC68376 family (CPU32 microcontrollers, the
//! processor of GM's P01 / P59 powertrain controllers), as one [`Device`] for
//! [`crate::cpu32::emu::Machine`]: the counterpart of [`crate::sh::sh7058::chip::Sh7058`].
//!
//! Register layouts from the MC68336/376 User's Manual, appendix D [M]:
//! - SCIM at 0xfffa00: module configuration, reset status (power-up), clock (reads back with
//!   the PLL locked), ports C / E / F, the software watchdog (0x55 / 0xaa to SWSR), the periodic
//!   interrupt timer (PICR / PITR: period = PITM × (512 if PTP) × 4 / fref), chip selects (held);
//! - RAM module and TPU RAM control blocks (0xfffa80–0xfffbbf): held; the RAM is the machine's;
//! - QSM at 0xfffc00: the SCI (always ready to send; bytes sent are kept) and the QSPI, which
//!   runs its queue (NEWQP → ENDQP) through [`QspiDevice`]s chosen by the peripheral chip
//!   selects of each command, sets SPIF and interrupts if SPIFIE;
//! - QADC at 0xfff200: queue 1 / 2 conversions on demand (single-scan software trigger) from
//!   [`Mc68336::analog`] by channel (60 VRL, 61 VRH, 62 half), results right-justified;
//! - TPU at 0xfffe00 with its parameter RAM at 0xffff00: the host interface (TPUMCR, TICR,
//!   CIER, CFSR, HSQR, HSRR, CPR, CISR) with host service requests serviced at once and
//!   channel interrupts at the TICR level and CIBV vector; what each channel's time function
//!   does is supplied by a [`TpuFunctions`] implementation (the TPU's ROM functions differ by
//!   mask: GM's are not public);
//! - the J1850 data link controller at 0xfff600 on GM's parts (PCM Hammer's register names
//!   [W]): frames written through the transmit command / FIFO word are collected in
//!   [`Dlc::sent`]; frames placed in [`Dlc::receive`] are delivered byte by byte.
//!
//! Interrupt levels and vectors come from the registers the firmware writes. Time is the
//! machine's cycle count (one per instruction) converted with [`Mc68336::ips`].

use std::collections::{BTreeMap, VecDeque};

use serde::{Deserialize, Serialize};

use crate::sh::emu::{Device, Irq};

/// A peripheral on the QSPI bus, selected by a peripheral chip select pattern (PCS3–0 of the
/// command, as driven on the pins), or by a chip select pin the firmware drives as an output
/// of the SCIM's port C (0xfffa41).
pub trait QspiDevice {
    /// Whether it answers to this chip select pattern, with port C's pins at `port_c`.
    fn selected(&self, pcs: u8, port_c: u8) -> bool;
    /// One transfer of `bits` bits: the word sent, the word received.
    fn transfer(&mut self, tx: u16, bits: u8, cycle: u64) -> u16;
    /// The chip select was released after a transfer (end of a CONT sequence).
    fn release(&mut self) {}
}

/// A chip select driven as a pin of the SCIM's port C: selected while that pin is at `level`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortPin {
    pub bit: u8,
    #[serde(default)]
    pub level: u8,
}

impl PortPin {
    pub fn selects(&self, port_c: u8) -> bool {
        (port_c >> self.bit) & 1 == self.level & 1
    }
}

/// A chip on the QSPI that answers every transfer with one word while selected: a driver's
/// fault status with nothing wrong, a part whose answers are not modelled.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixedSpi {
    pub name: String,
    /// The chip select pattern it answers to (any, if not given).
    #[serde(default)]
    pub pcs: Option<u8>,
    /// Its chip select pin on port C (none: the pattern alone).
    #[serde(default)]
    pub port_c: Option<PortPin>,
    pub answer: u16,
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub note: String,
}

impl QspiDevice for FixedSpi {
    fn selected(&self, pcs: u8, port_c: u8) -> bool {
        self.pcs.is_none_or(|p| p & 15 == pcs & 15) && self.port_c.is_none_or(|p| p.selects(port_c))
    }

    fn transfer(&mut self, _tx: u16, _bits: u8, _cycle: u64) -> u16 {
        self.answer
    }
}

/// What a TPU time function sees: the time, the timebases and the host's channel settings.
#[derive(Debug, Clone, Copy)]
pub struct TpuCtx {
    pub cycle: u64,
    /// TCR1 and TCR2 at `cycle` (16-bit free-running counters).
    pub tcr1: u16,
    pub tcr2: u16,
    /// Emulated cycles per TCR1 tick.
    pub cycles_per_tcr1: f64,
    /// Emulated seconds at `cycle`.
    pub secs: f64,
    /// Channel function numbers (CFSR) and host sequence bits (HSQR), by channel.
    pub functions: [u8; 16],
    pub hsq: [u8; 16],
}

/// What the TPU's time functions do: the board's model of its mask's functions.
pub trait TpuFunctions {
    /// The host requested service `hsr` (1–3) for `channel`; parameter RAM is `params` (16
    /// channels × 8 words), which the function may change. Returns whether to raise the
    /// channel's interrupt now.
    fn host_request(&mut self, ctx: &TpuCtx, channel: usize, hsr: u8, params: &mut [[u16; 8]; 16]) -> bool;
    /// Advance to `ctx.cycle`: channels raise interrupts (returned as a 16-bit mask) and
    /// change parameter RAM as their functions do.
    fn run(&mut self, ctx: &TpuCtx, params: &mut [[u16; 8]; 16]) -> u16;
    /// The next cycle anything happens.
    fn next_event(&self, _cycle: u64) -> Option<u64> {
        None
    }
}

/// A model shared with the caller, who reads its state after the run.
impl<T: TpuFunctions> TpuFunctions for std::rc::Rc<std::cell::RefCell<T>> {
    fn host_request(&mut self, ctx: &TpuCtx, channel: usize, hsr: u8, params: &mut [[u16; 8]; 16]) -> bool {
        self.borrow_mut().host_request(ctx, channel, hsr, params)
    }
    fn run(&mut self, ctx: &TpuCtx, params: &mut [[u16; 8]; 16]) -> u16 {
        self.borrow_mut().run(ctx, params)
    }
    fn next_event(&self, cycle: u64) -> Option<u64> {
        self.borrow().next_event(cycle)
    }
}

/// TPU functions that do nothing but accept host requests.
#[derive(Debug, Default)]
pub struct NoTpu;

impl TpuFunctions for NoTpu {
    fn host_request(&mut self, _: &TpuCtx, _: usize, _: u8, _: &mut [[u16; 8]; 16]) -> bool {
        false
    }
    fn run(&mut self, _: &TpuCtx, _: &mut [[u16; 8]; 16]) -> u16 {
        0
    }
}

/// A host service request the firmware made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostRequest {
    pub cycle: u64,
    pub channel: u8,
    pub function: u8,
    pub hsq: u8,
    pub hsr: u8,
}

/// The J1850 data link controller.
#[derive(Debug, Default)]
pub struct Dlc {
    /// Frames the firmware sent (bytes as written, the CRC left to the controller).
    pub sent: Vec<Vec<u8>>,
    /// Frames received whole, waiting for the receive FIFO, oldest first, with their
    /// completion code.
    pub receive: VecDeque<(Vec<u8>, u8)>,
    /// Frames on the bus or waiting for it, in the order they go: (the cycle their bus time
    /// ends, bytes, sent by this controller). One frame at a time, each after the last has
    /// left the bus, as a VPW node waits for the bus to be idle.
    wire: VecDeque<(u64, Vec<u8>, bool)>,
    /// The cycle the bus is free for the next frame.
    free_at: u64,
    /// The frame being transmitted.
    tx: Vec<u8>,
    /// Bytes of the frame being received, then its completion code.
    rx: VecDeque<(u8, u8)>,
    config: u8,
    /// Interrupt configuration (0xfff606: the level in bits 2–0 [I]) and vector (0xfff607).
    int_config: u8,
    vector: u8,
    /// Frames sent come back to the receiver, as on the bus.
    pub echo: bool,
    /// Commands written (command, data): for working out the controller from the firmware.
    pub commands: Vec<(u64, u8, u8)>,
}

/// J1850's CRC byte: CRC-8, polynomial 0x1D, from 0xFF, inverted.
fn j1850_crc(frame: &[u8]) -> u8 {
    let mut crc = 0xffu8;
    for &b in frame {
        crc ^= b;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 { crc << 1 ^ 0x1d } else { crc << 1 };
        }
    }
    !crc
}

/// The completion code of a frame this controller sent, heard back from the bus.
const OWN_FRAME: u8 = 0x30;

/// A J1850 VPW frame's time on the bus (1X, 10.4 kbit/s) [W: SAE J1850's timing as
/// published]: start of frame 200 µs; each bit 64 or 128 µs (passive 0 and active 1 short),
/// the level alternating from passive; the CRC byte after the data; end of data 200 µs, when
/// a receiver has the frame. Returns (µs until received, µs until another frame may start:
/// the inter-frame separation, 300 µs after the last bit).
fn vpw_frame_us(frame: &[u8]) -> (f64, f64) {
    let mut us = 200.0;
    let mut passive = true;
    for &b in frame.iter().chain(std::iter::once(&j1850_crc(frame))) {
        for i in (0..8).rev() {
            let one = b >> i & 1 == 1;
            us += if one == passive { 128.0 } else { 64.0 };
            passive = !passive;
        }
    }
    (us + 200.0, us + 300.0)
}

impl Dlc {
    /// A frame from another node on the bus (`frame`: header and data, no CRC), given at
    /// `cycle`: it goes on the bus once it is free and is received when its time there ends.
    pub fn deliver(&mut self, frame: &[u8], cycle: u64, ips: f64) {
        self.put_on_bus(frame.to_vec(), cycle, ips, false);
    }

    fn put_on_bus(&mut self, frame: Vec<u8>, cycle: u64, ips: f64, own: bool) {
        let start = cycle.max(self.free_at);
        let (done, free) = vpw_frame_us(&frame);
        let at = |us: f64| start + (us * ips / 1e6) as u64;
        self.free_at = at(free);
        self.wire.push_back((at(done), frame, own));
    }

    /// Frames whose time on the bus has ended by `cycle`: received (this controller's own
    /// come back to it, as on the bus, and count as sent).
    fn settle(&mut self, cycle: u64) {
        while self.wire.front().is_some_and(|w| w.0 <= cycle) {
            let (_, f, own) = self.wire.pop_front().unwrap();
            // Until the firmware has given the controller its interrupt vector it is not set up
            // to receive: a frame then is lost to it, as to a node still in reset, and the
            // tester asks again [I]. (The 2004 LQ4 sets the level about 50 ms before the
            // vector; a frame between them was offered on vector 0, the reset stack pointer,
            // and the CPU halted for good.)
            let listening = self.vector != 0;
            if !own {
                if listening {
                    self.receive.push_back((f, 0x00));
                }
                continue;
            }
            // A node hears its own frame on the bus, its completion code saying so (bits 5–4
            // set): only that tells the firmware the frame went out. With the transmitter idle
            // and no such code it counts the frame lost, sends it again, and after three tries
            // keeps quiet for a while (the handler at 0x85d6e: 0x85e66 sent, 0x85f90 lost, on
            // the 2004 LQ4) [I: from the firmware; the other bits of the code are not known].
            if self.echo && listening {
                self.receive.push_back((f.clone(), OWN_FRAME));
            }
            self.sent.push(f);
        }
    }

    /// When the frame on the bus ends.
    fn next_event(&self) -> Option<u64> {
        self.wire.front().map(|w| w.0)
    }

    /// Move the next frame to receive into the FIFO, when it is empty.
    fn fill(&mut self) {
        if self.rx.is_empty() {
            if let Some((f, code)) = self.receive.pop_front() {
                // Receive state in bits 7–5: 2 a data byte of a frame received whole, then 7 its
                // completion code (bit 7 set: an error). The firmware reads them so
                // (handler 0x85d6e on the 2004 LQ4) [I: state numbers from the firmware and
                // PCM Hammer, not a data sheet].
                for b in f {
                    self.rx.push_back((2, b));
                }
                self.rx.push_back((7, code));
            }
        }
    }

    fn status(&mut self) -> u8 {
        self.fill();
        let state = self.rx.front().map_or(0, |&(s, _)| s);
        // Bits 1–0: the transmitter busy, from the first byte of a frame until its time on the
        // bus ends [I: the firmware waits for them to read 0 before it counts a frame sent and
        // starts the next (0x41df6, the handler at 0x85f90 on the 2004 LQ4); the value
        // while busy is not known, any but 0 does].
        let busy = !self.tx.is_empty() || self.wire.iter().any(|w| w.2);
        state << 5 | u8::from(busy)
    }

    /// A frame waits to be read: the controller requests its interrupt.
    fn pending(&mut self) -> bool {
        self.fill();
        !self.rx.is_empty()
    }

    fn read_fifo(&mut self) -> u8 {
        self.rx.pop_front().map_or(0, |(_, b)| b)
    }

    fn command(&mut self, cmd: u8, data: u8, cycle: u64, ips: f64) {
        if self.commands.len() < 100_000 {
            self.commands.push((cycle, cmd, data));
        }
        // PCM Hammer's sequence: 0x14 first byte, 0x0c last byte, 0x03 end; other bytes
        // through the FIFO alone [W].
        match cmd {
            0x14 => {
                self.tx.clear();
                self.tx.push(data);
            }
            0x0c => {
                self.tx.push(data);
                let f = std::mem::take(&mut self.tx);
                if !f.is_empty() {
                    self.put_on_bus(f, cycle, ips, true);
                }
            }
            0x03 | 0x02 => {}
            _ => self.tx.push(data),
        }
    }
}

/// The QSPI and SCI.
#[derive(Debug)]
pub struct Qsm {
    pub regs: [u8; 0x20],
    /// Receive (0x00), transmit (0x20) and command (0x40) RAM.
    pub ram: [u8; 0x50],
    /// Bytes the SCI sent.
    sci_sent: Vec<u8>,
    /// Bytes for the SCI to receive.
    sci_receive: VecDeque<u8>,
    /// When the running queue finishes.
    done_at: Option<u64>,
    /// Queues run.
    pub queues: u64,
    /// Transfers per chip select pattern.
    pub transfers: BTreeMap<u8, u64>,
    /// Transfers kept for study, up to `log_limit` (0: none): (cycle, chip select pattern,
    /// bits, sent, received, chip select held after).
    pub log: Vec<(u64, u8, u8, u16, u16, bool)>,
    pub log_limit: usize,
}

impl Default for Qsm {
    fn default() -> Self {
        Qsm {
            regs: [0; 0x20],
            ram: [0; 0x50],
            sci_sent: Vec::new(),
            sci_receive: VecDeque::new(),
            done_at: None,
            queues: 0,
            transfers: BTreeMap::new(),
            log: Vec::new(),
            log_limit: 0,
        }
    }
}

/// The QADC.
#[derive(Debug)]
pub struct Qadc {
    pub regs: [u16; 0x18],
    pub ccw: [u16; 40],
    pub result: [u16; 40],
    /// Conversion scans run (queue 1, queue 2).
    pub scans: [u64; 2],
}

impl Default for Qadc {
    fn default() -> Self {
        Qadc { regs: [0; 0x18], ccw: [0; 40], result: [0; 40], scans: [0; 2] }
    }
}

/// The TPU host interface.
pub struct Tpu {
    /// TPUMCR … CISR (0xfffe00–0xfffe21), by word.
    pub regs: [u16; 0x12],
    pub params: [[u16; 8]; 16],
    pub functions: Box<dyn TpuFunctions>,
    pub requests: Vec<HostRequest>,
}

impl Tpu {
    pub fn function(&self, ch: usize) -> u8 {
        let w = self.regs[6 + (3 - ch / 4)];
        ((w >> (4 * (ch % 4))) & 15) as u8
    }
    fn two(&self, base: usize, ch: usize) -> u8 {
        let w = self.regs[base + (1 - ch / 8)];
        ((w >> (2 * (ch % 8))) & 3) as u8
    }
    pub fn hsq(&self, ch: usize) -> u8 {
        self.two(0xa, ch)
    }
    fn functions_all(&self) -> [u8; 16] {
        std::array::from_fn(|c| self.function(c))
    }
    fn hsq_all(&self) -> [u8; 16] {
        std::array::from_fn(|c| self.hsq(c))
    }
}

/// The chip's modules.
pub struct Mc68336 {
    /// Instructions per second of the emulated clock (converting cycles to time).
    pub ips: f64,
    /// The PIT's reference frequency (32.768 kHz crystal).
    pub fref: f64,
    /// The system clock (Hz), for the TPU's timebases.
    pub fsys: f64,
    pub scim: [u8; 0x80],
    /// RAM module / TPU RAM control blocks, 0xfffa80–0xfffbbf.
    ramctl: [u8; 0x140],
    pub qsm: Qsm,
    pub qadc: Qadc,
    pub tpu: Tpu,
    pub dlc: Dlc,
    /// Analog inputs by QADC channel, 10-bit.
    pub analog: [u16; 64],
    /// Digital port inputs (QADC port A / B, SCIM ports E / F), as read when not outputs.
    port_in: BTreeMap<u32, u8>,
    pub spi: Vec<Box<dyn QspiDevice>>,
    /// Software watchdog services (0x55 then 0xaa).
    pub watchdog_services: u64,
    sypcr_written: bool,
    swsr_armed: bool,
    pit_next: Option<u64>,
    pit_pending: bool,
    /// Periodic interrupts raised.
    pub pit_count: u64,
    /// Register uses outside the modules modelled: address → (reads, writes).
    pub unknown: BTreeMap<u32, (u64, u64)>,
    unknown_regs: BTreeMap<u32, u8>,
    cycle: u64,
}

const BASE: u32 = 0x00ff_f000;

impl Mc68336 {
    pub fn new(functions: Box<dyn TpuFunctions>) -> Mc68336 {
        let mut scim = [0u8; 0x80];
        // RSR: power-up and external reset.
        scim[0x07] = 0xc0;
        Mc68336 {
            ips: 4_000_000.0,
            fref: 32_768.0,
            fsys: 24_117_248.0,
            scim,
            ramctl: [0; 0x140],
            qsm: Qsm::default(),
            qadc: Qadc::default(),
            tpu: Tpu { regs: [0; 0x12], params: [[0; 8]; 16], functions, requests: Vec::new() },
            dlc: Dlc { echo: true, ..Dlc::default() },
            analog: [0; 64],
            port_in: BTreeMap::new(),
            spi: Vec::new(),
            watchdog_services: 0,
            sypcr_written: false,
            swsr_armed: false,
            pit_next: None,
            pit_pending: false,
            pit_count: 0,
            unknown: BTreeMap::new(),
            unknown_regs: BTreeMap::new(),
            cycle: 0,
        }
    }

    fn secs(&self, cycles: u64) -> f64 {
        cycles as f64 / self.ips
    }

    fn cycles(&self, secs: f64) -> u64 {
        (secs * self.ips).round().max(1.0) as u64
    }

    fn w(b: &[u8], i: usize) -> u16 {
        u16::from(b[i]) << 8 | u16::from(b[i + 1])
    }

    // ---------------------------------------------------------------- SCIM

    fn pit_period(&self) -> Option<u64> {
        let pitr = Self::w(&self.scim, 0x24);
        let pitm = u32::from(pitr & 0xff);
        if pitm == 0 {
            return None;
        }
        let pre = if pitr & 0x100 != 0 { 512.0 } else { 1.0 };
        Some(self.cycles(f64::from(pitm) * pre * 4.0 / self.fref))
    }

    fn scim_write(&mut self, off: usize, v: u8) {
        if off == 0x27 {
            match (v, self.swsr_armed) {
                (0x55, _) => self.swsr_armed = true,
                (0xaa, true) => {
                    self.swsr_armed = false;
                    self.watchdog_services += 1;
                }
                _ => self.swsr_armed = false,
            }
            return;
        }
        if off == 0x07 {
            return;
        }
        // SYPCR (0xfffa21) takes one write after reset; later ones are ignored [M].
        if off == 0x21 {
            if self.sypcr_written {
                return;
            }
            self.sypcr_written = true;
        }
        self.scim[off] = v;
        if off == 0x24 || off == 0x25 {
            self.pit_next = self.pit_period().map(|p| self.cycle + p);
        }
    }

    fn scim_read(&mut self, off: usize) -> u8 {
        match off {
            // SYNCR low byte: SLOCK (bit 3) set — the clock is locked.
            0x05 => self.scim[0x05] | 0x08,
            _ => self.scim[off],
        }
    }

    // ---------------------------------------------------------------- QSM

    fn spcr2(&self) -> u16 {
        Self::w(&self.qsm.regs, 0x1c)
    }

    fn qsm_write(&mut self, off: usize, v: u8, cycle: u64) {
        match off {
            // SCDR low byte: a byte sent.
            0x0f => self.qsm.sci_sent.push(v),
            // SPSR: flags cleared by writing them 0 (after reading them 1).
            0x1f => {
                self.qsm.regs[0x1f] &= v | 0x0f;
            }
            _ => {
                self.qsm.regs[off] = v;
                // SPE (SPCR1 bit 15) set: run the queue.
                if off == 0x1a && v & 0x80 != 0 && self.qsm.done_at.is_none() {
                    self.start_queue(cycle);
                }
                // SPCR3 HALT (bit 0): halted at the end of the current transfer (HALTA).
                if off == 0x1e && v & 1 != 0 && self.qsm.done_at.is_none() {
                    self.qsm.regs[0x1f] |= 0x20;
                }
            }
        }
    }

    fn start_queue(&mut self, cycle: u64) {
        let spcr0 = Self::w(&self.qsm.regs, 0x18);
        let spcr2 = self.spcr2();
        let new = usize::from(spcr2 & 15);
        let end = usize::from((spcr2 >> 8) & 15);
        let bits0 = ((spcr0 >> 10) & 15) as u8;
        let mut i = new;
        let mut n = 0u64;
        loop {
            let cmd = self.qsm.ram[0x40 + i];
            let bits = if cmd & 0x40 != 0 && bits0 != 0 {
                bits0
            } else if cmd & 0x40 != 0 {
                16
            } else {
                8
            };
            let pcs = cmd & 15;
            let tx = Self::w(&self.qsm.ram, 0x20 + 2 * i);
            let mut rx = 0xffff;
            for d in self.spi.iter_mut() {
                if d.selected(pcs, self.scim[0x41]) {
                    rx = d.transfer(tx, bits, cycle);
                    if cmd & 0x80 == 0 {
                        d.release();
                    }
                }
            }
            *self.qsm.transfers.entry(pcs).or_default() += 1;
            if self.qsm.log.len() < self.qsm.log_limit {
                self.qsm.log.push((cycle, pcs, bits, tx, rx, cmd & 0x80 != 0));
            }
            self.qsm.ram[2 * i] = (rx >> 8) as u8;
            self.qsm.ram[2 * i + 1] = rx as u8;
            n += u64::from(bits);
            if i == end {
                break;
            }
            i = (i + 1) % 16;
            if i == new {
                break;
            }
        }
        // The serial clock is fsys / (2 × SPBR); the queue takes its bits at that rate.
        let spbr = f64::from(spcr0 & 0xff).max(2.0);
        let dur = self.cycles(n as f64 * 2.0 * spbr / self.fsys).max(4);
        self.qsm.done_at = Some(cycle + dur);
        self.qsm.queues += 1;
        // The queue pointer shows the last command done.
        self.qsm.regs[0x1f] = (self.qsm.regs[0x1f] & 0xf0) | end as u8;
    }

    fn qsm_tick(&mut self, cycle: u64) {
        if let Some(t) = self.qsm.done_at {
            if cycle >= t {
                self.qsm.done_at = None;
                self.qsm.regs[0x1f] |= 0x80;
                let spcr2 = self.spcr2();
                if self.qsm.regs[0x1e] & 1 != 0 {
                    self.qsm.regs[0x1f] |= 0x20;
                } else if spcr2 & 0x4000 != 0 && self.qsm.regs[0x1a] & 0x80 != 0 {
                    // Wraparound: start again at NEWQP (WRTO 0) or 0.
                    self.start_queue(cycle);
                } else {
                    self.qsm.regs[0x1a] &= 0x7f;
                }
            }
        }
    }

    fn qsm_read(&mut self, off: usize) -> u8 {
        match off {
            // SCSR: TDRE and TC always; RDRF when a byte waits.
            0x0c => 0x01,
            0x0d => 0x80 | 0x40 | if self.qsm.sci_receive.is_empty() { 0 } else { 0x20 },
            0x0f => self.qsm.sci_receive.pop_front().unwrap_or(0),
            _ => self.qsm.regs[off],
        }
    }

    // ---------------------------------------------------------------- QADC

    fn qadc_write(&mut self, off: usize, v: u16) {
        match off {
            0x00..=0x2f => {
                self.qadc.regs[off / 2] = v;
                // QACR1 / QACR2: single-scan enable (bit 13) with a software-triggered mode.
                for (q, reg) in [(0usize, 0x0c), (1, 0x0e)] {
                    if off == reg && v & 0x2000 != 0 {
                        self.scan(q);
                    }
                }
            }
            0x30..=0x7f => self.qadc.ccw[(off - 0x30) / 2] = v & 0x3ff,
            _ => {}
        }
    }

    fn scan(&mut self, q: usize) {
        let bq2 = usize::from(self.qadc.regs[0x0e / 2] & 0x7f).min(40);
        let range = if q == 0 { 0..bq2 } else { bq2..40 };
        for i in range {
            let chan = usize::from(self.qadc.ccw[i] & 63);
            if chan == 63 {
                break;
            }
            self.qadc.result[i] = match chan {
                60 => 0,
                61 => 1023,
                62 => 512,
                c => self.analog[c] & 0x3ff,
            };
        }
        self.qadc.scans[q] += 1;
        // QASR: CF1 (bit 15) / CF2 (bit 13); the scan enable clears.
        self.qadc.regs[0x10 / 2] |= if q == 0 { 0x8000 } else { 0x2000 };
        self.qadc.regs[if q == 0 { 0x0c } else { 0x0e } / 2] &= !0x2000;
    }

    /// Result word `i`: the last scan's, or — in a queue the firmware runs by itself
    /// (continuous, interval-timer or externally triggered scans) — the input as it is now, as
    /// if the queue had just converted it [M: QACR1 MQ1 bits 10-8, QACR2 MQ2 bits 12-8, BQ2
    /// bits 6-0; the trigger's timing (the interval, the external pulse) is not modelled].
    fn qadc_result(&self, i: usize) -> u16 {
        let bq2 = usize::from(self.qadc.regs[0x0e / 2] & 0x7f).min(40);
        let mode = if i < bq2 { (self.qadc.regs[0x0c / 2] >> 8) & 7 } else { (self.qadc.regs[0x0e / 2] >> 8) & 0x1f };
        // 0 disabled, 1 single scan started by software: the result stays the last scan's.
        if mode <= 1 || i >= 40 {
            return self.qadc.result[i.min(39)];
        }
        match usize::from(self.qadc.ccw[i] & 63) {
            60 => 0,
            61 => 1023,
            62 => 512,
            63 => self.qadc.result[i],
            c => self.analog[c] & 0x3ff,
        }
    }

    fn qadc_read(&self, off: usize) -> u16 {
        match off {
            0x06 => {
                let pa = self.port_in.get(&0xfff206).copied().unwrap_or(0xff);
                let pb = self.port_in.get(&0xfff207).copied().unwrap_or(0xff);
                u16::from(pa) << 8 | u16::from(pb)
            }
            0x00..=0x2f => self.qadc.regs[off / 2],
            0x30..=0x7f => self.qadc.ccw[(off - 0x30) / 2],
            // Result tables: right-justified, left-justified signed, left-justified unsigned.
            0xb0..=0xff => self.qadc_result((off - 0xb0) / 2),
            0x130..=0x17f => (self.qadc_result((off - 0x130) / 2) << 6) ^ 0x8000,
            0x1b0..=0x1ff => self.qadc_result((off - 0x1b0) / 2) << 6,
            _ => 0,
        }
    }

    // ---------------------------------------------------------------- TPU

    fn tpu_write(&mut self, off: usize, v: u16, cycle: u64) {
        let i = off / 2;
        match i {
            // CISR: flags cleared by writing 0.
            0x10 => self.tpu.regs[0x10] &= v,
            // HSRR0 / HSRR1: service each channel requested, then clear its bits.
            0x0c | 0x0d => {
                for k in 0..8 {
                    let hsr = ((v >> (2 * k)) & 3) as u8;
                    if hsr == 0 {
                        continue;
                    }
                    let ch = if i == 0x0c { 8 + k } else { k };
                    let function = self.tpu.function(ch);
                    let hsq = self.tpu.hsq(ch);
                    if self.tpu.requests.len() < 100_000 {
                        self.tpu.requests.push(HostRequest { cycle, channel: ch as u8, function, hsq, hsr });
                    }
                    let ctx = self.tpu_ctx(cycle);
                    if self.tpu.functions.host_request(&ctx, ch, hsr, &mut self.tpu.params) {
                        self.tpu.regs[0x10] |= 1 << ch;
                    }
                }
            }
            0x00..=0x0f => self.tpu.regs[i] = v,
            0x80..=0xff => {
                let p = i - 0x80;
                self.tpu.params[p / 8][p % 8] = v;
            }
            _ => {}
        }
    }

    fn tpu_read(&self, off: usize) -> u16 {
        let i = off / 2;
        match i {
            // Host service requests are serviced at once: HSRR reads 0.
            0x0c | 0x0d => 0,
            0x00..=0x10 => self.tpu.regs[i],
            0x80..=0xff => {
                let p = i - 0x80;
                self.tpu.params[p / 8][p % 8]
            }
            _ => 0,
        }
    }

    /// Emulated cycles per TCR1 tick: fsys ÷ (32, or 4 with PSCK) ÷ 2^TCR1P, or fsys ÷ 2 with
    /// TPUMCR bit 4 set (the TPU2's DIV2) [I: the P59 firmware's engine-speed constants need
    /// TCR1 at fsys ÷ 2 with TPUMCR 0x6033].
    pub fn cycles_per_tcr1(&self) -> f64 {
        let mcr = self.tpu.regs[0];
        let div = if mcr & 0x10 != 0 { 2.0 } else { (if mcr & 0x40 != 0 { 4.0 } else { 32.0 }) * f64::from(1u32 << ((mcr >> 13) & 3)) };
        self.ips * div / self.fsys
    }

    /// TCR1 at `cycle`.
    pub fn tcr1_at(&self, cycle: u64) -> u16 {
        (cycle as f64 / self.cycles_per_tcr1()) as u64 as u16
    }

    fn tpu_ctx(&self, cycle: u64) -> TpuCtx {
        let per = self.cycles_per_tcr1();
        let mcr = self.tpu.regs[0];
        // TCR2 from the T2CLK pin is not modelled: it counts fsys ÷ 8 ÷ 2^TCR2P.
        let per2 = self.ips * 8.0 * f64::from(1u32 << ((mcr >> 11) & 3)) / self.fsys;
        TpuCtx {
            cycle,
            tcr1: self.tcr1_at(cycle),
            tcr2: (cycle as f64 / per2) as u64 as u16,
            cycles_per_tcr1: per,
            secs: self.secs(cycle),
            functions: self.tpu.functions_all(),
            hsq: self.tpu.hsq_all(),
        }
    }

    fn tpu_tick(&mut self, cycle: u64) {
        let ctx = self.tpu_ctx(cycle);
        let raised = self.tpu.functions.run(&ctx, &mut self.tpu.params);
        self.tpu.regs[0x10] |= raised;
    }

    // ---------------------------------------------------------------- bus

    fn word_read(&mut self, a: u32) -> u16 {
        let off = (a - BASE) as usize;
        match off {
            0x200..=0x3ff => self.qadc_read(off - 0x200),
            0x600..=0x60f => {
                let r = off - 0x600;
                if r == 0x0e {
                    let s = self.dlc.status();
                    let b = if s != 0 { self.dlc.read_fifo() } else { 0 };
                    u16::from(s) << 8 | u16::from(b)
                } else {
                    let hi = self.byte_read(a);
                    let lo = self.byte_read(a + 1);
                    u16::from(hi) << 8 | u16::from(lo)
                }
            }
            0xe00..=0xfff => self.tpu_read(off - 0xe00),
            _ => {
                let hi = self.byte_read(a);
                let lo = self.byte_read(a + 1);
                u16::from(hi) << 8 | u16::from(lo)
            }
        }
    }

    fn byte_read(&mut self, a: u32) -> u8 {
        let off = (a - BASE) as usize;
        match off {
            0x200..=0x3ff => {
                let w = self.qadc_read((off - 0x200) & !1);
                if off % 2 == 0 { (w >> 8) as u8 } else { w as u8 }
            }
            0x600..=0x60f => match off - 0x600 {
                0x00 => self.dlc.config,
                0x06 => self.dlc.int_config,
                0x07 => self.dlc.vector,
                0x0e => self.dlc.status(),
                0x0f => self.dlc.read_fifo(),
                _ => 0,
            },
            0xa00..=0xa7f => self.scim_read(off - 0xa00),
            0xa80..=0xbbf => self.ramctl[off - 0xa80],
            0xc00..=0xc1f => self.qsm_read(off - 0xc00),
            0xd00..=0xd4f => self.qsm.ram[off - 0xd00],
            0xe00..=0xfff => {
                let w = self.tpu_read((off - 0xe00) & !1);
                if off % 2 == 0 { (w >> 8) as u8 } else { w as u8 }
            }
            _ => {
                self.unknown.entry(a).or_default().0 += 1;
                self.unknown_regs.get(&a).copied().unwrap_or(0)
            }
        }
    }

    fn word_write(&mut self, a: u32, v: u16, cycle: u64) {
        let off = (a - BASE) as usize;
        match off {
            0x200..=0x3ff => self.qadc_write(off - 0x200, v),
            0x60c => self.dlc.command((v >> 8) as u8, v as u8, cycle, self.ips),
            0xe00..=0xfff => self.tpu_write(off - 0xe00, v, cycle),
            _ => {
                self.byte_write(a, (v >> 8) as u8, cycle);
                self.byte_write(a + 1, v as u8, cycle);
            }
        }
    }

    fn byte_write(&mut self, a: u32, v: u8, cycle: u64) {
        let off = (a - BASE) as usize;
        match off {
            0x200..=0x3ff => {
                let o = (off - 0x200) & !1;
                let w = self.qadc_read(o);
                let w = if off % 2 == 0 { (w & 0xff) | u16::from(v) << 8 } else { (w & 0xff00) | u16::from(v) };
                self.qadc_write(o, w);
            }
            0x600..=0x60f => match off - 0x600 {
                0x00 => self.dlc.config = v,
                0x06 => self.dlc.int_config = v,
                0x07 => self.dlc.vector = v,
                0x0c => self.dlc.command(v, 0, cycle, self.ips),
                0x0d => self.dlc.command(0, v, cycle, self.ips),
                _ => {}
            },
            0xa00..=0xa7f => self.scim_write(off - 0xa00, v),
            0xa80..=0xbbf => self.ramctl[off - 0xa80] = v,
            0xc00..=0xc1f => self.qsm_write(off - 0xc00, v, cycle),
            0xd00..=0xd4f => self.qsm.ram[off - 0xd00] = v,
            0xe00..=0xfff => {
                let o = (off - 0xe00) & !1;
                let w = self.tpu_read(o);
                let w = if off % 2 == 0 { (w & 0xff) | u16::from(v) << 8 } else { (w & 0xff00) | u16::from(v) };
                // A byte write to HSRR requests only the channels in that byte.
                let w = if o == 0x18 || o == 0x1a { if off % 2 == 0 { u16::from(v) << 8 } else { u16::from(v) } } else { w };
                self.tpu_write(o, w, cycle);
            }
            _ => {
                self.unknown.entry(a).or_default().1 += 1;
                self.unknown_regs.insert(a, v);
            }
        }
    }

    fn advance(&mut self, cycle: u64) {
        self.cycle = cycle;
        if let Some(t) = self.pit_next {
            if cycle >= t {
                self.pit_pending = true;
                self.pit_count += 1;
                let p = self.pit_period().unwrap_or(u64::MAX / 4);
                let mut n = t + p;
                if n <= cycle {
                    n = cycle + p;
                }
                self.pit_next = Some(n);
            }
        }
        self.qsm_tick(cycle);
        self.dlc.settle(cycle);
    }

    /// Seconds of emulated time at `cycle`.
    pub fn seconds(&self, cycle: u64) -> f64 {
        self.secs(cycle)
    }
}

impl Device for Mc68336 {
    fn holds(&self, addr: u32) -> bool {
        addr >= BASE
    }

    fn read(&mut self, addr: u32, size: u8, cycle: u64) -> u32 {
        self.advance(cycle);
        // The TPU's functions act when the host looks (none runs on its own yet).
        if addr >= 0xfffe00 {
            self.tpu_tick(cycle);
        }
        match size {
            1 => u32::from(self.byte_read(addr)),
            2 => u32::from(self.word_read(addr)),
            _ => u32::from(self.word_read(addr)) << 16 | u32::from(self.word_read(addr + 2)),
        }
    }

    fn write(&mut self, addr: u32, size: u8, value: u32, cycle: u64) {
        self.advance(cycle);
        match size {
            1 => self.byte_write(addr, value as u8, cycle),
            2 => self.word_write(addr, value as u16, cycle),
            _ => {
                self.word_write(addr, (value >> 16) as u16, cycle);
                self.word_write(addr + 2, value as u16, cycle);
            }
        }
    }

    fn interrupt(&mut self, cycle: u64) -> Option<Irq> {
        self.advance(cycle);
        let mut best: Option<Irq> = None;
        let mut offer = |level: u16, vector: u8| {
            let level = (level & 7) as u8;
            if level > 0 && best.is_none_or(|b| level > b.level) {
                best = Some(Irq { vector, level });
            }
        };
        // TPU channels: TICR CIRL (10–8), CIBV (7–4); CIER enables.
        let pending = self.tpu.regs[0x10] & self.tpu.regs[0x05];
        if pending != 0 {
            let ticr = self.tpu.regs[0x04];
            let ch = 15 - pending.leading_zeros() as u8;
            offer(ticr >> 8, ((ticr & 0xf0) as u8) | ch);
        }
        // PIT: PICR PIRQL (10–8), PIV (7–0).
        if self.pit_pending {
            let picr = Self::w(&self.scim, 0x22);
            offer(picr >> 8, picr as u8);
        }
        // QSPI finished: QILR ILQSPI (5–3), QIVR | 1.
        if self.qsm.regs[0x1f] & 0x80 != 0 && self.spcr2() & 0x8000 != 0 {
            offer(u16::from(self.qsm.regs[0x04] >> 3), self.qsm.regs[0x05] | 1);
        }
        // QADC queue complete: QADCINT IRL1 (14–12) / IRL2 (10–8), IVB (7–2); CIE1 / CIE2.
        let qasr = self.qadc.regs[0x10 / 2];
        let int = self.qadc.regs[0x04 / 2];
        if qasr & 0x8000 != 0 && self.qadc.regs[0x0c / 2] & 0x8000 != 0 {
            offer(int >> 12, (int & 0xfc) as u8);
        }
        if qasr & 0x2000 != 0 && self.qadc.regs[0x0e / 2] & 0x8000 != 0 {
            offer(int >> 8, (int & 0xfc) as u8 | 2);
        }
        // DLC: a received frame waits.
        if self.dlc.pending() {
            offer(u16::from(self.dlc.int_config & 7), self.dlc.vector);
        }
        if let Some(b) = best {
            // The PIT request is taken once.
            let picr = Self::w(&self.scim, 0x22);
            if self.pit_pending && b.vector == picr as u8 {
                self.pit_pending = false;
            }
        }
        best
    }

    fn next_event(&self, cycle: u64) -> Option<u64> {
        [self.pit_next, self.qsm.done_at, self.tpu.functions.next_event(cycle), self.dlc.next_event()].into_iter().flatten().filter(|&t| t > cycle).min()
    }
}

/// Registers of an external chip on a chip select whose function is not known yet: reads
/// give back the last value written (or `fill`), free-running counters count, and every use
/// is counted.
#[derive(Debug)]
pub struct Registers {
    pub name: String,
    pub start: u32,
    pub len: u32,
    pub fill: u8,
    /// 16-bit free-running counters: (word address, emulated cycles per count).
    pub counters: Vec<(u32, f64)>,
    /// Word registers that always read a value (identification, status): address → value.
    pub fixed: BTreeMap<u32, u16>,
    /// Word registers [start, end) whose reads keep only `mask` of the value written (status
    /// bits that read differently from the configuration written there).
    pub read_masks: Vec<(u32, u32, u16)>,
    /// Input pins on byte registers: (address, mask, levels). The bits in `mask` read as
    /// `levels`, whatever was written (a port's pins driven from outside).
    pub inputs: Vec<(u32, u8, u8)>,
    pub values: BTreeMap<u32, u8>,
    /// address → (reads, writes)
    pub uses: BTreeMap<u32, (u64, u64)>,
    /// Writes in order: (cycle, address, size, value), the first ones.
    pub log: Vec<(u64, u32, u8, u32)>,
}

impl Registers {
    pub fn new(name: &str, start: u32, len: u32) -> Registers {
        Registers {
            name: name.into(),
            start,
            len,
            fill: 0,
            counters: Vec::new(),
            fixed: BTreeMap::new(),
            read_masks: Vec::new(),
            inputs: Vec::new(),
            values: BTreeMap::new(),
            uses: BTreeMap::new(),
            log: Vec::new(),
        }
    }

    /// Set the input pins in `mask` of byte register `addr` to `levels`.
    pub fn set_inputs(&mut self, addr: u32, mask: u8, levels: u8) {
        self.inputs.retain(|p| !(p.0 == addr && p.1 == mask));
        self.inputs.push((addr, mask, levels));
    }

    /// The word last written at `addr` (the fill where nothing was).
    pub fn word(&self, addr: u32) -> u16 {
        let b = |a: u32| self.values.get(&a).copied().unwrap_or(self.fill);
        u16::from(b(addr)) << 8 | u16::from(b(addr + 1))
    }
}

impl Device for Registers {
    fn holds(&self, addr: u32) -> bool {
        addr >= self.start && addr < self.start + self.len
    }
    fn read(&mut self, addr: u32, size: u8, cycle: u64) -> u32 {
        self.uses.entry(addr).or_default().0 += 1;
        if let Some(&(a, per)) = self.counters.iter().find(|&&(a, _)| a & !1 == addr & !1) {
            let v = (cycle as f64 / per) as u64 as u16;
            return match (size, addr == a) {
                (1, true) => u32::from(v >> 8),
                (1, false) => u32::from(v & 0xff),
                _ => u32::from(v),
            };
        }
        if let Some(&v) = self.fixed.get(&(addr & !1)) {
            return match (size, addr % 2) {
                (1, 0) => u32::from(v >> 8),
                (1, _) => u32::from(v & 0xff),
                _ => u32::from(v),
            };
        }
        let byte = |a: u32| {
            let v = self.values.get(&a).copied().unwrap_or(self.fill);
            self.inputs.iter().filter(|p| p.0 == a).fold(v, |v, &(_, m, l)| (v & !m) | (l & m))
        };
        let raw = (0..u32::from(size)).fold(0, |v, i| (v << 8) | u32::from(byte(addr + i)));
        match self.read_masks.iter().find(|&&(a, b, _)| addr >= a && addr < b) {
            Some(&(_, _, m)) => match (size, addr % 2) {
                (1, 0) => raw & u32::from(m >> 8),
                (1, _) => raw & u32::from(m & 0xff),
                (2, _) => raw & u32::from(m),
                _ => raw & (u32::from(m) << 16 | u32::from(m)),
            },
            None => raw,
        }
    }
    fn write(&mut self, addr: u32, size: u8, value: u32, cycle: u64) {
        self.uses.entry(addr).or_default().1 += 1;
        if self.log.len() < 200_000 {
            self.log.push((cycle, addr, size, value));
        }
        for i in 0..u32::from(size) {
            self.values.insert(addr + i, (value >> (8 * (u32::from(size) - 1 - i))) as u8);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_takes_its_time_on_the_bus_and_the_next_waits_for_it() {
        // The usual example: 68 6A F1 01 00 goes with CRC 17.
        assert_eq!(j1850_crc(&[0x68, 0x6a, 0xf1, 0x01, 0x00]), 0x17);
        // Six bytes with the CRC: 48 bits of 64 or 128 µs, between start of frame and end of
        // data: about 5 ms.
        let (done, free) = vpw_frame_us(&[0x68, 0x6a, 0xf1, 0x01, 0x00]);
        assert!((4400.0..5600.0).contains(&done), "{done}");
        assert_eq!(free - done, 100.0);

        // One cycle a µs. The controller, set up (its vector given), sends a frame; another
        // node's comes 100 µs later.
        let mut d = Dlc { echo: true, vector: 0x40, ..Dlc::default() };
        let own = [0x48, 0x6b, 0x10, 0x41, 0x0c, 0x0b, 0xc7];
        d.command(0x14, own[0], 0, 1e6);
        for &b in &own[1..6] {
            d.command(0x00, b, 0, 1e6);
        }
        d.command(0x0c, own[6], 0, 1e6);
        d.deliver(&[0x68, 0x6a, 0xf1, 0x01, 0x05], 100, 1e6);
        // While its frame is on the bus the transmitter is busy and nothing has come in.
        d.settle(100);
        assert_eq!(d.status(), 0x01);
        assert!(d.sent.is_empty());
        // Its own frame comes back first, marked as its own; the other node's, which waited
        // for the bus, after it.
        let (own_done, _) = vpw_frame_us(&own);
        d.settle(own_done as u64);
        assert_eq!(d.sent, [own.to_vec()]);
        assert_eq!(d.status() & 0x03, 0, "idle once its frame has gone");
        let read = |d: &mut Dlc| std::iter::from_fn(|| (d.status() != 0).then(|| (d.status() >> 5, d.read_fifo()))).collect::<Vec<_>>();
        let first = read(&mut d);
        assert_eq!(first.last(), Some(&(7, OWN_FRAME)));
        assert_eq!(first.len(), own.len() + 1);
        assert!(read(&mut d).is_empty(), "the request is still on the bus");
        d.settle(u64::MAX);
        let second = read(&mut d);
        assert_eq!(second.iter().map(|x| x.1).collect::<Vec<_>>(), [0x68, 0x6a, 0xf1, 0x01, 0x05, 0x00]);
    }
}
