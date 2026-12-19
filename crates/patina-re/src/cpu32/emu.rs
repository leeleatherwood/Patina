//! Running CPU32 code (GM P01 / P59 and other MC6833x controllers): an interpreter over an
//! image, the counterpart of [`crate::sh::emu`] for the SH-2.
//!
//! Like [`crate::sh::emu::Machine`] it runs one routine from chosen registers and memory and lists
//! what it reads, writes and calls, or (after [`Machine::reset`]) the whole image as the chip
//! does: exceptions and interrupts through the vector table, `stop` waiting for an interrupt.
//! Hardware plugs in as [`Device`]s (the same trait as the SH-2 machine's); an interrupt a
//! device requests carries its vector, or vector 0 for an autovector (24 + level).
//!
//! The bus is 24 bits wide (A0–A23): every address is taken modulo 16 MB. Word and long
//! accesses must be even, as on the CPU32 (an odd one is an address error). Exceptions push
//! the CPU32 frames: format 0 (SR, PC, format/vector word), format 2 for CHK, CHK2, TRAPcc,
//! TRAPV and divide by zero (with the instruction's address).
//!
//! The emulated clock counts instructions (one cycle each), as the SH-2 machine does; boards
//! convert to time with their own instructions-per-second figure.

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};

use crate::mem::Memory;

use crate::Image;
use crate::cpu32::{self, Alu, BitOp, Count, Ea, Index, Op, Shift, Size, TblSrc, Unary};
use crate::sh::emu::{Access, Call, Device, Step, Stop};

pub use crate::sh::emu::Irq;

/// Where a routine run by [`Machine::call`] returns to: reaching it ends the run.
pub const RETURN: u32 = 0x00fe_fffe;

const X: u16 = 0x10;
const N: u16 = 0x08;
const Z: u16 = 0x04;
const V: u16 = 0x02;
const C: u16 = 0x01;
const SUPER: u16 = 0x2000;
const SR_MASK: u16 = 0xe71f;
const ADDR: u32 = crate::cpu32::ADDR_MASK;

const MAX_RECORDS: usize = 20_000;
const MAX_WATCHED: usize = 1_000_000;

/// The 64 KB below the module registers (0xff0000–0xffffff), where these parts keep their
/// RAM: flat for speed.
const HI: u32 = 0x00ff_0000;

/// A resolved operand location.
#[derive(Debug, Clone, Copy)]
enum Loc {
    D(u8),
    A(u8),
    Mem(u32),
    Imm(u32),
}

/// What an instruction asks of the machine after it ran.
enum Flow {
    Next,
    Jump(u32),
}

/// The CPU, its memory and what the run did.
pub struct Machine {
    rom: Image,
    pub d: [u32; 8],
    /// a0–a7; a7 is the active stack pointer (SSP in supervisor mode, USP in user mode).
    pub a: [u32; 8],
    /// The inactive stack pointer.
    other_sp: u32,
    pub pc: u32,
    pub sr: u16,
    pub vbr: u32,
    pub sfc: u8,
    pub dfc: u8,
    /// Memory outside the image, the 64 KB from [`HI`] held flat.
    mem: Memory,
    devices: Vec<Box<dyn Device>>,
    /// Addresses below this never reach a device (a speed-up; 0 consults them always).
    pub devices_from: u32,
    /// Run as the chip does after reset: exceptions, interrupts and `stop` processed through
    /// the vector table (else they end the run, as for a single routine).
    pub exceptions: bool,
    stopped: bool,
    /// Exceptions and interrupts taken: vector → count.
    pub taken: BTreeMap<u8, u64>,
    pub watch: BTreeSet<u32>,
    pub watched: Vec<Access>,
    pub watched_reads: Vec<Access>,
    pub watch_reads: bool,
    /// Reads made by instructions in this span of code (first, last address) are kept in
    /// [`Machine::span_reads`]: what a loop polls.
    pub read_span: Option<(u32, u32)>,
    pub span_reads: Vec<Access>,
    /// While set, every RAM read as (instruction, address, bytes): which code reads which
    /// memory (devices and the image aside).
    pub read_log: Option<HashSet<(u32, u32, u8)>>,
    /// While set, every write as (instruction, address).
    pub write_log: Option<HashSet<(u32, u32)>>,
    pub history: VecDeque<u32>,
    pub history_len: usize,
    /// A stopped CPU skips ahead no further than this cycle.
    pub wake_by: u64,
    /// Instructions run (the emulated clock, one per instruction).
    pub cycle: u64,
    /// What unset memory reads as.
    pub fill: u8,
    /// Called addresses answered at once with d0 = the value, without running them.
    pub stubs: BTreeMap<u32, u32>,
    pub stop_at: BTreeSet<u32>,
    pub trace_limit: usize,
    pub writes: Vec<Access>,
    pub inputs: Vec<Access>,
    pub rom_writes: Vec<Access>,
    pub calls: Vec<Call>,
    pub trace: Vec<Step>,
    seen_inputs: HashSet<u32>,
    sp0: u32,
    depth: u32,
    /// Decoded instructions of the image, by address / 2 (0: not decoded yet), into `ops`.
    op_index: Vec<u32>,
    ops: Vec<(Op, u8)>,
    /// Address of the instruction running (for records and exception frames).
    cur: u32,
}

impl cpu32::Fetch for Machine {
    fn word(&self, addr: u32) -> Option<u16> {
        let addr = addr & ADDR;
        if let Some(w) = self.rom.u16(u64::from(addr)) {
            return Some(w);
        }
        let h = self.mem.byte(addr)?;
        let l = self.mem.byte(addr.wrapping_add(1))?;
        Some(u16::from(h) << 8 | u16::from(l))
    }
}

fn sext(v: u32, size: Size) -> i64 {
    match size {
        Size::B => i64::from(v as u8 as i8),
        Size::W => i64::from(v as u16 as i16),
        Size::L => i64::from(v as i32),
    }
}

impl Machine {
    /// A machine holding `image` (copied). Supervisor mode, interrupts masked; the stack
    /// pointer from the reset vector when it lies outside the image.
    pub fn new(image: &Image) -> Machine {
        let sp = image.u32(image.base).filter(|&v| v != 0 && !image.holds(u64::from(v & ADDR))).unwrap_or(0x00ff_fe00);
        let mut a = [0; 8];
        a[7] = sp;
        let words = image.len().div_ceil(2);
        Machine {
            rom: image.clone(),
            d: [0; 8],
            a,
            other_sp: 0,
            pc: 0,
            sr: 0x2700,
            vbr: 0,
            sfc: 0,
            dfc: 0,
            mem: Memory::new(HI, 0x1_0000),
            devices: Vec::new(),
            devices_from: 0,
            exceptions: false,
            stopped: false,
            taken: BTreeMap::new(),
            watch: BTreeSet::new(),
            watched: Vec::new(),
            watched_reads: Vec::new(),
            read_span: None,
            span_reads: Vec::new(),
            watch_reads: false,
            read_log: None,
            write_log: None,
            history: VecDeque::new(),
            history_len: 0,
            wake_by: u64::MAX,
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
            op_index: vec![0; words],
            ops: vec![(Op::Nop, 0)],
            cur: 0,
        }
    }

