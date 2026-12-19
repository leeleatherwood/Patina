//! Running controller code: an SH-2 / SH-2E interpreter over an image.
//!
//! This is the first level of emulation: run one routine from chosen registers and memory and
//! see what it reads, writes and calls. Nothing is inferred; the code runs. The chip's other
//! hardware (timers, CAN, analog inputs) plugs into the address space as a [`Device`]; none is
//! built in, so a routine that reads a hardware register gets what the run was given and the
//! read is listed among its inputs. Booting a whole image against simulated hardware (a
//! digital engine: crank and cam signals in, injector and spark pulses out) is built from
//! devices driven by [`Machine::cycle`], not from changes to the core.
//!
//! The SH-2E floating-point unit rounds toward zero and flushes denormals; so does this.
//!
//! With [`Machine::cpu`] set to [`Cpu::Sh2a`] it runs the SH-2A's instructions too (see
//! [`crate::sh`]): 32-bit instructions, `jsr/n` / `rts/n` / `rtv/n` without a delay slot,
//! `TBR`, and the register banks ([`Banks`]) an interrupt saves to and `resbank` restores
//! from. Its FPU's double precision (FPSCR.PR / SZ set) is decoded, not run: such an
//! instruction stops the run as illegal.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::Serialize;

use crate::mem::Memory;
use crate::{Image, sh, sh::Cpu};

/// Where a routine run by [`Machine::call`] returns to: reaching it ends the run.
pub const RETURN: u32 = 0x0f00_0000;

/// Hardware mapped into the address space (a timer unit, a CAN controller, an engine model
/// behind them). It sees every access to the addresses it holds.
pub trait Device {
    /// Whether the address is the device's: the same answer for the device's life (the SH-2
    /// machine remembers which memory no device holds).
    fn holds(&self, addr: u32) -> bool;
    fn read(&mut self, addr: u32, size: u8, cycle: u64) -> u32;
    fn write(&mut self, addr: u32, size: u8, value: u32, cycle: u64);
    /// The interrupt it requests at `cycle`, if any: the highest-priority one. A request stays
    /// until the code clears its cause in the device, as on the chip.
    fn interrupt(&mut self, _cycle: u64) -> Option<Irq> {
        None
    }
    /// Asked right after [`Device::interrupt`] at `cycle`: until which cycle it would answer
    /// the same, unless it is read or written (or its owner changes it between runs). The SH-2
    /// machine asks again no sooner. The default asks every cycle.
    fn interrupt_until(&self, cycle: u64) -> u64 {
        cycle + 1
    }
    /// The next cycle anything happens in it (a timer reaching its compare value): a sleeping
    /// CPU skips to the earliest.
    fn next_event(&self, _cycle: u64) -> Option<u64> {
        None
    }
    /// A transfer the device started on its last write (a DMA channel enabled), for the
    /// machine to carry out on its bus right after that write. The device has already left
    /// its own registers as the finished transfer leaves them.
    fn take_transfer(&mut self) -> Option<Transfer> {
        None
    }
}

/// A memory-to-memory transfer a device starts (a DMA channel): `count` units of `size` bytes
/// read at `src` and written at `dst`, each address moving by its step after every unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Transfer {
    pub src: u32,
    pub dst: u32,
    pub size: u8,
    pub count: u32,
    pub src_step: i32,
    pub dst_step: i32,
}

/// A device shared with the caller, who reads its state after the run.
impl<D: Device> Device for std::rc::Rc<std::cell::RefCell<D>> {
    fn holds(&self, addr: u32) -> bool {
        self.borrow().holds(addr)
    }
    fn read(&mut self, addr: u32, size: u8, cycle: u64) -> u32 {
        self.borrow_mut().read(addr, size, cycle)
    }
    fn write(&mut self, addr: u32, size: u8, value: u32, cycle: u64) {
        self.borrow_mut().write(addr, size, value, cycle);
    }
    fn interrupt(&mut self, cycle: u64) -> Option<Irq> {
        self.borrow_mut().interrupt(cycle)
    }
    fn interrupt_until(&self, cycle: u64) -> u64 {
        self.borrow().interrupt_until(cycle)
    }
    fn next_event(&self, cycle: u64) -> Option<u64> {
        self.borrow().next_event(cycle)
    }
    fn take_transfer(&mut self) -> Option<Transfer> {
        self.borrow_mut().take_transfer()
    }
}

/// An interrupt request: the exception vector number and the priority level (1–15).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Irq {
    pub vector: u8,
    pub level: u8,
}

/// A memory access by the code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Access {
    /// The instruction that made it.
    pub pc: u32,
    pub addr: u32,
    pub size: u8,
    pub value: u32,
    /// When: the emulated clock (instructions run) as it was made.
    pub cycle: u64,
}

/// A call the code made.
#[derive(Debug, Clone, Serialize)]
pub struct Call {
    pub at: u32,
    pub target: u32,
    /// Calls deep (1: called by the routine itself).
    pub depth: u32,
    /// Not run: answered by a stub.
    pub stubbed: bool,
}

/// One executed instruction, with the registers it changed.
#[derive(Debug, Clone, Serialize)]
pub struct Step {
    pub at: u32,
    pub text: String,
    pub changed: String,
}

/// Why a run ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Stop {
    /// The routine returned.
    Returned,
    /// It reached an address the run was told to stop at.
    StopAddress {
        at: u32,
    },
    /// It ran the most steps allowed (a loop waiting on hardware, or simply long).
    StepLimit,
    /// An instruction the CPU does not have.
    Illegal {
        at: u32,
        op: u16,
    },
    /// A branch in a branch's delay slot.
    SlotIllegal {
        at: u32,
        op: u16,
    },
    /// A misaligned access.
    AddressError {
        at: u32,
        addr: u32,
    },
    /// Code to run outside the image.
    Fetch {
        at: u32,
    },
    Trap {
        at: u32,
        vector: u8,
    },
    Sleep {
        at: u32,
    },
    /// Asleep with nothing left to wake it.
    Idle {
        at: u32,
    },
}

enum Flow {
    Next,
    Jump(u32),
    /// Jump after the next instruction; with a stub's result for r0.
    Delayed(u32, Option<u32>),
}

const T: u32 = 1;
const S: u32 = 2;
const Q: u32 = 0x100;
const M: u32 = 0x200;
const SR_MASK: u32 = 0x3f3;
/// The SH-2A's SR adds CS (bit 13, set by a `clips` / `clipu` that saturated) and BO (bit 14,
/// register banks overflowed) [I: bit positions from the SH-2A manual as remembered, not
/// checked against a copy].
const CS: u32 = 0x2000;
const SR_MASK_2A: u32 = SR_MASK | CS | 0x4000;
/// FPSCR: double precision (PR) and pair transfers (SZ), both SH-2A only.
const FPSCR_PR: u32 = 1 << 19;
const FPSCR_SZ: u32 = 1 << 20;
/// The SH-2E's FPSCR keeps only the invalid-operation and divide-by-zero flag, enable and
/// cause bits (0x18C60); DN (bit 18) and RM = 01, round to zero, always read set [O: the
/// 11LS2E's register self-test (0x12F47C) writes 0, then all ones, and expects the two read
/// back to add to 0x98C62: 0x40001 + 0x58C61; holding all 32 bits failed it, a P0605].
const FPSCR_2E_WRITABLE: u32 = 0x0001_8c60;
const FPSCR_2E_FIXED: u32 = 0x0004_0001;
/// FPSCR's invalid-operation cause (bit 16) and flag (bit 6) bits.
const FPSCR_INVALID: u32 = 0x0001_0040;
/// FPSCR's divide-by-zero cause (bit 15) and flag (bit 5) bits.
const FPSCR_DIV_ZERO: u32 = 0x0000_8020;

/// A signalling NaN as the SH FPU tells them: the fraction's top bit set (a quiet NaN, such as
/// the 0x7FBFFFFF it produces, has it clear) [I: SH-4 manual convention; the 11LS2E's
/// self-test, 0x12F894, expects one invalid operation from the two NaNs 0xFFFFFFFF and
/// 0xFFBFFFFF].
fn signalling(bits: u32) -> bool {
    bits & 0x7f80_0000 == 0x7f80_0000 && bits & 0x0040_0000 != 0
}

/// The SH-2A's register banks: an interrupt whose level [`Banks::levels`] selects saves
/// R0–R14, GBR, MACH, MACL and PR (and the vector's table offset) to the next free bank;
/// `resbank` restores from the last one used. Which levels save is the interrupt
/// controller's setting (IBCR / IBNR on the chip): a chip model sets [`Banks::levels`].
/// When every bank is in use the registers go to the stack instead (BO set in SR) and
/// `resbank` takes them back from there.
///
/// [I]: the entry order (R0–R14 = 0–14, GBR 15, MACH 16, MACL 17, PR 18, VTO 19), the
/// LDBANK / STBANK address form (bank number in bits 11–7, entry in bits 6–2) and the stack
/// order on overflow are the SH-2A manual's as remembered, not checked against a copy.
#[derive(Debug, Clone)]
pub struct Banks {
    /// Bit `l` set: an interrupt of level `l` saves to a bank.
    pub levels: u16,
    /// Banks in use (IBNR.BN).
    pub used: usize,
    pub saved: Vec<[u32; BANK_ENTRIES]>,
}