    pub fn add_device(&mut self, d: Box<dyn Device>) {
        self.devices.push(d);
    }

    /// Start as the chip does at reset: SSP and PC from the first two vectors, supervisor
    /// mode, interrupts masked at 7, VBR 0, exceptions processed.
    pub fn reset(&mut self) {
        let b = self.rom.base;
        self.a[7] = self.rom.u32(b).unwrap_or(0) & ADDR;
        self.pc = self.rom.u32(b + 4).unwrap_or(0) & ADDR;
        self.sp0 = self.a[7];
        self.sr = 0x2700;
        self.vbr = 0;
        self.exceptions = true;
        self.stopped = false;
        self.depth = 0;
    }

    /// Whether the CPU is waiting in `stop` / `lpstop`.
    /// The image it runs.
    pub fn image(&self) -> &Image {
        &self.rom
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped
    }

    // ------------------------------------------------------------ memory

    /// Forget memory, its holds (`pin_byte`) and what was recorded (writes, inputs, calls,
    /// trace): every address outside the image unset again, for the next run of a probe on
    /// the same machine.
    pub fn clear_memory(&mut self) {
        self.mem.clear();
        self.seen_inputs.clear();
        self.inputs.clear();
        self.writes.clear();
        self.rom_writes.clear();
        self.calls.clear();
        self.trace.clear();
    }

    /// Set memory before a run: RAM, or the image copy itself (a patch) inside its range.
    pub fn set_memory(&mut self, addr: u32, bytes: &[u8]) {
        for (i, &b) in bytes.iter().enumerate() {
            let a = addr.wrapping_add(i as u32) & ADDR;
            if self.rom.holds(u64::from(a)) {
                let k = (u64::from(a) - self.rom.base) as usize;
                self.rom.bytes[k] = b;
                // Patched code decodes again.
                if let Some(e) = self.op_index.get_mut(k / 2) {
                    *e = 0;
                }
                if k >= 2 {
                    self.op_index[(k.saturating_sub(10) / 2)..(k / 2)].fill(0);
                }
            } else {
                self.mem.set(a, b);
            }
        }
    }

    /// Let go of the holds on the RAM byte at `addr` (`pin_byte`).
    pub fn unpin_byte(&mut self, addr: u32) {
        self.mem.unpin(addr & ADDR);
    }

    /// Hold `mask`'s bits of the RAM byte at `addr` at `value` for the whole run (a state
    /// override for this run's RAM, never a change to the image).
    pub fn pin_byte(&mut self, addr: u32, mask: u8, value: u8) {
        self.mem.pin(addr & ADDR, mask, value);
    }

    /// Let the stores of the instruction at `pc` pass the holds: for code that needs held RAM
    /// to behave as memory, such as a RAM self-test writing a pattern and reading it back (it
    /// restores what was there, the held bits included, itself).
    pub fn unpinned_at(&mut self, pc: u32) {
        self.mem.unpin_at(pc & ADDR);
    }

    /// Memory as the code would read it (devices aside), without recording. `None` where unset.
    pub fn peek(&self, addr: u32, size: u8) -> Option<u32> {
        let mut v = 0u32;
        for i in 0..u32::from(size) {
            let a = addr.wrapping_add(i) & ADDR;
            let b = if self.rom.holds(u64::from(a)) { self.rom.u8(u64::from(a))? } else { self.mem.byte(a)? };
            v = (v << 8) | u32::from(b);
        }
        Some(v)
    }

    fn device(&mut self, addr: u32) -> Option<usize> {
        if addr < self.devices_from {
            return None;
        }
        self.devices.iter().position(|d| d.holds(addr))
    }

    fn read(&mut self, addr: u32, size: Size) -> Result<u32, Stop> {
        let addr = addr & ADDR;
        let n = size.bytes();
        if n > 1 && !addr.is_multiple_of(2) {
            return Err(Stop::AddressError { at: self.cur, addr });
        }
        if let Some(i) = self.device(addr) {
            let cycle = self.cycle;
            let v = self.devices[i].read(addr, n as u8, cycle) & size.mask();
            self.note_read(addr, n as u8, v);
            return Ok(v);
        }
        if self.rom.holds(u64::from(addr)) {
            return self.peek(addr, n as u8).ok_or(Stop::AddressError { at: self.cur, addr });
        }
        let mut v = 0u32;
        let mut unset = false;
        for i in 0..n {
            let b = match self.mem.byte((addr + i) & ADDR) {
                Some(b) => b,
                None => {
                    unset = true;
                    self.fill
                }
            };
            v = (v << 8) | u32::from(b);
        }
        if unset && self.seen_inputs.insert(addr) && self.inputs.len() < MAX_RECORDS {
            self.inputs.push(Access { pc: self.cur, addr, size: n as u8, value: v, cycle: self.cycle });
        }
        self.note_read(addr, n as u8, v);
        if let Some(log) = &mut self.read_log {
            log.insert((self.cur, addr, n as u8));
        }
        Ok(v)
    }

    /// Keep a read where watching or a read span asks for it.
    fn note_read(&mut self, addr: u32, size: u8, value: u32) {
        let pc = self.cur;
        if self.watch_reads && self.watched_reads.len() < MAX_WATCHED && (addr..addr + u32::from(size)).any(|x| self.watch.contains(&x)) {
            self.watched_reads.push(Access { pc, addr, size, value, cycle: self.cycle });
        }
        if let Some((lo, hi)) = self.read_span
            && (lo..=hi).contains(&pc)
            && self.span_reads.len() < MAX_RECORDS
        {
            self.span_reads.push(Access { pc, addr, size, value, cycle: self.cycle });
        }
    }

    fn write(&mut self, addr: u32, size: Size, value: u32) -> Result<(), Stop> {
        let addr = addr & ADDR;
        if let Some(log) = &mut self.write_log {
            log.insert((self.cur, addr));
        }
        let n = size.bytes();
        if n > 1 && !addr.is_multiple_of(2) {
            return Err(Stop::AddressError { at: self.cur, addr });
        }
        let value = value & size.mask();
        let acc = Access { pc: self.cur, addr, size: n as u8, value, cycle: self.cycle };
        if !self.watch.is_empty() && (addr..addr + n).any(|x| self.watch.contains(&x)) && self.watched.len() < MAX_WATCHED {
            self.watched.push(acc.clone());
        }
        if let Some(i) = self.device(addr) {
            let cycle = self.cycle;
            self.devices[i].write(addr, n as u8, value, cycle);
            return Ok(());
        }
        if self.rom.holds(u64::from(addr)) {
            if self.rom_writes.len() < MAX_RECORDS {
                self.rom_writes.push(acc);
            }
            return Ok(());
        }
        for i in 0..n {
            self.mem.store(self.cur, (addr + i) & ADDR, (value >> (8 * (n - 1 - i))) as u8);
        }
        let own_stack = addr >= self.a[7].min(self.sp0) && addr < self.sp0;
        if !own_stack && self.writes.len() < MAX_RECORDS {
            self.writes.push(acc);
        }
        Ok(())
    }