/// Registers per bank: R0–R14, GBR, MACH, MACL, PR, VTO.
const BANK_ENTRIES: usize = 20;
/// Banks on the SH-2A [I].
const BANKS: usize = 15;

impl Default for Banks {
    fn default() -> Banks {
        Banks { levels: 0, used: 0, saved: vec![[0; BANK_ENTRIES]; BANKS] }
    }
}

/// The CPU, its memory and what the run did.
#[derive(Clone)]
pub struct Machine {
    rom: Image,
    pub r: [u32; 16],
    pub pc: u32,
    pub pr: u32,
    pub sr: u32,
    pub gbr: u32,
    pub vbr: u32,
    pub mach: u32,
    pub macl: u32,
    /// Floating-point registers, as bits.
    pub fr: [u32; 16],
    pub fpul: u32,
    pub fpscr: u32,
    /// The instructions it runs: the SH-2E's (default) or the SH-2A's.
    pub cpu: Cpu,
    /// The SH-2A's jump table base (`jsr/n @@(disp,tbr)`).
    pub tbr: u32,
    /// The SH-2A's register banks.
    pub banks: Banks,
    /// Memory outside the image, the on-chip area ([`sh::ONCHIP_BASE`] up) held flat.
    mem: Memory,
    devices: Devices,
    /// Run as the chip does after reset: `trapa`, interrupts and `sleep` processed through the
    /// vector table (else they end the run, as for a single routine).
    pub exceptions: bool,
    sleeping: bool,
    /// The devices' highest interrupt request when last asked, and the cycle to ask again
    /// (0: at once). Asking every instruction was most of the time an instruction took.
    irq: Option<Irq>,
    irq_until: u64,
    /// A device was written since [`Machine::run_to`] began.
    wrote_device: bool,
    /// Which 256-byte pages of the image and of the flat area no device holds, learnt on first
    /// use: their reads and writes skip asking the devices.
    plain: Plain,
    /// Interrupts and traps taken: vector → count.
    pub taken: BTreeMap<u8, u64>,
    /// Addresses whose every write is kept in [`Machine::watched`], however long the run.
    pub watch: BTreeSet<u32>,
    pub watched: Vec<Access>,
    /// With [`Machine::watch_reads`], the reads of watched addresses.
    pub watched_reads: Vec<Access>,
    /// Reads made by instructions in this span of code (first, last address) are kept in
    /// [`Machine::span_reads`]: what a loop polls.
    pub read_span: Option<(u32, u32)>,
    pub span_reads: Vec<Access>,
    /// The last [`Machine::history_len`] instructions run, oldest first.
    pub history: std::collections::VecDeque<u32>,
    pub history_len: usize,
    /// A sleeping CPU skips ahead no further than this cycle (something outside the devices,
    /// such as the board's engine, acts then).
    pub wake_by: u64,
    /// Also keep reads of watched addresses (memory and device registers) in
    /// [`Machine::watched_reads`].
    pub watch_reads: bool,
    /// While set, every RAM read as (instruction, address, bytes): which code reads which
    /// memory (devices and the image aside).
    pub read_log: Option<HashSet<(u32, u32, u8)>>,
    /// While set, every write as (instruction, address).
    pub write_log: Option<HashSet<(u32, u32)>>,
    /// Instructions run (the emulated clock, one per instruction).
    pub cycle: u64,
    /// What unset memory reads as.
    pub fill: u8,
    /// Called addresses answered at once with r0 = the value, without running them.
    pub stubs: BTreeMap<u32, u32>,
    /// Addresses that end the run when reached.
    pub stop_at: BTreeSet<u32>,
    /// How many executed instructions to keep in [`Machine::trace`].
    pub trace_limit: usize,
    pub writes: Vec<Access>,
    /// Reads of memory nothing set: the values the routine depends on.
    pub inputs: Vec<Access>,
    /// Writes to the image's own range (flash), which change nothing.
    pub rom_writes: Vec<Access>,
    pub calls: Vec<Call>,
    pub trace: Vec<Step>,
    seen_inputs: HashSet<u32>,
    sp0: u32,
    depth: u32,
    delayed: Option<(u32, Option<u32>)>,
}

/// A machine's devices. Copying a machine ([`Machine::clone`]) copies its processor and
/// memory, not its devices: their owners hold them too (through `Rc`), so the owner copies
/// each and adds the copies to the machine's copy ([`crate::sh::sh7058::board::Sim::fork`]).
#[derive(Default)]
struct Devices(Vec<Box<dyn Device>>);

impl Clone for Devices {
    fn clone(&self) -> Devices {
        Devices(Vec::new())
    }
}