    fn push(&mut self, size: Size, v: u32) -> Result<(), Stop> {
        self.a[7] = self.a[7].wrapping_sub(size.bytes());
        self.write(self.a[7], size, v)
    }

    fn pop(&mut self, size: Size) -> Result<u32, Stop> {
        let v = self.read(self.a[7], size)?;
        self.a[7] = self.a[7].wrapping_add(size.bytes());
        Ok(v)
    }

    // ------------------------------------------------------------ status register

    fn supervisor(&self) -> bool {
        self.sr & SUPER != 0
    }

    /// Set SR, swapping stack pointers when the S bit changes.
    fn set_sr(&mut self, v: u16) {
        let v = v & SR_MASK;
        if (v ^ self.sr) & SUPER != 0 {
            std::mem::swap(&mut self.a[7], &mut self.other_sp);
        }
        self.sr = v;
    }

    fn flag(&self, f: u16) -> bool {
        self.sr & f != 0
    }

    fn set_flag(&mut self, f: u16, on: bool) {
        if on {
            self.sr |= f;
        } else {
            self.sr &= !f;
        }
    }

    /// N and Z from a result, V and C cleared (logic, moves).
    fn nz(&mut self, v: u32, size: Size) {
        let v = v & size.mask();
        self.sr &= !(N | Z | V | C);
        if v & size.msb() != 0 {
            self.sr |= N;
        }
        if v == 0 {
            self.sr |= Z;
        }
    }

    fn cond(&self, c: u8) -> bool {
        let (n, z, v, cf) = (self.flag(N), self.flag(Z), self.flag(V), self.flag(C));
        match c {
            0 => true,
            1 => false,
            2 => !cf && !z,
            3 => cf || z,
            4 => !cf,
            5 => cf,
            6 => !z,
            7 => z,
            8 => !v,
            9 => v,
            10 => !n,
            11 => n,
            12 => n == v,
            13 => n != v,
            14 => !z && n == v,
            _ => z || n != v,
        }
    }

    // ------------------------------------------------------------ exceptions

    /// Take exception `vector` with a frame of `format` (0 or 2); returns the handler.
    fn exception(&mut self, vector: u8, ret: u32, format: u8, insn: u32) -> Result<u32, Stop> {
        let old = self.sr;
        self.set_sr((self.sr | SUPER) & !0xc000);
        if format == 2 {
            self.push(Size::L, insn)?;
        }
        self.push(Size::W, (u32::from(format) << 12) | (u32::from(vector) * 4))?;
        self.push(Size::L, ret)?;
        self.push(Size::W, u32::from(old))?;
        *self.taken.entry(vector).or_default() += 1;
        let h = self.read(self.vbr.wrapping_add(4 * u32::from(vector)), Size::L)?;
        Ok(h & ADDR)
    }

    /// An exception raised by an instruction: taken when exceptions are processed, else the
    /// run ends.
    fn raise(&mut self, vector: u8, ret: u32, format: u8) -> Result<Flow, Stop> {
        if !self.exceptions {
            return Err(Stop::Trap { at: self.cur, vector });
        }
        let at = self.cur;
        let h = self.exception(vector, ret, format, at)?;
        Ok(Flow::Jump(h))
    }

    fn accept_interrupt(&mut self) -> Result<bool, Stop> {
        let cycle = self.cycle;
        let best = self.devices.iter_mut().filter_map(|d| d.interrupt(cycle)).max_by_key(|i| i.level);
        let mask = (self.sr >> 8) & 7;
        let Some(irq) = best.filter(|i| u16::from(i.level) > mask || i.level == 7) else { return Ok(false) };
        let vector = if irq.vector == 0 { 24 + irq.level } else { irq.vector };
        let pc = self.pc;
        self.cur = pc;
        let h = self.exception(vector, pc, 0, pc)?;
        self.sr = (self.sr & !0x0700) | (u16::from(irq.level.min(7)) << 8);
        self.pc = h;
        self.stopped = false;
        Ok(true)
    }

    // ------------------------------------------------------------ running

    /// Get ready to run the routine at `start` as if called: it returns to [`RETURN`].
    pub fn call(&mut self, start: u32) {
        self.sp0 = self.a[7];
        self.a[7] = self.a[7].wrapping_sub(4);
        let sp = self.a[7];
        for (i, b) in RETURN.to_be_bytes().iter().enumerate() {
            self.mem.set((sp + i as u32) & ADDR, *b);
        }
        self.pc = start & ADDR;
        self.depth = 0;
    }

    /// Run until the routine returns, stops, or `max_steps` instructions have run.
    pub fn run(&mut self, max_steps: u64) -> Stop {
        for k in 0..max_steps {
            if k > 0 && self.stop_at.contains(&self.pc) {
                return Stop::StopAddress { at: self.pc };
            }
            if let Err(s) = self.step() {
                return s;
            }
            if self.pc == RETURN {
                return Stop::Returned;
            }
        }
        Stop::StepLimit
    }

    fn fetch_op(&mut self, pc: u32) -> Result<(Op, u8), Stop> {
        if self.rom.holds(u64::from(pc)) {
            let k = ((u64::from(pc) - self.rom.base) / 2) as usize;
            let i = self.op_index[k];
            if i != 0 {
                return Ok(self.ops[i as usize]);
            }
            let d = cpu32::decode_op(&*self, pc).ok_or(Stop::Fetch { at: pc })?;
            self.op_index[k] = self.ops.len() as u32;
            self.ops.push(d);
            return Ok(d);
        }
        if !self.exceptions {
            return Err(Stop::Fetch { at: pc });
        }
        cpu32::decode_op(&*self, pc).ok_or(Stop::Fetch { at: pc })
    }