impl std::ops::Deref for Devices {
    type Target = Vec<Box<dyn Device>>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for Devices {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

/// Pages no device holds, by page: 0 not known yet, 1 none, 2 a device holds some of it.
#[derive(Clone)]
struct Plain {
    rom: Vec<u8>,
    flat: Vec<u8>,
}

const PAGE: u32 = 256;

impl Plain {
    fn new(rom: usize, flat: usize) -> Plain {
        Plain { rom: vec![0; rom.div_ceil(PAGE as usize)], flat: vec![0; flat.div_ceil(PAGE as usize)] }
    }
}

const MAX_RECORDS: usize = 20_000;
/// Most writes of watched addresses kept: watching is asked for, and long runs need it.
const MAX_WATCHED: usize = 1_000_000;
const ONCHIP: u32 = sh::ONCHIP_BASE;
const ONCHIP_LEN: usize = (u32::MAX - ONCHIP) as usize + 1;

fn sx8(v: u32) -> u32 {
    v as u8 as i8 as i32 as u32
}

fn sx16(v: u32) -> u32 {
    v as u16 as i16 as i32 as u32
}

/// Single precision as the SH-2E produces it: rounded toward zero, denormals flushed.
fn rz(x: f64) -> u32 {
    if x.is_nan() {
        return 0x7fbf_ffff;
    }
    let mut y = x as f32;
    if y.is_infinite() && x.is_finite() {
        y = f32::MAX.copysign(x as f32);
    } else if y.is_finite() && f64::from(y).abs() > x.abs() {
        y = f32::from_bits(y.to_bits() - 1);
    }
    if y != 0.0 && y.abs() < f32::MIN_POSITIVE {
        y = 0.0f32.copysign(y);
    }
    y.to_bits()
}

fn fin(bits: u32) -> f64 {
    let v = f32::from_bits(bits);
    if v.is_subnormal() { 0.0f64.copysign(f64::from(v)) } else { f64::from(v) }
}

impl Machine {
    /// A machine holding `image` (copied: patches made to it never reach the file). The stack
    /// pointer starts where the image's reset vector puts it, when that is outside the image.
    pub fn new(image: &Image) -> Machine {
        let sp = image.u32(image.base + 4).filter(|&v| !image.holds(u64::from(v)) && v != 0).unwrap_or(0xffff_bff0);
        let mut r = [0; 16];
        r[15] = sp;
        Machine {
            rom: image.clone(),
            r,
            pc: 0,
            pr: RETURN,
            sr: 0xf0,
            gbr: 0,
            vbr: 0,
            mach: 0,
            macl: 0,
            fr: [0; 16],
            fpul: 0,
            fpscr: 0x0004_0001,
            cpu: Cpu::Sh2e,
            tbr: 0,
            banks: Banks::default(),
            mem: Memory::new(ONCHIP, ONCHIP_LEN),
            devices: Devices::default(),
            exceptions: false,
            sleeping: false,
            irq: None,
            irq_until: 0,
            wrote_device: false,
            plain: Plain::new(image.bytes.len(), ONCHIP_LEN),
            taken: BTreeMap::new(),
            watch: BTreeSet::new(),
            watched: Vec::new(),
            watched_reads: Vec::new(),
            read_span: None,
            span_reads: Vec::new(),
            history: Default::default(),
            history_len: 0,
            wake_by: u64::MAX,
            watch_reads: false,
            read_log: None,
            write_log: None,
            cycle: 0,
            fill: 0,
            stubs: BTreeMap::new(),
            stop_at: BTreeSet::new(),
            trace_limit: 0,
            writes: Vec::new(),
            inputs: Vec::new(),
            rom_writes: Vec::new(),
            calls: Vec::new(),
            trace: Vec::new(),
            seen_inputs: HashSet::new(),
            sp0: sp,
            depth: 0,
            delayed: None,
        }
    }

    pub fn add_device(&mut self, d: Box<dyn Device>) {
        self.irq_until = 0;
        self.plain = Plain::new(self.rom.bytes.len(), self.mem.flat_len());
        self.devices.push(d);
    }

    /// Start as the chip does at power-on: PC and the stack pointer from the vector table,
    /// interrupts masked, exceptions processed.
    pub fn reset(&mut self) {
        let b = self.rom.base;
        self.pc = self.rom.u32(b).unwrap_or(0);
        self.r[15] = self.rom.u32(b + 4).unwrap_or(0xffff_bff0);
        self.sp0 = self.r[15];
        self.vbr = 0;
        self.sr = 0xf0;
        self.exceptions = true;
        self.sleeping = false;
        self.delayed = None;
        self.depth = 0;
    }

    /// Take exception `vector`: SR and the return address pushed, the handler from the table.
    fn exception(&mut self, pc: u32, ret: u32, vector: u8) -> Result<u32, Stop> {
        self.push(pc, 15, self.sr)?;
        self.push(pc, 15, ret)?;
        *self.taken.entry(vector).or_default() += 1;
        self.read(pc, self.vbr.wrapping_add(4 * u32::from(vector)), 4)
    }

    /// Accept the highest interrupt requested above the current mask, between instructions.
    fn accept_interrupt(&mut self) -> Result<bool, Stop> {
        let cycle = self.cycle;
        if cycle >= self.irq_until {
            self.irq = self.devices.iter_mut().filter_map(|d| d.interrupt(cycle)).max_by_key(|i| i.level);
            self.irq_until = self.devices.iter().map(|d| d.interrupt_until(cycle)).min().unwrap_or(u64::MAX);
        }
        let Some(irq) = self.irq.filter(|i| u32::from(i.level) > (self.sr >> 4) & 0xf) else { return Ok(false) };
        let pc = self.pc;
        if self.cpu == Cpu::Sh2a && self.banks.levels >> irq.level & 1 == 1 {
            self.bank_save(pc, irq.vector)?;
        }
        let to = self.exception(pc, pc, irq.vector)?;
        self.sr = (self.sr & !0xf0) | (u32::from(irq.level) << 4);
        self.pc = to;
        self.sleeping = false;
        Ok(true)
    }

    /// The registers an interrupt saves on the SH-2A: R0–R14, GBR, MACH, MACL, PR, VTO.
    fn bank_regs(&self, vector: u8) -> [u32; BANK_ENTRIES] {
        let mut e = [0; BANK_ENTRIES];
        e[..15].copy_from_slice(&self.r[..15]);
        e[15] = self.gbr;
        e[16] = self.mach;
        e[17] = self.macl;
        e[18] = self.pr;
        e[19] = 4 * u32::from(vector);
        e
    }

    fn bank_load(&mut self, e: &[u32; BANK_ENTRIES]) {
        self.r[..15].copy_from_slice(&e[..15]);
        self.gbr = e[15];
        self.mach = e[16];
        self.macl = e[17];
        self.pr = e[18];
    }

    /// Save to the next free bank, or (all in use) to the stack, BO set.
    fn bank_save(&mut self, pc: u32, vector: u8) -> Result<(), Stop> {
        let e = self.bank_regs(vector);
        if self.banks.used < self.banks.saved.len() {
            let k = self.banks.used;
            self.banks.saved[k] = e;
            self.banks.used += 1;
        } else {
            self.sr |= 0x4000;
            // PR, GBR, MACH, MACL, then R14 down to R0 (R0 at the lowest address) [I].
            for v in [e[18], e[15], e[16], e[17]].into_iter().chain(e[..15].iter().rev().copied()) {
                self.push(pc, 15, v)?;
            }
        }
        Ok(())
    }

    /// `resbank`: the last bank used back into the registers, or the stack's copy when no bank
    /// is in use.
    fn bank_restore(&mut self, pc: u32) -> Result<(), Stop> {
        if self.banks.used > 0 {
            self.banks.used -= 1;
            let e = self.banks.saved[self.banks.used];
            self.bank_load(&e);
        } else {
            let mut e = [0; BANK_ENTRIES];
            for slot in e.iter_mut().take(15) {
                *slot = self.pop(pc, 15)?;
            }
            e[17] = self.pop(pc, 15)?;
            e[16] = self.pop(pc, 15)?;
            e[15] = self.pop(pc, 15)?;
            e[18] = self.pop(pc, 15)?;
            self.bank_load(&e);
        }
        Ok(())
    }

    /// The bank entry an LDBANK / STBANK address names: bank number in bits 11–7, entry in
    /// bits 6–2 [I].
    fn bank_entry(&self, pc: u32, a: u32) -> Result<(usize, usize), Stop> {
        let (b, e) = (((a >> 7) & 0x1f) as usize, ((a >> 2) & 0x1f) as usize);
        if b < self.banks.saved.len() && e < BANK_ENTRIES { Ok((b, e)) } else { Err(Stop::AddressError { at: pc, addr: a }) }
    }

    /// An arithmetic result from the registers `of`, rounded as the SH-2E rounds, with
    /// FPSCR's invalid-operation bits set when it is one: a signalling NaN among them, or a
    /// NaN made from numbers (∞ − ∞, 0 × ∞, 0 / 0, the root of a negative) [O: the 11LS2E's
    /// self-test, 0x12F894, expects them after −∞ × 0 and not after 1 × ±∞ or 1 × 0].
    fn arith(&mut self, of: &[usize], x: f64) -> u32 {
        let any_nan = of.iter().any(|&i| self.f(i).is_nan());
        if of.iter().any(|&i| signalling(self.fr[i])) || (x.is_nan() && !any_nan) {
            self.fpscr |= FPSCR_INVALID;
        }
        rz(x)
    }

    /// FPSCR's invalid-operation bits for a comparison: a signalling NaN, or for `fcmp/gt`
    /// (ordered) any NaN [I: IEEE 754].
    fn compare(&mut self, n: usize, m: usize, ordered: bool) {
        let (a, b) = (self.fr[n], self.fr[m]);
        if signalling(a) || signalling(b) || (ordered && (self.f(n).is_nan() || self.f(m).is_nan())) {
            self.fpscr |= FPSCR_INVALID;
        }
    }

    /// What FPSCR holds after a write of `v`: all of it on the SH-2A, the SH-2E's few bits.
    fn fpscr_from(&self, v: u32) -> u32 {
        if self.cpu == Cpu::Sh2a { v } else { v & FPSCR_2E_WRITABLE | FPSCR_2E_FIXED }
    }

    fn sr_mask(&self) -> u32 {
        if self.cpu == Cpu::Sh2a { SR_MASK_2A } else { SR_MASK }
    }

    /// Set memory before a run: RAM, or the image copy itself (a patch) inside its range.
    pub fn set_memory(&mut self, addr: u32, bytes: &[u8]) {
        for (i, &b) in bytes.iter().enumerate() {
            let a = addr.wrapping_add(i as u32);
            if self.rom.holds(u64::from(a)) {
                let k = (u64::from(a) - self.rom.base) as usize;
                self.rom.bytes[k] = b;
            } else {
                self.mem.set(a, b);
            }
        }
    }

    /// Let go of the holds on the RAM byte at `addr` (`pin_byte`).
    pub fn unpin_byte(&mut self, addr: u32) {
        self.mem.unpin(addr);
    }

    /// Hold `mask`'s bits of the RAM byte at `addr` at `value` for the whole run: every write
    /// keeps them, so the code always reads them so. For putting the emulated ECU into a state
    /// its own logic would otherwise leave elsewhere (the immobilizer satisfied, say); it
    /// changes only this run's RAM, never the image.
    pub fn pin_byte(&mut self, addr: u32, mask: u8, value: u8) {
        self.mem.pin(addr, mask, value);
    }

    /// Let the stores of the instruction at `pc` pass the holds: code that must see memory
    /// behave as memory, such as a RAM self-test writing a pattern and reading it back (it
    /// restores what was there, the held bits included, itself).
    pub fn unpinned_at(&mut self, pc: u32) {
        self.mem.unpin_at(pc);
    }

    /// Hold the CPU where it is until an interrupt (as `sleep` does): for hardware that keeps
    /// it busy, the chip's own flash routines say. An interrupt returns here.
    pub fn wait_for_interrupt(&mut self) {
        self.sleeping = true;
    }

    /// Let a CPU held by [`Machine::wait_for_interrupt`] run on.
    pub fn wake(&mut self) {
        self.sleeping = false;
    }

    /// Whether the CPU is asleep, waiting for an interrupt.
    pub fn asleep(&self) -> bool {
        self.sleeping
    }

    /// The image as it now stands (its flash, as the code has reprogrammed it).
    pub fn image(&self) -> &Image {
        &self.rom
    }

    /// Memory as the code would read it, without recording the read. `None` where unset.
    pub fn peek(&self, addr: u32, size: u8) -> Option<u32> {
        let mut v = 0u32;
        for i in 0..u32::from(size) {
            let a = addr.wrapping_add(i);
            let b = if self.rom.holds(u64::from(a)) { self.rom.u8(u64::from(a))? } else { self.mem.byte(a)? };
            v = (v << 8) | u32::from(b);
        }
        Some(v)
    }

    /// Get ready to run the routine at `start` as if called: it returns to [`RETURN`].
    pub fn call(&mut self, start: u32) {
        self.pc = start;
        self.pr = RETURN;
        self.sp0 = self.r[15];
        self.depth = 0;
        self.delayed = None;
    }

    /// Run until the routine returns, stops, or `max_steps` instructions have run.
    pub fn run(&mut self, max_steps: u64) -> Stop {
        self.irq_until = 0;
        for k in 0..max_steps {
            if k > 0 && self.delayed.is_none() && self.stop_at.contains(&self.pc) {
                return Stop::StopAddress { at: self.pc };
            }
            if let Err(s) = self.step_on() {
                return s;
            }
            if self.pc == RETURN {
                return Stop::Returned;
            }
        }
        Stop::StepLimit
    }

    /// Whether the next instruction is a [`Machine::stop_at`] address (not in a delay slot).
    pub fn at_stop(&self) -> bool {
        !self.stop_at.is_empty() && self.delayed.is_none() && self.stop_at.contains(&self.pc)
    }

    /// Run at least one instruction, then on until cycle `until`, stopping early before a
    /// [`Machine::stop_at`] address or after a write to a device (its owner may have to act on
    /// it). Nothing but the code may change the devices meanwhile.
    pub fn run_to(&mut self, until: u64) -> Result<(), Stop> {
        self.irq_until = 0;
        self.wrote_device = false;
        loop {
            self.step_on()?;
            if self.cycle >= until || self.wrote_device || self.at_stop() {
                return Ok(());
            }
        }
    }

    /// Run one instruction.
    pub fn step(&mut self) -> Result<(), Stop> {
        // Its devices may have changed since the last step.
        self.irq_until = 0;
        self.step_on()
    }

    fn step_on(&mut self) -> Result<(), Stop> {
        if self.exceptions && self.delayed.is_none() && self.accept_interrupt()? {
            self.cycle += 1;
            return Ok(());
        }
        if self.sleeping {
            // Nothing runs until an interrupt: skip to the next thing a device does.
            let now = self.cycle;
            let next = self.devices.iter().filter_map(|d| d.next_event(now)).min();
            match next.into_iter().chain((self.wake_by != u64::MAX).then_some(self.wake_by)).min() {
                Some(t) if t > now => self.cycle = t,
                Some(_) => self.cycle += 1,
                None => return Err(Stop::Idle { at: self.pc }),
            }
            return Ok(());
        }
        let pc = self.pc;
        if self.history_len > 0 {
            if self.history.len() == self.history_len {
                self.history.pop_front();
            }
            self.history.push_back(pc);
        }
        if !pc.is_multiple_of(2) {
            return Err(Stop::AddressError { at: pc, addr: pc });
        }
        // Code runs from the image, or from RAM the code has written (the chip allows both).
        let op = match self.rom.u16(u64::from(pc)) {
            Some(op) => op,
            None => match (self.mem.byte(pc), self.mem.byte(pc.wrapping_add(1))) {
                (Some(h), Some(l)) if self.exceptions => u16::from(h) << 8 | u16::from(l),
                _ => return Err(Stop::Fetch { at: pc }),
            },
        };
        // Built only while tracing: `then_some` would copy the registers on every instruction
        // (measured: about a third of a bare instruction's time).
        let before = if self.trace.len() < self.trace_limit { Some((self.r, self.sr & T, self.macl, self.fr, self.fpul)) } else { None };
        let pending = self.delayed.take();
        let mut size = 2;
        let flow = if self.cpu == Cpu::Sh2a {
            let long = sh::sh2a_is_32bit(op);
            // 32-bit and no-delay-slot instructions may not sit in a delay slot.
            if pending.is_some() && (long || matches!(op & 0xf0ff, 0x006b | 0x007b | 0x404b) || op >> 8 == 0x83) {
                return Err(Stop::SlotIllegal { at: pc, op });
            }
            let lo = if long {
                size = 4;
                let a = pc.wrapping_add(2);
                match self.rom.u16(u64::from(a)) {
                    Some(v) => v,
                    None => match (self.mem.byte(a), self.mem.byte(a.wrapping_add(1))) {
                        (Some(h), Some(l)) if self.exceptions => u16::from(h) << 8 | u16::from(l),
                        _ => return Err(Stop::Fetch { at: a }),
                    },
                }
            } else {
                0
            };
            match self.exec_sh2a(op, lo, pc)? {
                Some(f) => f,
                None => self.exec(op, pc)?,
            }
        } else {
            self.exec(op, pc)?
        };
        self.cycle += 1;
        if let Some((r, t, macl, fr, fpul)) = before {
            let mut changed = Vec::new();
            for (i, (now, was)) in self.r.iter().zip(r).enumerate() {
                if *now != was {
                    changed.push(format!("r{i}={now:#x}"));
                }
            }
            if self.sr & T != t {
                changed.push(format!("T={}", self.sr & T));
            }
            if self.macl != macl {
                changed.push(format!("macl={:#x}", self.macl));
            }
            for (i, (now, was)) in self.fr.iter().zip(fr).enumerate() {
                if *now != was {
                    changed.push(format!("fr{i}={}", f32::from_bits(*now)));
                }
            }
            if self.fpul != fpul {
                changed.push(format!("fpul={:#x}", self.fpul));
            }
            let text = sh::decode_as(&self.rom, u64::from(pc), self.cpu).map_or_else(|| format!(".word {op:#06x}"), |i| i.text);
            self.trace.push(Step { at: pc, text, changed: changed.join(" ") });
        }
        match pending {
            Some((target, stub)) => {
                if !matches!(flow, Flow::Next) {
                    return Err(Stop::SlotIllegal { at: pc, op });
                }
                self.pc = target;
                if let Some(v) = stub {
                    self.r[0] = v;
                }
            }
            None => match flow {
                Flow::Next => self.pc = pc.wrapping_add(size),
                Flow::Jump(t) => self.pc = t,
                Flow::Delayed(t, stub) => {
                    self.delayed = Some((t, stub));
                    self.pc = pc.wrapping_add(2);
                }
            },
        }
        Ok(())
    }

    // ------------------------------------------------------------ memory

    /// Whether no device holds any of the `size` bytes at `addr`: they are in one page of the
    /// image or of the flat area, and no device holds any of that page.
    fn plain(&mut self, addr: u32, size: u8) -> bool {
        let (rom, offset) = if self.rom.holds(u64::from(addr)) {
            (true, (u64::from(addr) - self.rom.base) as usize)
        } else {
            match self.mem.flat_index(addr) {
                Some(k) => (false, k),
                None => return false,
            }
        };
        let (k, within) = (offset / PAGE as usize, (offset % PAGE as usize) as u32);
        if within + u32::from(size) > PAGE {
            return false;
        }
        let known = if rom { self.plain.rom[k] } else { self.plain.flat[k] };
        if known != 0 {
            return known == 1;
        }
        let start = addr - within;
        let none = (0..PAGE).all(|i| !self.devices.iter().any(|d| d.holds(start.wrapping_add(i))));
        let v = if none { 1 } else { 2 };
        if rom {
            self.plain.rom[k] = v
        } else {
            self.plain.flat[k] = v
        }
        none
    }

    fn read(&mut self, pc: u32, addr: u32, size: u8) -> Result<u32, Stop> {
        if !addr.is_multiple_of(u32::from(size)) {
            return Err(Stop::AddressError { at: pc, addr });
        }
        if !self.plain(addr, size)
            && let Some(d) = self.devices.iter_mut().find(|d| d.holds(addr))
        {
            let v = d.read(addr, size, self.cycle);
            self.irq_until = 0;
            self.note_read(pc, addr, size, v);
            return Ok(v);
        }
        if self.rom.holds(u64::from(addr)) {
            let a = u64::from(addr);
            let v = match size {
                1 => self.rom.u8(a).map(u32::from),
                2 => self.rom.u16(a).map(u32::from),
                4 => self.rom.u32(a),
                _ => None,
            };
            return v.or_else(|| self.peek(addr, size)).ok_or(Stop::AddressError { at: pc, addr });
        }
        let mut v = 0u32;
        let mut unset = false;
        if let Some(x) = self.mem.flat_value(addr, size) {
            v = x;
        } else {
            for i in 0..u32::from(size) {
                let b = match self.mem.byte(addr.wrapping_add(i)) {
                    Some(b) => b,
                    None => {
                        unset = true;
                        self.fill
                    }
                };
                v = (v << 8) | u32::from(b);
            }
        }
        if unset && self.seen_inputs.insert(addr) && self.inputs.len() < MAX_RECORDS {
            self.inputs.push(Access { pc, addr, size, value: v, cycle: self.cycle });
        }
        self.note_read(pc, addr, size, v);
        if let Some(log) = &mut self.read_log {
            log.insert((pc, addr, size));
        }
        Ok(v)
    }

    /// Keep a read where watching or a read span asks for it.
    fn note_read(&mut self, pc: u32, addr: u32, size: u8, value: u32) {
        if self.watch_reads && self.watched_reads.len() < MAX_WATCHED && (addr..addr.wrapping_add(u32::from(size))).any(|x| self.watch.contains(&x)) {
            self.watched_reads.push(Access { pc, addr, size, value, cycle: self.cycle });
        }
        if let Some((lo, hi)) = self.read_span
            && (lo..=hi).contains(&pc)
            && self.span_reads.len() < MAX_RECORDS
        {
            self.span_reads.push(Access { pc, addr, size, value, cycle: self.cycle });
        }
    }

    fn write(&mut self, pc: u32, addr: u32, size: u8, value: u32) -> Result<(), Stop> {
        if !addr.is_multiple_of(u32::from(size)) {
            return Err(Stop::AddressError { at: pc, addr });
        }
        if let Some(log) = &mut self.write_log {
            log.insert((pc, addr));
        }
        let value = if size == 4 { value } else { value & ((1u32 << (8 * size)) - 1) };
        let a = Access { pc, addr, size, value, cycle: self.cycle };
        if !self.watch.is_empty() && (addr..addr + u32::from(size)).any(|x| self.watch.contains(&x)) && self.watched.len() < MAX_WATCHED {
            self.watched.push(a.clone());
        }
        if !self.plain(addr, size)
            && let Some(d) = self.devices.iter_mut().find(|d| d.holds(addr))
        {
            d.write(addr, size, value, self.cycle);
            let mut started = Vec::new();
            while let Some(t) = d.take_transfer() {
                started.push(t);
            }
            self.irq_until = 0;
            self.wrote_device = true;
            for t in started {
                self.transfer(pc, t)?;
            }
            return Ok(());
        }
        if self.rom.holds(u64::from(addr)) {
            if self.rom_writes.len() < MAX_RECORDS {
                self.rom_writes.push(a);
            }
            return Ok(());
        }
        for i in 0..u32::from(size) {
            self.mem.store(pc, addr.wrapping_add(i), (value >> (8 * (u32::from(size) - 1 - i))) as u8);
        }
        // The routine's own stack frame is bookkeeping, not a result.
        let own_stack = addr >= self.r[15].min(self.sp0) && addr < self.sp0;
        if !own_stack && self.writes.len() < MAX_RECORDS {
            self.writes.push(a);
        }
        Ok(())
    }

    /// Carry out a device's transfer on the bus, all at once (no cycles counted), as the
    /// instruction at `pc` that started it.
    fn transfer(&mut self, pc: u32, t: Transfer) -> Result<(), Stop> {
        let (mut src, mut dst) = (t.src, t.dst);
        for _ in 0..t.count {
            let v = self.read(pc, src, t.size)?;
            self.write(pc, dst, t.size, v)?;
            src = src.wrapping_add_signed(t.src_step);
            dst = dst.wrapping_add_signed(t.dst_step);
        }
        Ok(())
    }

    /// Final values of the memory the run wrote outside its stack: address → (size, value).
    pub fn written(&self) -> BTreeMap<u32, (u8, u32)> {
        let mut out = BTreeMap::new();
        for w in &self.writes {
            out.insert(w.addr, (w.size, w.value));
        }
        out
    }

    // ------------------------------------------------------------ instructions

    fn t(&self) -> u32 {
        self.sr & T
    }

    fn set_t(&mut self, b: bool) {
        self.sr = (self.sr & !T) | u32::from(b);
    }

    fn enter(&mut self, pc: u32, target: u32) -> Flow {
        self.pr = pc.wrapping_add(4);
        let stub = self.stubs.get(&target).copied();
        if self.calls.len() < MAX_RECORDS {
            self.calls.push(Call { at: pc, target, depth: self.depth + 1, stubbed: stub.is_some() });
        }
        match stub {
            Some(v) => Flow::Delayed(pc.wrapping_add(4), Some(v)),
            None => {
                self.depth += 1;
                Flow::Delayed(target, None)
            }
        }
    }

    fn push(&mut self, pc: u32, n: usize, v: u32) -> Result<(), Stop> {
        let a = self.r[n].wrapping_sub(4);
        self.r[n] = a;
        self.write(pc, a, 4, v)
    }

    fn pop(&mut self, pc: u32, n: usize) -> Result<u32, Stop> {
        let v = self.read(pc, self.r[n], 4)?;
        self.r[n] = self.r[n].wrapping_add(4);
        Ok(v)
    }

    fn div1(&mut self, n: usize, m: usize) {
        let old_q = self.sr & Q != 0;
        let mut q = self.r[n] >> 31 != 0;
        let mflag = self.sr & M != 0;
        let d = self.r[m];
        self.r[n] = (self.r[n] << 1) | self.t();
        let tmp0 = self.r[n];
        let sub = old_q == mflag;
        self.r[n] = if sub { tmp0.wrapping_sub(d) } else { tmp0.wrapping_add(d) };
        let tmp1 = if sub { self.r[n] > tmp0 } else { self.r[n] < tmp0 };
        // Q follows the carry or borrow, inverted by the old Q and M as the manual tabulates.
        q = q ^ tmp1 ^ mflag;
        self.sr = (self.sr & !Q) | if q { Q } else { 0 };
        self.set_t(q == mflag);
    }

    fn mac(&self) -> i64 {
        ((u64::from(self.mach) << 32) | u64::from(self.macl)) as i64
    }

    fn set_mac(&mut self, v: i64) {
        self.mach = ((v as u64) >> 32) as u32;
        self.macl = v as u32;
    }

    fn f(&self, i: usize) -> f64 {
        fin(self.fr[i])
    }

    // Inlined into `step`: returned through memory, its result cost more than most
    // instructions take (measured).
    #[inline(always)]
    fn exec(&mut self, op: u16, pc: u32) -> Result<Flow, Stop> {
        let n = usize::from((op >> 8) & 15);
        let m = usize::from((op >> 4) & 15);
        let d4 = u32::from(op & 15);
        let d8 = u32::from(op & 0xff);
        let disp8 = sx8(d8);
        let d12 = {
            let d = u32::from(op & 0xfff);
            if d > 2047 { d | 0xffff_f000 } else { d }
        };
        let pc4 = pc.wrapping_add(4);
        let illegal = Err(Stop::Illegal { at: pc, op });
        let r = self.r;
        match op >> 12 {
            0x0 => match op & 0xf {
                0x2 => match m {
                    0 => self.r[n] = self.sr,
                    1 => self.r[n] = self.gbr,
                    2 => self.r[n] = self.vbr,
                    _ => return illegal,
                },
                0x3 => match m {
                    0 => return Ok(self.enter(pc, pc4.wrapping_add(r[n]))),
                    2 => return Ok(Flow::Delayed(pc4.wrapping_add(r[n]), None)),
                    _ => return illegal,
                },
                0x4 => self.write(pc, r[0].wrapping_add(r[n]), 1, r[m])?,
                0x5 => self.write(pc, r[0].wrapping_add(r[n]), 2, r[m])?,
                0x6 => self.write(pc, r[0].wrapping_add(r[n]), 4, r[m])?,
                0x7 => self.macl = r[n].wrapping_mul(r[m]),
                0x8 => match op {
                    0x0008 => self.set_t(false),
                    0x0018 => self.set_t(true),
                    0x0028 => {
                        self.mach = 0;
                        self.macl = 0;
                    }
                    _ => return illegal,
                },
                0x9 => match op & 0xff {
                    0x09 if n == 0 => {}
                    0x19 if n == 0 => self.sr &= !(M | Q | T),
                    0x29 => self.r[n] = self.t(),
                    _ => return illegal,
                },
                0xa => match m {
                    0 => self.r[n] = self.mach,
                    1 => self.r[n] = self.macl,
                    2 => self.r[n] = self.pr,
                    5 => self.r[n] = self.fpul,
                    6 => self.r[n] = self.fpscr,
                    _ => return illegal,
                },
                0xb => match op {
                    0x000b => {
                        self.depth = self.depth.saturating_sub(1);
                        return Ok(Flow::Delayed(self.pr, None));
                    }
                    0x001b if self.exceptions => {
                        self.sleeping = true;
                        return Ok(Flow::Next);
                    }
                    0x001b => return Err(Stop::Sleep { at: pc }),
                    0x002b => {
                        let to = self.read(pc, r[15], 4)?;
                        let sr = self.read(pc, r[15].wrapping_add(4), 4)?;
                        self.r[15] = r[15].wrapping_add(8);
                        self.sr = sr & self.sr_mask();
                        return Ok(Flow::Delayed(to, None));
                    }
                    _ => return illegal,
                },
                0xc => self.r[n] = sx8(self.read(pc, r[0].wrapping_add(r[m]), 1)?),
                0xd => self.r[n] = sx16(self.read(pc, r[0].wrapping_add(r[m]), 2)?),
                0xe => self.r[n] = self.read(pc, r[0].wrapping_add(r[m]), 4)?,
                0xf => {
                    // mac.l @Rm+,@Rn+
                    let a = self.read(pc, self.r[n], 4)? as i32 as i64;
                    self.r[n] = self.r[n].wrapping_add(4);
                    let b = self.read(pc, self.r[m], 4)? as i32 as i64;
                    self.r[m] = self.r[m].wrapping_add(4);
                    let mut v = self.mac().wrapping_add(a.wrapping_mul(b));
                    if self.sr & S != 0 {
                        v = v.clamp(-(1i64 << 47), (1i64 << 47) - 1);
                    }
                    self.set_mac(v);
                }
                _ => return illegal,
            },
            0x1 => self.write(pc, r[n].wrapping_add(d4 * 4), 4, r[m])?,
            0x2 => match op & 0xf {
                0x0 => self.write(pc, r[n], 1, r[m])?,
                0x1 => self.write(pc, r[n], 2, r[m])?,
                0x2 => self.write(pc, r[n], 4, r[m])?,
                k @ 0x4..=0x6 => {
                    let size = [1u8, 2, 4][usize::from(k - 4)];
                    // The value before the decrement is stored, also when Rm is Rn (a routine
                    // saving the stack pointer with mov.l r15,@-r15 restores it unchanged).
                    let a = r[n].wrapping_sub(u32::from(size));
                    self.r[n] = a;
                    self.write(pc, a, size, r[m])?;
                }
                0x7 => {
                    let q = r[n] >> 31 != 0;
                    let mm = r[m] >> 31 != 0;
                    self.sr = (self.sr & !(Q | M)) | if q { Q } else { 0 } | if mm { M } else { 0 };
                    self.set_t(q != mm);
                }
                0x8 => self.set_t(r[n] & r[m] == 0),
                0x9 => self.r[n] &= r[m],
                0xa => self.r[n] ^= r[m],
                0xb => self.r[n] |= r[m],
                0xc => {
                    let x = r[n] ^ r[m];
                    self.set_t(x.to_be_bytes().contains(&0));
                }
                0xd => self.r[n] = (r[m] << 16) | (r[n] >> 16),
                0xe => self.macl = (r[n] & 0xffff) * (r[m] & 0xffff),
                0xf => self.macl = (i32::from(r[n] as i16) * i32::from(r[m] as i16)) as u32,
                _ => return illegal,
            },
            0x3 => match op & 0xf {
                0x0 => self.set_t(r[n] == r[m]),
                0x2 => self.set_t(r[n] >= r[m]),
                0x3 => self.set_t(r[n] as i32 >= r[m] as i32),
                0x4 => self.div1(n, m),
                0x5 => self.set_mac((u64::from(r[n]) * u64::from(r[m])) as i64),
                0x6 => self.set_t(r[n] > r[m]),
                0x7 => self.set_t(r[n] as i32 > r[m] as i32),
                0x8 => self.r[n] = r[n].wrapping_sub(r[m]),
                0xa => {
                    let tmp1 = r[n].wrapping_sub(r[m]);
                    let v = tmp1.wrapping_sub(self.t());
                    self.r[n] = v;
                    self.set_t(r[n] < tmp1 || tmp1 < v);
                }
                0xb => {
                    let (v, o) = (r[n] as i32).overflowing_sub(r[m] as i32);
                    self.r[n] = v as u32;
                    self.set_t(o);
                }
                0xc => self.r[n] = r[n].wrapping_add(r[m]),
                0xd => self.set_mac(i64::from(r[n] as i32) * i64::from(r[m] as i32)),
                0xe => {
                    let tmp1 = r[n].wrapping_add(r[m]);
                    let v = tmp1.wrapping_add(self.t());
                    self.r[n] = v;
                    self.set_t(r[n] > tmp1 || tmp1 > v);
                }
                0xf => {
                    let (v, o) = (r[n] as i32).overflowing_add(r[m] as i32);
                    self.r[n] = v as u32;
                    self.set_t(o);
                }
                _ => return illegal,
            },
            0x4 => {
                match op & 0xff {
                    0x00 | 0x20 => {
                        self.set_t(r[n] >> 31 != 0);
                        self.r[n] = r[n] << 1;
                    }
                    0x01 => {
                        self.set_t(r[n] & 1 != 0);
                        self.r[n] = r[n] >> 1;
                    }
                    0x21 => {
                        self.set_t(r[n] & 1 != 0);
                        self.r[n] = ((r[n] as i32) >> 1) as u32;
                    }
                    0x04 => {
                        self.set_t(r[n] >> 31 != 0);
                        self.r[n] = r[n].rotate_left(1);
                    }
                    0x05 => {
                        self.set_t(r[n] & 1 != 0);
                        self.r[n] = r[n].rotate_right(1);
                    }
                    0x24 => {
                        let t = self.t();
                        self.set_t(r[n] >> 31 != 0);
                        self.r[n] = (r[n] << 1) | t;
                    }
                    0x25 => {
                        let t = self.t();
                        self.set_t(r[n] & 1 != 0);
                        self.r[n] = (r[n] >> 1) | (t << 31);
                    }
                    0x08 => self.r[n] = r[n] << 2,
                    0x09 => self.r[n] = r[n] >> 2,
                    0x18 => self.r[n] = r[n] << 8,
                    0x19 => self.r[n] = r[n] >> 8,
                    0x28 => self.r[n] = r[n] << 16,
                    0x29 => self.r[n] = r[n] >> 16,
                    0x02 => self.push(pc, n, self.mach)?,
                    0x12 => self.push(pc, n, self.macl)?,
                    0x22 => self.push(pc, n, self.pr)?,
                    0x52 => self.push(pc, n, self.fpul)?,
                    0x62 => self.push(pc, n, self.fpscr)?,
                    0x03 => self.push(pc, n, self.sr)?,
                    0x13 => self.push(pc, n, self.gbr)?,
                    0x23 => self.push(pc, n, self.vbr)?,
                    0x06 => self.mach = self.pop(pc, n)?,
                    0x16 => self.macl = self.pop(pc, n)?,
                    0x26 => self.pr = self.pop(pc, n)?,
                    0x56 => self.fpul = self.pop(pc, n)?,
                    0x66 => {
                        let v = self.pop(pc, n)?;
                        self.fpscr = self.fpscr_from(v);
                    }
                    0x07 => self.sr = self.pop(pc, n)? & self.sr_mask(),
                    0x17 => self.gbr = self.pop(pc, n)?,
                    0x27 => self.vbr = self.pop(pc, n)?,
                    0x0a => self.mach = r[n],
                    0x1a => self.macl = r[n],
                    0x2a => self.pr = r[n],
                    0x5a => self.fpul = r[n],
                    0x6a => self.fpscr = self.fpscr_from(r[n]),
                    0x0e => self.sr = r[n] & self.sr_mask(),
                    0x1e => self.gbr = r[n],
                    0x2e => self.vbr = r[n],
                    0x0b => return Ok(self.enter(pc, r[n])),
                    0x2b => return Ok(Flow::Delayed(r[n], None)),
                    0x10 => {
                        self.r[n] = r[n].wrapping_sub(1);
                        self.set_t(self.r[n] == 0);
                    }
                    0x11 => self.set_t(r[n] as i32 >= 0),
                    0x15 => self.set_t(r[n] as i32 > 0),
                    0x1b => {
                        let v = self.read(pc, r[n], 1)?;
                        self.set_t(v == 0);
                        self.write(pc, r[n], 1, v | 0x80)?;
                    }
                    _ if op & 0xf == 0xf => {
                        // mac.w @Rm+,@Rn+
                        let a = i64::from(self.read(pc, self.r[n], 2)? as i16);
                        self.r[n] = self.r[n].wrapping_add(2);
                        let b = i64::from(self.read(pc, self.r[m], 2)? as i16);
                        self.r[m] = self.r[m].wrapping_add(2);
                        if self.sr & S != 0 {
                            let v = i64::from(self.macl as i32) + a * b;
                            let c = v.clamp(i64::from(i32::MIN), i64::from(i32::MAX));
                            if c != v {
                                self.mach |= 1;
                            }
                            self.macl = c as u32;
                        } else {
                            let v = self.mac().wrapping_add(a * b);
                            self.set_mac(v);
                        }
                    }
                    _ => return illegal,
                }
            }
            0x5 => self.r[n] = self.read(pc, r[m].wrapping_add(d4 * 4), 4)?,
            0x6 => match op & 0xf {
                0x0 => self.r[n] = sx8(self.read(pc, r[m], 1)?),
                0x1 => self.r[n] = sx16(self.read(pc, r[m], 2)?),
                0x2 => self.r[n] = self.read(pc, r[m], 4)?,
                0x3 => self.r[n] = r[m],
                k @ 0x4..=0x6 => {
                    let size = [1u8, 2, 4][usize::from(k - 4)];
                    let v = self.read(pc, r[m], size)?;
                    if n != m {
                        self.r[m] = r[m].wrapping_add(u32::from(size));
                    }
                    self.r[n] = match size {
                        1 => sx8(v),
                        2 => sx16(v),
                        _ => v,
                    };
                }
                0x7 => self.r[n] = !r[m],
                0x8 => self.r[n] = (r[m] & 0xffff_0000) | ((r[m] & 0xff) << 8) | ((r[m] >> 8) & 0xff),
                0x9 => self.r[n] = r[m].rotate_left(16),
                0xa => {
                    let tmp = 0u32.wrapping_sub(r[m]);
                    let v = tmp.wrapping_sub(self.t());
                    self.r[n] = v;
                    self.set_t(tmp != 0 || tmp < v);
                }
                0xb => self.r[n] = 0u32.wrapping_sub(r[m]),
                0xc => self.r[n] = r[m] & 0xff,
                0xd => self.r[n] = r[m] & 0xffff,
                0xe => self.r[n] = sx8(r[m]),
                _ => self.r[n] = sx16(r[m]),
            },
            0x7 => self.r[n] = r[n].wrapping_add(disp8),
            0x8 => {
                let target = pc4.wrapping_add(disp8 << 1);
                match n {
                    0x0 => self.write(pc, r[m].wrapping_add(d4), 1, r[0])?,
                    0x1 => self.write(pc, r[m].wrapping_add(d4 * 2), 2, r[0])?,
                    0x4 => self.r[0] = sx8(self.read(pc, r[m].wrapping_add(d4), 1)?),
                    0x5 => self.r[0] = sx16(self.read(pc, r[m].wrapping_add(d4 * 2), 2)?),
                    0x8 => self.set_t(r[0] == disp8),
                    0x9 => return Ok(if self.t() != 0 { Flow::Jump(target) } else { Flow::Next }),
                    0xb => return Ok(if self.t() == 0 { Flow::Jump(target) } else { Flow::Next }),
                    0xd => return Ok(if self.t() != 0 { Flow::Delayed(target, None) } else { Flow::Next }),
                    0xf => return Ok(if self.t() == 0 { Flow::Delayed(target, None) } else { Flow::Next }),
                    _ => return illegal,
                }
            }
            0x9 => self.r[n] = sx16(self.read(pc, pc4.wrapping_add(d8 * 2), 2)?),
            0xa => return Ok(Flow::Delayed(pc4.wrapping_add(d12 << 1), None)),
            0xb => return Ok(self.enter(pc, pc4.wrapping_add(d12 << 1))),
            0xc => {
                let g = self.gbr;
                match n {
                    0x0 => self.write(pc, g.wrapping_add(d8), 1, r[0])?,
                    0x1 => self.write(pc, g.wrapping_add(d8 * 2), 2, r[0])?,
                    0x2 => self.write(pc, g.wrapping_add(d8 * 4), 4, r[0])?,
                    0x3 if self.exceptions => return Ok(Flow::Jump(self.exception(pc, pc.wrapping_add(2), d8 as u8)?)),
                    0x3 => return Err(Stop::Trap { at: pc, vector: d8 as u8 }),
                    0x4 => self.r[0] = sx8(self.read(pc, g.wrapping_add(d8), 1)?),
                    0x5 => self.r[0] = sx16(self.read(pc, g.wrapping_add(d8 * 2), 2)?),
                    0x6 => self.r[0] = self.read(pc, g.wrapping_add(d8 * 4), 4)?,
                    0x7 => self.r[0] = (pc4 & !3).wrapping_add(d8 * 4),
                    0x8 => self.set_t(r[0] & d8 == 0),
                    0x9 => self.r[0] &= d8,
                    0xa => self.r[0] ^= d8,
                    0xb => self.r[0] |= d8,
                    _ => {
                        let a = g.wrapping_add(r[0]);
                        let v = self.read(pc, a, 1)?;
                        match n {
                            0xc => self.set_t(v & d8 == 0),
                            0xd => self.write(pc, a, 1, v & d8)?,
                            0xe => self.write(pc, a, 1, v ^ d8)?,
                            _ => self.write(pc, a, 1, v | d8)?,
                        }
                    }
                }
            }
            0xd => self.r[n] = self.read(pc, (pc4 & !3).wrapping_add(d8 * 4), 4)?,
            0xe => self.r[n] = disp8,
            // The SH-2A's double precision and pair moves are not run.
            _ if self.cpu == Cpu::Sh2a && self.fpscr & (FPSCR_PR | FPSCR_SZ) != 0 => return illegal,
            _ => match op & 0xf {
                0x0 => self.fr[n] = self.arith(&[n, m], self.f(n) + self.f(m)),
                0x1 => self.fr[n] = self.arith(&[n, m], self.f(n) - self.f(m)),
                0x2 => self.fr[n] = self.arith(&[n, m], self.f(n) * self.f(m)),
                0x3 => {
                    if self.f(m) == 0.0 && self.f(n).is_finite() && self.f(n) != 0.0 {
                        self.fpscr |= FPSCR_DIV_ZERO;
                    }
                    self.fr[n] = self.arith(&[n, m], self.f(n) / self.f(m));
                }
                0x4 => {
                    self.compare(n, m, false);
                    self.set_t(self.f(n) == self.f(m));
                }
                0x5 => {
                    self.compare(n, m, true);
                    self.set_t(self.f(n) > self.f(m));
                }
                0x6 => self.fr[n] = self.read(pc, r[0].wrapping_add(r[m]), 4)?,
                0x7 => self.write(pc, r[0].wrapping_add(r[n]), 4, self.fr[m])?,
                0x8 => self.fr[n] = self.read(pc, r[m], 4)?,
                0x9 => {
                    self.fr[n] = self.read(pc, r[m], 4)?;
                    self.r[m] = r[m].wrapping_add(4);
                }
                0xa => self.write(pc, r[n], 4, self.fr[m])?,
                0xb => {
                    let a = r[n].wrapping_sub(4);
                    self.r[n] = a;
                    self.write(pc, a, 4, self.fr[m])?;
                }
                0xc => self.fr[n] = self.fr[m],
                0xd => match m {
                    0x0 => self.fr[n] = self.fpul,
                    0x1 => self.fpul = self.fr[n],
                    0x2 => self.fr[n] = rz(f64::from(self.fpul as i32)),
                    0x3 => {
                        let v = self.f(n).trunc();
                        self.fpul = if v.is_nan() { 0x7fff_ffff } else { v as i32 as u32 };
                        // Out of range (saturated) or not a number: an invalid operation, its
                        // cause and flag bits set [O: the 11LS2E's self-test, 0x12F6F8, expects
                        // them after converting ±FLT_MAX, ±infinity and NaNs].
                        if v.is_nan() || !(-2_147_483_648.0..2_147_483_648.0).contains(&v) {
                            self.fpscr |= FPSCR_INVALID;
                        }
                    }
                    0x4 => self.fr[n] ^= 0x8000_0000,
                    0x5 => self.fr[n] &= 0x7fff_ffff,
                    0x6 => self.fr[n] = self.arith(&[n], self.f(n).sqrt()),
                    0x8 => self.fr[n] = 0,
                    0x9 => self.fr[n] = 1.0f32.to_bits(),
                    _ => return illegal,
                },
                0xe => self.fr[n] = self.arith(&[0, m, n], self.f(0) * self.f(m) + self.f(n)),
                _ => return illegal,
            },
        }
        Ok(Flow::Next)
    }

    /// A call that runs the target at once (`jsr/n`): no delay slot, PR = `ret`.
    fn enter_now(&mut self, pc: u32, target: u32, ret: u32) -> Flow {
        self.pr = ret;
        let stub = self.stubs.get(&target).copied();
        if self.calls.len() < MAX_RECORDS {
            self.calls.push(Call { at: pc, target, depth: self.depth + 1, stubbed: stub.is_some() });
        }
        match stub {
            Some(v) => {
                self.r[0] = v;
                Flow::Jump(ret)
            }
            None => {
                self.depth += 1;
                Flow::Jump(target)
            }
        }
    }

    /// Bit `bit` of the byte at `a`.
    fn mem_bit(&mut self, pc: u32, a: u32, bit: u32) -> Result<bool, Stop> {
        Ok(self.read(pc, a, 1)? >> bit & 1 == 1)
    }

    /// The SH-2A's own instructions (`lo`: a 32-bit one's second word). `None`: one the SH-2E
    /// shares, for [`Machine::exec`].
    fn exec_sh2a(&mut self, op: u16, lo: u16, pc: u32) -> Result<Option<Flow>, Stop> {
        let n = usize::from((op >> 8) & 15);
        let m = usize::from((op >> 4) & 15);
        let r = self.r;
        let illegal = Err(Stop::Illegal { at: pc, op });
        if sh::sh2a_is_32bit(op) {
            match op >> 12 {
                0x0 => {
                    let imm = (((u32::from(op) >> 4) & 0xf) << 16 | u32::from(lo)) << 12;
                    let imm = (imm as i32 >> 12) as u32;
                    self.r[n] = if op & 0xf == 0 { imm } else { imm << 8 };
                }
                _ if op & 0xf == 0x1 => {
                    let d = u32::from(lo & 0xfff);
                    match lo >> 12 {
                        0x0 => self.write(pc, r[n].wrapping_add(d), 1, r[m])?,
                        0x1 => self.write(pc, r[n].wrapping_add(d * 2), 2, r[m])?,
                        0x2 => self.write(pc, r[n].wrapping_add(d * 4), 4, r[m])?,
                        0x3 => self.write(pc, r[n].wrapping_add(d * 4), 4, self.fr[m])?,
                        0x4 => self.r[n] = sx8(self.read(pc, r[m].wrapping_add(d), 1)?),
                        0x5 => self.r[n] = sx16(self.read(pc, r[m].wrapping_add(d * 2), 2)?),
                        0x6 => self.r[n] = self.read(pc, r[m].wrapping_add(d * 4), 4)?,
                        0x7 => self.fr[n] = self.read(pc, r[m].wrapping_add(d * 4), 4)?,
                        0x8 => self.r[n] = self.read(pc, r[m].wrapping_add(d), 1)?,
                        0x9 => self.r[n] = self.read(pc, r[m].wrapping_add(d * 2), 2)?,
                        _ => return illegal,
                    }
                }
                _ => {
                    let a = r[n].wrapping_add(u32::from(lo & 0xfff));
                    let bit = u32::from((op >> 4) & 7);
                    let t = self.t() == 1;
                    match lo >> 12 {
                        0x0 => {
                            let v = self.read(pc, a, 1)?;
                            self.write(pc, a, 1, v & !(1 << bit))?;
                        }
                        0x1 => {
                            let v = self.read(pc, a, 1)?;
                            self.write(pc, a, 1, v | 1 << bit)?;
                        }
                        0x2 => {
                            let v = self.read(pc, a, 1)?;
                            self.write(pc, a, 1, if t { v | 1 << bit } else { v & !(1 << bit) })?;
                        }
                        0x3 => {
                            let b = self.mem_bit(pc, a, bit)?;
                            self.set_t(b);
                        }
                        0x4 => {
                            let b = self.mem_bit(pc, a, bit)?;
                            self.set_t(t && b);
                        }
                        0x5 => {
                            let b = self.mem_bit(pc, a, bit)?;
                            self.set_t(t || b);
                        }
                        0x6 => {
                            let b = self.mem_bit(pc, a, bit)?;
                            self.set_t(t ^ b);
                        }
                        0xb => {
                            let b = self.mem_bit(pc, a, bit)?;
                            self.set_t(!b);
                        }
                        0xc => {
                            let b = self.mem_bit(pc, a, bit)?;
                            self.set_t(t && !b);
                        }
                        0xd => {
                            let b = self.mem_bit(pc, a, bit)?;
                            self.set_t(t || !b);
                        }
                        _ => return illegal,
                    }
                }
            }
            return Ok(Some(Flow::Next));
        }
        match op >> 12 {
            0x0 => match op & 0xff {
                0x4a => self.r[n] = self.tbr,
                0x39 => self.r[n] = self.t() ^ 1,
                0x83 => {}
                0x68 if n == 0 => self.sr ^= T,
                0x5b if n == 0 => self.bank_restore(pc)?,
                0x6b if n == 0 => {
                    self.depth = self.depth.saturating_sub(1);
                    return Ok(Some(Flow::Jump(self.pr)));
                }
                0x7b => {
                    self.r[0] = r[n];
                    self.depth = self.depth.saturating_sub(1);
                    return Ok(Some(Flow::Jump(self.pr)));
                }
                _ => return Ok(None),
            },
            0x4 => match op & 0xff {
                0x4a => self.tbr = r[n],
                0x4b => return Ok(Some(self.enter_now(pc, r[n], pc.wrapping_add(2)))),
                0x80 => self.r[n] = r[n].wrapping_mul(r[0]),
                // Division by zero: [I] the result is left as the manual's "undefined"; here
                // Rn is kept.
                0x84 => {
                    if let Some(q) = r[n].checked_div(r[0]) {
                        self.r[n] = q;
                    }
                }
                0x94 => {
                    if r[0] != 0 {
                        self.r[n] = (r[n] as i32).wrapping_div(r[0] as i32) as u32;
                    }
                }
                0x81 | 0x85 | 0x91 | 0x95 => {
                    let v = r[n] as i32;
                    let (lo, hi) = match op & 0xff {
                        0x81 => (i64::MIN, 0xff),
                        0x85 => (i64::MIN, 0xffff),
                        0x91 => (-0x80, 0x7f),
                        _ => (-0x8000, 0x7fff),
                    };
                    // clipu treats Rn as unsigned: only an upper limit.
                    let x = if op & 0x10 == 0 { i64::from(r[n]) } else { i64::from(v) };
                    let c = x.clamp(lo, hi);
                    if c != x {
                        self.sr |= CS;
                    }
                    self.r[n] = c as u32;
                }
                k @ (0x8b | 0x9b | 0xab) => {
                    let size = [1u8, 2, 4][usize::from((k >> 4) - 8)];
                    self.write(pc, r[n], size, r[0])?;
                    self.r[n] = self.r[n].wrapping_add(u32::from(size));
                }
                k @ (0xcb | 0xdb | 0xeb) => {
                    let size = [1u8, 2, 4][usize::from((k >> 4) - 0xc)];
                    let a = r[n].wrapping_sub(u32::from(size));
                    self.r[n] = a;
                    let v = self.read(pc, a, size)?;
                    self.r[0] = match size {
                        1 => sx8(v),
                        2 => sx16(v),
                        _ => v,
                    };
                }
                0xe1 => {
                    let (b, e) = self.bank_entry(pc, r[n])?;
                    self.banks.saved[b][e] = r[0];
                }
                0xe5 => {
                    let (b, e) = self.bank_entry(pc, r[n])?;
                    self.r[0] = self.banks.saved[b][e];
                }
                // movmu.l Rm,@-R15: PR, R14 … Rm pushed (Rm at the lowest address); with Rm =
                // R15, PR alone. movml.l Rm,@-R15: Rm … R0 pushed (R0 lowest); R15 stands for PR.
                0xf0 => {
                    self.push(pc, 15, self.pr)?;
                    for k in (n..15).rev() {
                        self.push(pc, 15, self.r[k])?;
                    }
                }
                0xf1 => {
                    for k in (0..=n).rev() {
                        let v = if k == 15 { self.pr } else { self.r[k] };
                        self.push(pc, 15, v)?;
                    }
                }
                0xf4 => {
                    for k in n..15 {
                        let v = self.pop(pc, 15)?;
                        self.r[k] = v;
                    }
                    self.pr = self.pop(pc, 15)?;
                }
                0xf5 => {
                    for k in 0..=n {
                        let v = self.pop(pc, 15)?;
                        if k == 15 { self.pr = v } else { self.r[k] = v }
                    }
                }
                _ => match op & 0xf {
                    0xc | 0xd => {
                        let (v, s) = (r[n], r[m] as i32);
                        let arith = op & 0xf == 0xc;
                        self.r[n] = if s >= 0 {
                            v << (s & 31)
                        } else if s & 31 == 0 {
                            if arith && (v as i32) < 0 { u32::MAX } else { 0 }
                        } else {
                            let k = 32 - (s & 31) as u32;
                            if arith { ((v as i32) >> k) as u32 } else { v >> k }
                        };
                    }
                    _ => return Ok(None),
                },
            },
            0x8 => match n {
                0x3 => {
                    let at = self.tbr.wrapping_add(u32::from(op & 0xff) * 4);
                    let target = self.read(pc, at, 4)?;
                    return Ok(Some(self.enter_now(pc, target, pc.wrapping_add(2))));
                }
                0x6 | 0x7 => {
                    let bit = u32::from(op & 7);
                    let set = op & 8 != 0;
                    match (n, set) {
                        (0x6, false) => self.r[m] &= !(1 << bit),
                        (0x6, true) => self.r[m] |= 1 << bit,
                        (_, false) => {
                            if self.t() == 1 {
                                self.r[m] |= 1 << bit
                            } else {
                                self.r[m] &= !(1 << bit)
                            }
                        }
                        (_, true) => self.set_t(r[m] >> bit & 1 == 1),
                    }
                }
                _ => return Ok(None),
            },
            0xf => match op & 0xff {
                _ if op == 0xf3fd => self.fpscr ^= FPSCR_SZ,
                0xbd | 0xad if n % 2 == 0 => return illegal,
                _ => return Ok(None),
            },
            _ => return Ok(None),
        }
        Ok(Some(Flow::Next))
    }
}