    /// Run one instruction (or take one interrupt, or let time pass while stopped).
    pub fn step(&mut self) -> Result<(), Stop> {
        if self.exceptions && self.accept_interrupt()? {
            self.cycle += 1;
            return Ok(());
        }
        if self.stopped {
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
        let (op, len) = self.fetch_op(pc)?;
        self.cur = pc;
        let before = (self.trace.len() < self.trace_limit).then_some((self.d, self.a, self.sr));
        let next = pc.wrapping_add(u32::from(len)) & ADDR;
        let flow = self.exec(&op, next)?;
        self.cycle += 1;
        if let Some((d, a, sr)) = before {
            let mut changed = Vec::new();
            for (i, (now, was)) in self.d.iter().zip(d).enumerate() {
                if *now != was {
                    changed.push(format!("d{i}={now:#x}"));
                }
            }
            for (i, (now, was)) in self.a.iter().zip(a).enumerate() {
                if *now != was {
                    changed.push(format!("a{i}={now:#x}"));
                }
            }
            if self.sr != sr {
                changed.push(format!("sr={:#06x}", self.sr));
            }
            self.trace.push(Step { at: pc, text: op.to_string(), changed: changed.join(" ") });
        }
        self.pc = match flow {
            Flow::Next => next,
            Flow::Jump(t) => t & ADDR,
        };
        Ok(())
    }

    // ------------------------------------------------------------ operands

    fn index_value(&self, i: Index) -> u32 {
        let r = if i.reg < 8 { self.d[usize::from(i.reg)] } else { self.a[usize::from(i.reg - 8)] };
        let v = if i.long { r } else { r as u16 as i16 as i32 as u32 };
        v.wrapping_mul(u32::from(i.scale))
    }

    /// The address an operand names (no side effects: for `lea`, `pea`, `jmp`, `jsr`).
    fn address(&mut self, ea: Ea) -> Result<u32, Stop> {
        Ok(match ea {
            Ea::Ind(r) => self.a[usize::from(r)],
            Ea::Disp(r, d) => self.a[usize::from(r)].wrapping_add(d as u32),
            Ea::Pc(t) | Ea::AbsW(t) | Ea::AbsL(t) => t,
            Ea::Index { base, disp, index, indirect } => {
                let b = match base {
                    cpu32::Base::A(r) => self.a[usize::from(r)],
                    cpu32::Base::Pc(p) => p,
                    cpu32::Base::None => 0,
                };
                let x = index.map_or(0, |i| self.index_value(i));
                match indirect {
                    None => b.wrapping_add(disp as u32).wrapping_add(x),
                    Some((post, od)) => {
                        let pre = if post { 0 } else { x };
                        let p = self.read(b.wrapping_add(disp as u32).wrapping_add(pre), Size::L)?;
                        p.wrapping_add(if post { x } else { 0 }).wrapping_add(od as u32)
                    }
                }
            }
            _ => 0,
        } & ADDR)
    }

    /// Resolve an operand of `size`, applying (an)+ / -(an).
    fn loc(&mut self, ea: Ea, size: Size) -> Result<Loc, Stop> {
        Ok(match ea {
            Ea::D(r) => Loc::D(r),
            Ea::A(r) => Loc::A(r),
            Ea::Imm(v) => Loc::Imm(v),
            Ea::Post(r) => {
                let a = self.a[usize::from(r)];
                let step = if r == 7 && size == Size::B { 2 } else { size.bytes() };
                self.a[usize::from(r)] = a.wrapping_add(step);
                Loc::Mem(a)
            }
            Ea::Pre(r) => {
                let step = if r == 7 && size == Size::B { 2 } else { size.bytes() };
                let a = self.a[usize::from(r)].wrapping_sub(step);
                self.a[usize::from(r)] = a;
                Loc::Mem(a)
            }
            _ => Loc::Mem(self.address(ea)?),
        })
    }

    fn get(&mut self, l: Loc, size: Size) -> Result<u32, Stop> {
        Ok(match l {
            Loc::D(r) => self.d[usize::from(r)] & size.mask(),
            Loc::A(r) => self.a[usize::from(r)] & size.mask(),
            Loc::Imm(v) => v & size.mask(),
            Loc::Mem(a) => self.read(a, size)?,
        })
    }

    fn put(&mut self, l: Loc, size: Size, v: u32) -> Result<(), Stop> {
        match l {
            Loc::D(r) => {
                let m = size.mask();
                let d = &mut self.d[usize::from(r)];
                *d = (*d & !m) | (v & m);
            }
            Loc::A(r) => self.a[usize::from(r)] = v,
            Loc::Imm(_) => {}
            Loc::Mem(a) => self.write(a, size, v)?,
        }
        Ok(())
    }

    fn src(&mut self, ea: Ea, size: Size) -> Result<u32, Stop> {
        let l = self.loc(ea, size)?;
        self.get(l, size)
    }

    fn reg(&self, r: u8) -> u32 {
        if r < 8 { self.d[usize::from(r)] } else { self.a[usize::from(r - 8)] }
    }

    fn set_reg(&mut self, r: u8, v: u32) {
        if r < 8 {
            self.d[usize::from(r)] = v;
        } else {
            self.a[usize::from(r - 8)] = v;
        }
    }

    // ------------------------------------------------------------ arithmetic

    /// d + s (+ X), flags as add / addx.
    fn add(&mut self, d: u32, s: u32, size: Size, x: bool, addx: bool) -> u32 {
        let m = size.mask();
        let (d, s) = (d & m, s & m);
        let wide = u64::from(d) + u64::from(s) + u64::from(x);
        let r = (wide as u32) & m;
        let carry = wide > u64::from(m);
        let over = (!(d ^ s) & (d ^ r)) & size.msb() != 0;
        let z = if addx { self.flag(Z) && r == 0 } else { r == 0 };
        self.sr &= !(X | N | Z | V | C);
        if carry {
            self.sr |= X | C;
        }
        if over {
            self.sr |= V;
        }
        if r & size.msb() != 0 {
            self.sr |= N;
        }
        if z {
            self.sr |= Z;
        }
        r
    }

    /// d − s (− X), flags as sub / subx / cmp (`cmp`: X untouched).
    fn sub(&mut self, d: u32, s: u32, size: Size, x: bool, subx: bool, cmp: bool) -> u32 {
        let m = size.mask();
        let (d, s) = (d & m, s & m);
        let r = d.wrapping_sub(s).wrapping_sub(u32::from(x)) & m;
        let borrow = u64::from(s) + u64::from(x) > u64::from(d);
        let over = ((d ^ s) & (d ^ r)) & size.msb() != 0;
        let z = if subx { self.flag(Z) && r == 0 } else { r == 0 };
        let keep_x = self.sr & X;
        self.sr &= !(X | N | Z | V | C);
        if borrow {
            self.sr |= C | if cmp { 0 } else { X };
        }
        if cmp {
            self.sr |= keep_x;
        }
        if over {
            self.sr |= V;
        }
        if r & size.msb() != 0 {
            self.sr |= N;
        }
        if z {
            self.sr |= Z;
        }
        r
    }

    fn alu(&mut self, op: Alu, d: u32, s: u32, size: Size) -> u32 {
        match op {
            Alu::Add => self.add(d, s, size, false, false),
            Alu::Sub => self.sub(d, s, size, false, false, false),
            Alu::Cmp => {
                self.sub(d, s, size, false, false, true);
                d
            }
            Alu::And | Alu::Or | Alu::Eor => {
                let r = match op {
                    Alu::And => d & s,
                    Alu::Or => d | s,
                    _ => d ^ s,
                } & size.mask();
                let x = self.sr & X;
                self.nz(r, size);
                self.sr |= x;
                r
            }
        }
    }

    fn shift(&mut self, kind: Shift, left: bool, size: Size, v: u32, count: u32) -> u32 {
        let m = size.mask();
        let bits = size.bytes() * 8;
        let msb = size.msb();
        let mut v = v & m;
        let x_in = self.flag(X);
        let mut c = false;
        let mut over = false;
        let mut x = x_in;
        match kind {
            Shift::As | Shift::Ls => {
                for _ in 0..count {
                    if left {
                        c = v & msb != 0;
                        let nv = (v << 1) & m;
                        if (nv ^ v) & msb != 0 {
                            over = true;
                        }
                        v = nv;
                    } else {
                        c = v & 1 != 0;
                        v = if kind == Shift::As { (v >> 1) | (v & msb) } else { v >> 1 };
                    }
                    x = c;
                }
                if kind == Shift::Ls {
                    over = false;
                }
            }
            Shift::Ro => {
                for _ in 0..count {
                    if left {
                        c = v & msb != 0;
                        v = ((v << 1) | u32::from(c)) & m;
                    } else {
                        c = v & 1 != 0;
                        v = (v >> 1) | if c { msb } else { 0 };
                    }
                }
            }
            Shift::Rox => {
                c = x;
                for _ in 0..count {
                    if left {
                        let out = v & msb != 0;
                        v = ((v << 1) | u32::from(x)) & m;
                        x = out;
                    } else {
                        let out = v & 1 != 0;
                        v = (v >> 1) | if x { msb } else { 0 };
                        x = out;
                    }
                    c = x;
                }
            }
        }
        let _ = bits;
        let keep_x = self.sr & X;
        self.nz(v, size);
        if over {
            self.sr |= V;
        }
        if c {
            self.sr |= C;
        }
        match kind {
            Shift::Ro => self.sr |= keep_x,
            _ if count == 0 => self.sr |= keep_x,
            _ => {
                if x {
                    self.sr |= X;
                }
            }
        }
        v
    }

    fn bcd_add(&mut self, s: u32, d: u32, sub: bool) -> u32 {
        let x = u32::from(self.flag(X));
        let (s, d) = (s & 0xff, d & 0xff);
        let (r, carry) = if sub {
            let mut lo = (d & 0xf) as i32 - (s & 0xf) as i32 - x as i32;
            let mut hi = (d >> 4) as i32 - (s >> 4) as i32;
            if lo < 0 {
                lo += 10;
                hi -= 1;
            }
            let mut c = false;
            if hi < 0 {
                hi += 10;
                c = true;
            }
            ((((hi as u32) << 4) | (lo as u32 & 0xf)) & 0xff, c)
        } else {
            let mut lo = (d & 0xf) + (s & 0xf) + x;
            let mut hi = (d >> 4) + (s >> 4);
            if lo > 9 {
                lo -= 10;
                hi += 1;
            }
            let mut c = false;
            if hi > 9 {
                hi -= 10;
                c = true;
            }
            (((hi << 4) | lo) & 0xff, c)
        };
        self.set_flag(X, carry);
        self.set_flag(C, carry);
        if r != 0 {
            self.sr &= !Z;
        }
        r
    }

    // ------------------------------------------------------------ execution

    fn privileged(&self) -> bool {
        self.supervisor()
    }

    fn exec(&mut self, op: &Op, next: u32) -> Result<Flow, Stop> {
        match *op {
            Op::Move { size, src, dst } => {
                let v = self.src(src, size)?;
                let l = self.loc(dst, size)?;
                self.put(l, size, v)?;
                let x = self.sr & X;
                self.nz(v, size);
                self.sr |= x;
            }
            Op::MoveA { size, src, reg } => {
                let v = self.src(src, size)?;
                self.a[usize::from(reg)] = if size == Size::W { v as u16 as i16 as i32 as u32 } else { v };
            }
            Op::MoveQ { value, reg } => {
                self.d[usize::from(reg)] = value;
                let x = self.sr & X;
                self.nz(value, Size::L);
                self.sr |= x;
            }
            Op::MoveToSr { src, ccr } => {
                if !ccr && !self.privileged() {
                    return self.raise(8, self.cur, 0);
                }
                let v = self.src(src, Size::W)? as u16;
                if ccr {
                    self.sr = (self.sr & 0xff00) | (v & 0x1f);
                } else {
                    self.set_sr(v);
                }
            }
            Op::MoveFromSr { dst, ccr } => {
                if !ccr && !self.privileged() {
                    return self.raise(8, self.cur, 0);
                }
                let v = if ccr { self.sr & 0x1f } else { self.sr };
                let l = self.loc(dst, Size::W)?;
                self.put(l, Size::W, u32::from(v))?;
            }
            Op::MoveUsp { to_usp, reg } => {
                if !self.privileged() {
                    return self.raise(8, self.cur, 0);
                }
                if to_usp {
                    self.other_sp = self.a[usize::from(reg)];
                } else {
                    self.a[usize::from(reg)] = self.other_sp;
                }
            }
            Op::MoveC { to_ctrl, ctrl, reg } => {
                if !self.privileged() {
                    return self.raise(8, self.cur, 0);
                }
                if to_ctrl {
                    let v = self.reg(reg);
                    match ctrl {
                        0x000 => self.sfc = (v & 7) as u8,
                        0x001 => self.dfc = (v & 7) as u8,
                        0x800 => self.other_sp = v,
                        0x801 => self.vbr = v,
                        _ => return self.raise(4, self.cur, 0),
                    }
                } else {
                    let v = match ctrl {
                        0x000 => u32::from(self.sfc),
                        0x001 => u32::from(self.dfc),
                        0x800 => self.other_sp,
                        0x801 => self.vbr,
                        _ => return self.raise(4, self.cur, 0),
                    };
                    self.set_reg(reg, v);
                }
            }
            Op::MoveS { size, ea, reg, to_mem } => {
                if !self.privileged() {
                    return self.raise(8, self.cur, 0);
                }
                // Address spaces are not told apart here: moves acts as move.
                let l = self.loc(ea, size)?;
                if to_mem {
                    let v = self.reg(reg);
                    self.put(l, size, v)?;
                } else {
                    let v = self.get(l, size)?;
                    if reg >= 8 {
                        self.set_reg(reg, sext(v, size) as u32);
                    } else {
                        let d = &mut self.d[usize::from(reg)];
                        *d = (*d & !size.mask()) | v;
                    }
                }
            }
            Op::MoveM { size, ea, mask, to_regs } => self.movem(size, ea, mask, to_regs)?,
            Op::MoveP { size, dreg, areg, disp, to_mem } => {
                let base = self.a[usize::from(areg)].wrapping_add(disp as u32);
                let n = size.bytes();
                if to_mem {
                    let v = self.d[usize::from(dreg)];
                    for i in 0..n {
                        self.write(base + 2 * i, Size::B, v >> (8 * (n - 1 - i)))?;
                    }
                } else {
                    let mut v = 0;
                    for i in 0..n {
                        v = (v << 8) | self.read(base + 2 * i, Size::B)?;
                    }
                    let d = &mut self.d[usize::from(dreg)];
                    *d = (*d & !size.mask()) | v;
                }
            }
            Op::Lea { src, reg } => self.a[usize::from(reg)] = self.address(src)?,
            Op::Pea { src } => {
                let a = self.address(src)?;
                self.push(Size::L, a)?;
            }
            Op::Link { reg, disp } => {
                let v = self.a[usize::from(reg)];
                self.push(Size::L, v)?;
                self.a[usize::from(reg)] = self.a[7];
                self.a[7] = self.a[7].wrapping_add(disp as u32);
            }
            Op::Unlk { reg } => {
                self.a[7] = self.a[usize::from(reg)];
                let v = self.pop(Size::L)?;
                self.a[usize::from(reg)] = v;
            }
            Op::Exg { a, b } => {
                let (va, vb) = (self.reg(a), self.reg(b));
                self.set_reg(a, vb);
                self.set_reg(b, va);
            }
            Op::Swap { reg } => {
                let v = self.d[usize::from(reg)].rotate_left(16);
                self.d[usize::from(reg)] = v;
                let x = self.sr & X;
                self.nz(v, Size::L);
                self.sr |= x;
            }
            Op::Ext { size, reg } => {
                let d = self.d[usize::from(reg)];
                let v = if size == Size::W { (d & 0xffff_0000) | (d as u8 as i8 as i16 as u16 as u32) } else { d as u16 as i16 as i32 as u32 };
                self.d[usize::from(reg)] = v;
                let x = self.sr & X;
                self.nz(v, size);
                self.sr |= x;
            }
            Op::ExtB { reg } => {
                let v = self.d[usize::from(reg)] as u8 as i8 as i32 as u32;
                self.d[usize::from(reg)] = v;
                let x = self.sr & X;
                self.nz(v, Size::L);
                self.sr |= x;
            }
            Op::Alu { op, size, ea, reg, to_ea } => {
                if to_ea {
                    let l = self.loc(ea, size)?;
                    let d = self.get(l, size)?;
                    let s = self.d[usize::from(reg)];
                    let r = self.alu(op, d, s, size);
                    if op != Alu::Cmp {
                        self.put(l, size, r)?;
                    }
                } else {
                    let s = self.src(ea, size)?;
                    let d = self.d[usize::from(reg)];
                    let r = self.alu(op, d, s, size);
                    if op != Alu::Cmp {
                        self.put(Loc::D(reg), size, r)?;
                    }
                }
            }
            Op::AluA { op, size, ea, reg } => {
                let s = self.src(ea, size)?;
                let s = if size == Size::W { s as u16 as i16 as i32 as u32 } else { s };
                let d = self.a[usize::from(reg)];
                match op {
                    Alu::Add => self.a[usize::from(reg)] = d.wrapping_add(s),
                    Alu::Sub => self.a[usize::from(reg)] = d.wrapping_sub(s),
                    _ => {
                        self.sub(d, s, Size::L, false, false, true);
                    }
                }
            }
            Op::AluI { op, size, imm, ea } => {
                let l = self.loc(ea, size)?;
                let d = self.get(l, size)?;
                let r = self.alu(op, d, imm, size);
                if op != Alu::Cmp {
                    self.put(l, size, r)?;
                }
            }
            Op::AluSr { op, sr, imm } => {
                if sr && !self.privileged() {
                    return self.raise(8, self.cur, 0);
                }
                let cur = if sr { self.sr } else { self.sr & 0xff };
                let v = match op {
                    Alu::And => cur & imm,
                    Alu::Or => cur | imm,
                    _ => cur ^ imm,
                };
                if sr {
                    self.set_sr(v);
                } else {
                    self.sr = (self.sr & 0xff00) | (v & 0x1f);
                }
            }
            Op::Quick { add, size, data, ea } => {
                if let Ea::A(r) = ea {
                    let a = &mut self.a[usize::from(r)];
                    *a = if add { a.wrapping_add(data) } else { a.wrapping_sub(data) };
                } else {
                    let l = self.loc(ea, size)?;
                    let d = self.get(l, size)?;
                    let r = if add { self.add(d, data, size, false, false) } else { self.sub(d, data, size, false, false, false) };
                    self.put(l, size, r)?;
                }
            }
            Op::AddX { sub, size, src, dst, mem } => {
                let x = self.flag(X);
                if mem {
                    let s = self.src(Ea::Pre(src), size)?;
                    let l = self.loc(Ea::Pre(dst), size)?;
                    let d = self.get(l, size)?;
                    let r = if sub { self.sub(d, s, size, x, true, false) } else { self.add(d, s, size, x, true) };
                    self.put(l, size, r)?;
                } else {
                    let s = self.d[usize::from(src)];
                    let d = self.d[usize::from(dst)];
                    let r = if sub { self.sub(d, s, size, x, true, false) } else { self.add(d, s, size, x, true) };
                    self.put(Loc::D(dst), size, r)?;
                }
            }
            Op::Cmpm { size, src, dst } => {
                let s = self.src(Ea::Post(src), size)?;
                let d = self.src(Ea::Post(dst), size)?;
                self.sub(d, s, size, false, false, true);
            }
            Op::Unary { op, size, ea } => {
                let l = self.loc(ea, size)?;
                match op {
                    Unary::Tst => {
                        let v = self.get(l, size)?;
                        let x = self.sr & X;
                        self.nz(v, size);
                        self.sr |= x;
                    }
                    Unary::Clr => {
                        // The CPU32 reads before it clears; the read is not needed here.
                        self.put(l, size, 0)?;
                        let x = self.sr & X;
                        self.nz(0, size);
                        self.sr |= x;
                    }
                    Unary::Not => {
                        let v = !self.get(l, size)? & size.mask();
                        self.put(l, size, v)?;
                        let x = self.sr & X;
                        self.nz(v, size);
                        self.sr |= x;
                    }
                    Unary::Neg => {
                        let v = self.get(l, size)?;
                        let r = self.sub(0, v, size, false, false, false);
                        self.put(l, size, r)?;
                    }
                    Unary::NegX => {
                        let v = self.get(l, size)?;
                        let x = self.flag(X);
                        let r = self.sub(0, v, size, x, true, false);
                        self.put(l, size, r)?;
                    }
                }
            }
            Op::Mul { signed, ea, reg } => {
                let s = self.src(ea, Size::W)?;
                let d = self.d[usize::from(reg)];
                let r = if signed { (i32::from(s as u16 as i16) * i32::from(d as u16 as i16)) as u32 } else { (s & 0xffff) * (d & 0xffff) };
                self.d[usize::from(reg)] = r;
                let x = self.sr & X;
                self.nz(r, Size::L);
                self.sr |= x;
            }
            Op::MulL { signed, ea, dl, dh } => {
                let s = self.src(ea, Size::L)?;
                let d = self.d[usize::from(dl)];
                let r: i128 = if signed { i128::from(s as i32) * i128::from(d as i32) } else { i128::from(s) * i128::from(d) };
                let x = self.sr & X;
                let lo = r as u32;
                match dh {
                    Some(h) => {
                        let hi = (r >> 32) as u32;
                        self.d[usize::from(h)] = hi;
                        self.d[usize::from(dl)] = lo;
                        self.sr &= !(N | Z | V | C);
                        if hi & 0x8000_0000 != 0 {
                            self.sr |= N;
                        }
                        if r as u64 == 0 {
                            self.sr |= Z;
                        }
                    }
                    None => {
                        self.d[usize::from(dl)] = lo;
                        self.nz(lo, Size::L);
                        let fits = if signed { r == i128::from(lo as i32) } else { r == i128::from(lo) };
                        if !fits {
                            self.sr |= V;
                        }
                    }
                }
                self.sr |= x;
            }
            Op::Div { signed, ea, reg } => {
                let s = self.src(ea, Size::W)?;
                if s & 0xffff == 0 {
                    return self.raise(5, next, 2);
                }
                let d = self.d[usize::from(reg)];
                let (q, rem, over) = if signed {
                    let (dv, sv) = (i64::from(d as i32), i64::from(s as u16 as i16));
                    let q = dv / sv;
                    let r = dv % sv;
                    (q as u32, r as u32, q > i64::from(i16::MAX) || q < i64::from(i16::MIN))
                } else {
                    let q = d / (s & 0xffff);
                    (q, d % (s & 0xffff), q > 0xffff)
                };
                let x = self.sr & X;
                self.sr &= !(N | Z | V | C);
                if over {
                    self.sr |= V;
                } else {
                    self.d[usize::from(reg)] = (rem & 0xffff) << 16 | (q & 0xffff);
                    if q & 0x8000 != 0 {
                        self.sr |= N;
                    }
                    if q & 0xffff == 0 {
                        self.sr |= Z;
                    }
                }
                self.sr |= x;
            }
            Op::DivL { signed, ea, dq, dr, wide } => {
                let s = self.src(ea, Size::L)?;
                if s == 0 {
                    return self.raise(5, next, 2);
                }
                let dividend: i128 = match (wide, signed) {
                    (true, true) => i128::from(((u64::from(self.d[usize::from(dr)]) << 32) | u64::from(self.d[usize::from(dq)])) as i64),
                    (true, false) => i128::from((u64::from(self.d[usize::from(dr)]) << 32) | u64::from(self.d[usize::from(dq)])),
                    (false, true) => i128::from(self.d[usize::from(dq)] as i32),
                    (false, false) => i128::from(self.d[usize::from(dq)]),
                };
                let divisor = if signed { i128::from(s as i32) } else { i128::from(s) };
                let q = dividend / divisor;
                let r = dividend % divisor;
                let over = if signed { q > i128::from(i32::MAX) || q < i128::from(i32::MIN) } else { q > i128::from(u32::MAX) };
                let x = self.sr & X;
                self.sr &= !(N | Z | V | C);
                if over {
                    self.sr |= V;
                } else {
                    if dr != dq {
                        self.d[usize::from(dr)] = r as u32;
                    }
                    self.d[usize::from(dq)] = q as u32;
                    if (q as u32) & 0x8000_0000 != 0 {
                        self.sr |= N;
                    }
                    if q == 0 {
                        self.sr |= Z;
                    }
                }
                self.sr |= x;
            }
            Op::ShiftReg { kind, left, size, count, reg } => {
                let n = match count {
                    Count::Imm(n) => u32::from(n),
                    Count::Reg(r) => self.d[usize::from(r)] & 63,
                };
                let v = self.d[usize::from(reg)];
                let r = self.shift(kind, left, size, v, n);
                self.put(Loc::D(reg), size, r)?;
            }
            Op::ShiftMem { kind, left, ea } => {
                let l = self.loc(ea, Size::W)?;
                let v = self.get(l, Size::W)?;
                let r = self.shift(kind, left, Size::W, v, 1);
                self.put(l, Size::W, r)?;
            }
            Op::Bit { op, bit, ea } => {
                let n = match bit {
                    Count::Imm(n) => u32::from(n),
                    Count::Reg(r) => self.d[usize::from(r)],
                };
                let size = if matches!(ea, Ea::D(_)) { Size::L } else { Size::B };
                let n = n % (size.bytes() * 8);
                let l = self.loc(ea, size)?;
                let v = self.get(l, size)?;
                self.set_flag(Z, v >> n & 1 == 0);
                let r = match op {
                    BitOp::Tst => return Ok(Flow::Next),
                    BitOp::Chg => v ^ (1 << n),
                    BitOp::Clr => v & !(1 << n),
                    BitOp::Set => v | (1 << n),
                };
                self.put(l, size, r)?;
            }
            Op::Bcc { cond, target } => {
                if self.cond(cond) {
                    return Ok(Flow::Jump(target));
                }
            }
            Op::Bsr { target } => {
                self.push(Size::L, next)?;
                return Ok(self.enter(target, next));
            }
            Op::DBcc { cond, reg, target } => {
                if !self.cond(cond) {
                    let d = &mut self.d[usize::from(reg)];
                    let w = (*d as u16).wrapping_sub(1);
                    *d = (*d & 0xffff_0000) | u32::from(w);
                    if w != 0xffff {
                        return Ok(Flow::Jump(target));
                    }
                }
            }
            Op::Scc { cond, ea } => {
                let v = if self.cond(cond) { 0xff } else { 0 };
                let l = self.loc(ea, Size::B)?;
                self.put(l, Size::B, v)?;
            }
            Op::TrapCc { cond } => {
                if self.cond(cond) {
                    return self.raise(7, next, 2);
                }
            }
            Op::Jmp { ea } => return Ok(Flow::Jump(self.address(ea)?)),
            Op::Jsr { ea } => {
                let t = self.address(ea)?;
                self.push(Size::L, next)?;
                return Ok(self.enter(t, next));
            }
            Op::Rts => {
                let t = self.pop(Size::L)?;
                self.depth = self.depth.saturating_sub(1);
                return Ok(Flow::Jump(t));
            }
            Op::Rtd { disp } => {
                let t = self.pop(Size::L)?;
                self.a[7] = self.a[7].wrapping_add(disp as u32);
                self.depth = self.depth.saturating_sub(1);
                return Ok(Flow::Jump(t));
            }
            Op::Rtr => {
                let ccr = self.pop(Size::W)? as u16;
                self.sr = (self.sr & 0xff00) | (ccr & 0x1f);
                let t = self.pop(Size::L)?;
                return Ok(Flow::Jump(t));
            }
            Op::Rte => {
                if !self.privileged() {
                    return self.raise(8, self.cur, 0);
                }
                let sr = self.pop(Size::W)? as u16;
                let pc = self.pop(Size::L)?;
                let fv = self.pop(Size::W)?;
                match fv >> 12 {
                    0 => {}
                    2 => {
                        self.pop(Size::L)?;
                    }
                    _ => return self.raise(14, self.cur, 0),
                }
                self.set_sr(sr);
                return Ok(Flow::Jump(pc));
            }
            Op::Trap { vector } => return self.raise(32 + vector, next, 0),
            Op::TrapV => {
                if self.flag(V) {
                    return self.raise(7, next, 2);
                }
            }
            Op::Nop => {}
            Op::Stop { sr } | Op::LpStop { sr } => {
                if !self.privileged() {
                    return self.raise(8, self.cur, 0);
                }
                self.set_sr(sr);
                if !self.exceptions {
                    return Err(Stop::Sleep { at: self.cur });
                }
                self.stopped = true;
            }
            Op::Reset => {
                if !self.privileged() {
                    return self.raise(8, self.cur, 0);
                }
            }
            Op::Illegal | Op::Unknown { .. } => {
                if !self.exceptions {
                    return Err(Stop::Illegal { at: self.cur, op: self.op_word() });
                }
                return self.raise(4, self.cur, 0);
            }
            Op::LineA { .. } => return self.raise(10, self.cur, 0),
            Op::LineF { .. } => return self.raise(11, self.cur, 0),
            Op::Bkpt { .. } => return self.raise(4, self.cur, 0),
            Op::Chk { size, ea, reg } => {
                let bound = sext(self.src(ea, size)?, size);
                let v = sext(self.d[usize::from(reg)], size);
                if v < 0 || v > bound {
                    self.set_flag(N, v < 0);
                    return self.raise(6, next, 2);
                }
            }
            Op::Chk2 { size, ea, reg, trap } => {
                let a = self.address(ea)?;
                let lo = self.read(a, size)?;
                let hi = self.read(a + size.bytes(), size)?;
                let v = self.reg(reg);
                let (inside, eq) = if reg >= 8 {
                    let (lo, hi, v) = (sext(lo, size) as i32 as i64, sext(hi, size) as i32 as i64, i64::from(v as i32));
                    (if lo <= hi { v >= lo && v <= hi } else { v >= lo || v <= hi }, v == lo || v == hi)
                } else {
                    let v = v & size.mask();
                    let signed_bounds = sext(lo, size) > sext(hi, size);
                    let _ = signed_bounds;
                    (if lo <= hi { v >= lo && v <= hi } else { v >= lo || v <= hi }, v == lo || v == hi)
                };
                self.set_flag(Z, eq);
                self.set_flag(C, !inside);
                if trap && !inside {
                    return self.raise(6, next, 2);
                }
            }
            Op::Tas { ea } => {
                let l = self.loc(ea, Size::B)?;
                let v = self.get(l, Size::B)?;
                let x = self.sr & X;
                self.nz(v, Size::B);
                self.sr |= x;
                self.put(l, Size::B, v | 0x80)?;
            }
            Op::Bcd { sub, src, dst, mem } => {
                if mem {
                    let s = self.src(Ea::Pre(src), Size::B)?;
                    let l = self.loc(Ea::Pre(dst), Size::B)?;
                    let d = self.get(l, Size::B)?;
                    let r = self.bcd_add(s, d, sub);
                    self.put(l, Size::B, r)?;
                } else {
                    let s = self.d[usize::from(src)];
                    let d = self.d[usize::from(dst)];
                    let r = self.bcd_add(s, d, sub);
                    self.put(Loc::D(dst), Size::B, r)?;
                }
            }
            Op::Nbcd { ea } => {
                let l = self.loc(ea, Size::B)?;
                let d = self.get(l, Size::B)?;
                let r = self.bcd_add(d, 0, true);
                self.put(l, Size::B, r)?;
            }
            Op::Tbl { signed, round, size, src, dx } => self.tbl(signed, round, size, src, dx)?,
        }
        Ok(Flow::Next)
    }

    fn op_word(&self) -> u16 {
        cpu32::Fetch::word(self, self.cur).unwrap_or(0)
    }

    /// A call to `target` returning to `ret`: recorded, or answered by a stub.
    fn enter(&mut self, target: u32, ret: u32) -> Flow {
        let target = target & ADDR;
        let stub = self.stubs.get(&target).copied();
        if self.calls.len() < MAX_RECORDS {
            self.calls.push(Call { at: self.cur, target, depth: self.depth + 1, stubbed: stub.is_some() });
        }
        match stub {
            Some(v) => {
                self.d[0] = v;
                self.a[7] = self.a[7].wrapping_add(4);
                Flow::Jump(ret)
            }
            None => {
                self.depth += 1;
                Flow::Jump(target)
            }
        }
    }

    fn movem(&mut self, size: Size, ea: Ea, mask: u16, to_regs: bool) -> Result<(), Stop> {
        let n = size.bytes();
        if let Ea::Pre(r) = ea {
            // Registers stored from a7 down to d0; bit 0 of the mask is a7.
            let mut addr = self.a[usize::from(r)];
            for i in 0..16u8 {
                if mask >> i & 1 != 0 {
                    let reg = 15 - i;
                    addr = addr.wrapping_sub(n);
                    let v = self.reg(reg);
                    self.write(addr, size, v)?;
                }
            }
            self.a[usize::from(r)] = addr;
            return Ok(());
        }
        let mut addr = match ea {
            Ea::Post(r) => self.a[usize::from(r)],
            _ => self.address(ea)?,
        };
        for reg in 0..16u8 {
            if mask >> reg & 1 == 0 {
                continue;
            }
            if to_regs {
                let v = self.read(addr, size)?;
                self.set_reg(reg, if size == Size::W { v as u16 as i16 as i32 as u32 } else { v });
            } else {
                let v = self.reg(reg);
                self.write(addr, size, v)?;
            }
            addr = addr.wrapping_add(n);
        }
        if let Ea::Post(r) = ea {
            self.a[usize::from(r)] = addr;
        }
        Ok(())
    }

    /// Table lookup and interpolate (CPU32 Reference Manual §4: TBLS / TBLU / TBLSN / TBLUN).
    /// Rounding to nearest is done as `+128 >> 8` on the interpolated difference [I: the
    /// manual's rounding table was not readable].
    fn tbl(&mut self, signed: bool, round: bool, size: Size, src: TblSrc, dx: u8) -> Result<(), Stop> {
        let x = self.d[usize::from(dx)];
        let frac = i64::from(x & 0xff);
        let ext = |v: u32| if signed { sext(v, size) } else { i64::from(v & size.mask()) };
        let (y0, y1) = match src {
            TblSrc::Table(ea) => {
                let base = self.address(ea)?;
                let at = base.wrapping_add(((x >> 8) & 0xff) * size.bytes());
                let y0 = self.read(at, size)?;
                let y1 = self.read(at.wrapping_add(size.bytes()), size)?;
                (ext(y0), ext(y1))
            }
            TblSrc::Regs(m, n) => (ext(self.d[usize::from(m)]), ext(self.d[usize::from(n)])),
        };
        let t = (y1 - y0) * frac;
        let keep_x = self.sr & X;
        self.sr &= !(N | Z | V | C);
        if round {
            let r = y0 + ((t + 128) >> 8);
            let v = r as u32 & size.mask();
            let d = &mut self.d[usize::from(dx)];
            *d = (*d & !size.mask()) | v;
            if v & size.msb() != 0 {
                self.sr |= N;
            }
            if v == 0 {
                self.sr |= Z;
            }
        } else {
            let r = y0 * 256 + t;
            let v = r as u32;
            self.d[usize::from(dx)] = v;
            let bits = (size.bytes() * 8 + 8).min(32);
            if v & (1 << (bits - 1)) != 0 && signed || (bits == 32 && v & 0x8000_0000 != 0) {
                self.sr |= N;
            }
            if v == 0 {
                self.sr |= Z;
            }
            if size == Size::L {
                let int = r >> 8;
                let fits = if signed { (-(1 << 23)..(1 << 23)).contains(&int) } else { (0..(1 << 24)).contains(&int) };
                if !fits {
                    self.sr |= V;
                }
            }
        }
        self.sr |= keep_x;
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
}
