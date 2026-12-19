//! The CPU an image's code is for, and what the code tools need from each: decoding, which
//! code is reachable, which instructions refer to an address and how, and what each call is
//! given.
//!
//! SH-2 code is read by scanning every even address ([`crate::analysis::code`], [`crate::analysis::maps`],
//! [`crate::analysis::flow`]): its fixed-size instructions and literal pools make that reliable. CPU32
//! instructions are 2 to 22 bytes long and data sits between routines, so here its code is
//! found by following it from the vector table ([`Code32`]): every instruction reached
//! through branches, calls and jumps whose targets the code shows. Code reached only through
//! a computed jump (a jump table) is not found; [`Code32::coverage`] says how much was.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::analysis::code::{CallSite, Value, alu};
use crate::cpu32::{self, Alu, Base, Ea, Op, Size, TblSrc, Unary};
use crate::{Image, Insn, Reg, sh};

/// A CPU family the code tools read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Arch {
    /// Renesas SH-2 / SH-2E (SH7055, SH7058).
    Sh2,
    /// Renesas SH-2A (SH7254R).
    Sh2a,
    /// Motorola CPU32 (MC68332 / MC68336 / MC68376).
    Cpu32,
}

impl Arch {
    pub fn name(self) -> &'static str {
        match self {
            Arch::Sh2 => "sh2",
            Arch::Sh2a => "sh2a",
            Arch::Cpu32 => "cpu32",
        }
    }

    /// From a CPU or chip name: "sh2", "sh2a", "cpu32", or a part such as "sh7058",
    /// "sh7254r", "mc68336".
    pub fn parse(s: &str) -> Option<Arch> {
        if let Some(c) = sh::Cpu::of_chip(s) {
            return Some(if c == sh::Cpu::Sh2a { Arch::Sh2a } else { Arch::Sh2 });
        }
        match s.to_ascii_lowercase().as_str() {
            "cpu32" | "mc68336" => Some(Arch::Cpu32),
            _ => None,
        }
    }

    pub fn decode(self, image: &Image, addr: u64) -> Option<Insn> {
        match self {
            Arch::Sh2 => sh::decode_as(image, addr, sh::Cpu::Sh2e),
            Arch::Sh2a => sh::decode_as(image, addr, sh::Cpu::Sh2a),
            Arch::Cpu32 => cpu32::decode(image, addr),
        }
    }

    pub fn disassemble(self, image: &Image, addr: u64, count: usize) -> Vec<Insn> {
        match self {
            Arch::Sh2 => sh::disassemble_as(image, addr, count, sh::Cpu::Sh2e),
            Arch::Sh2a => sh::disassemble_as(image, addr, count, sh::Cpu::Sh2a),
            Arch::Cpu32 => cpu32::disassemble(image, addr, count),
        }
    }

    /// A register's name: r0–r15 on SH-2; d0–d7, a0–a7 on CPU32.
    pub fn reg(self, r: Reg) -> String {
        match self {
            Arch::Cpu32 if r < 8 => format!("d{r}"),
            Arch::Cpu32 => format!("a{}", r - 8),
            _ => format!("r{r}"),
        }
    }
}

/// Instructions from `pc` decoded without an unknown one, up to `n`.
fn clean_run(arch: Arch, image: &Image, pc: u64, n: usize) -> usize {
    let mut a = pc;
    for k in 0..n {
        let Some(i) = arch.decode(image, a) else { return k };
        if i.text.starts_with("dc.") || i.text.contains("unknown") || i.text.contains('?') {
            return k;
        }
        a += u64::from(i.size);
    }
    n
}

/// The CPU an image is for, from its reset vector, and why. SH-2 parts start with the reset
/// PC then the stack pointer (on-chip RAM, 0xFFFFxxxx); CPU32 parts with the stack pointer
/// (24-bit RAM outside the image) then the reset PC. Either way the PC must point at code
/// that decodes. SH-2 and SH-2A share the layout: an SH-2A image is reported as SH-2 unless
/// its definition says otherwise.
pub fn detect(image: &Image) -> Option<(Arch, String)> {
    let b = image.base;
    let (w0, w1) = (image.u32(b)?, image.u32(b + 4)?);
    let code_at = |pc: u32| pc.is_multiple_of(2) && image.holds(u64::from(pc)) && u64::from(pc) >= b + 8;
    let sh = code_at(w0) && w1 >= 0xffff_0000;
    let m68 = code_at(w1 & crate::cpu32::ADDR_MASK) && w0 <= crate::cpu32::ADDR_MASK && w0 != 0 && !image.holds(u64::from(w0));
    let sh_run = if sh { clean_run(Arch::Sh2, image, u64::from(w0), 32) } else { 0 };
    let m68_run = if m68 { clean_run(Arch::Cpu32, image, u64::from(w1 & crate::cpu32::ADDR_MASK), 32) } else { 0 };
    if m68 && m68_run >= sh_run && m68_run >= 16 {
        Some((Arch::Cpu32, format!("vector table: stack pointer {w0:#x}, reset PC {:#x}; the code there decodes as CPU32", w1 & crate::cpu32::ADDR_MASK)))
    } else if sh && sh_run >= 16 {
        Some((Arch::Sh2, format!("vector table: reset PC {w0:#x}, stack pointer {w1:#x}; the code there decodes as SH-2")))
    } else {
        None
    }
}

// ---------------------------------------------------------------- CPU32 operands

/// How an instruction uses an operand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Use {
    Read,
    Write,
    /// Read and written (`addq`, `bset`, `add dn,<ea>`).
    Modify,
    /// Its address is taken (`lea`, `pea`), not its contents.
    Address,
    Call,
    Jump,
}

/// The effective addresses an instruction uses, and how, with their access size in bytes
/// (0 where it has none: an address taken, a jump).
pub fn operands(op: &Op) -> Vec<(Ea, Use, u8)> {
    use Use::*;
    let sz = |s: Size| s.bytes() as u8;
    match *op {
        Op::Move { size, src, dst } => vec![(src, Read, sz(size)), (dst, Write, sz(size))],
        Op::MoveA { size, src, reg } => vec![(src, Read, sz(size)), (Ea::A(reg), Write, 4)],
        Op::MoveToSr { src, .. } => vec![(src, Read, 2)],
        Op::MoveFromSr { dst, .. } => vec![(dst, Write, 2)],
        Op::MoveS { size, ea, to_mem, .. } => vec![(ea, if to_mem { Write } else { Read }, sz(size))],
        Op::MoveM { size, ea, to_regs, .. } => vec![(ea, if to_regs { Read } else { Write }, sz(size))],
        Op::Lea { src, reg } => vec![(src, Address, 0), (Ea::A(reg), Write, 4)],
        Op::Pea { src } => vec![(src, Address, 0)],
        Op::Alu { op: Alu::Cmp, size, ea, .. } => vec![(ea, Read, sz(size))],
        Op::Alu { size, ea, reg, to_ea, .. } => {
            if to_ea {
                vec![(Ea::D(reg), Read, sz(size)), (ea, Modify, sz(size))]
            } else {
                vec![(ea, Read, sz(size)), (Ea::D(reg), Modify, sz(size))]
            }
        }
        Op::AluA { op, size, ea, reg } => vec![(ea, Read, sz(size)), (Ea::A(reg), if op == Alu::Cmp { Read } else { Modify }, 4)],
        Op::AluI { op: Alu::Cmp, size, ea, .. } => vec![(ea, Read, sz(size))],
        Op::AluI { size, ea, .. } => vec![(ea, Modify, sz(size))],
        Op::Quick { size, ea, .. } => vec![(ea, Modify, sz(size))],
        Op::Unary { op: Unary::Tst, size, ea } => vec![(ea, Read, sz(size))],
        Op::Unary { op: Unary::Clr, size, ea } => vec![(ea, Write, sz(size))],
        Op::Unary { size, ea, .. } => vec![(ea, Modify, sz(size))],
        Op::Mul { ea, reg, .. } | Op::Div { ea, reg, .. } => vec![(ea, Read, 2), (Ea::D(reg), Modify, 4)],
        Op::MulL { ea, dl, dh, .. } => {
            let mut v = vec![(ea, Read, 4), (Ea::D(dl), Modify, 4)];
            v.extend(dh.map(|h| (Ea::D(h), Write, 4)));
            v
        }
        Op::DivL { ea, dq, dr, .. } => vec![(ea, Read, 4), (Ea::D(dq), Modify, 4), (Ea::D(dr), Modify, 4)],
        Op::ShiftReg { reg, size, .. } => vec![(Ea::D(reg), Modify, sz(size))],
        Op::ShiftMem { ea, .. } => vec![(ea, Modify, 2)],
        Op::Bit { op: cpu32::BitOp::Tst, ea, .. } => vec![(ea, Read, if matches!(ea, Ea::D(_)) { 4 } else { 1 })],
        Op::Bit { ea, .. } => vec![(ea, Modify, if matches!(ea, Ea::D(_)) { 4 } else { 1 })],
        Op::Scc { ea, .. } => vec![(ea, Write, 1)],
        Op::Jmp { ea } => vec![(ea, Jump, 0)],
        Op::Jsr { ea } => vec![(ea, Call, 0)],
        Op::Chk { size, ea, .. } => vec![(ea, Read, sz(size))],
        Op::Chk2 { size, ea, .. } => vec![(ea, Read, sz(size))],
        Op::Tas { ea } | Op::Nbcd { ea } => vec![(ea, Modify, 1)],
        Op::Tbl { size, src: TblSrc::Table(ea), dx, .. } => vec![(ea, Read, sz(size)), (Ea::D(dx), Modify, 4)],
        Op::Tbl { dx, .. } => vec![(Ea::D(dx), Modify, 4)],
        Op::MoveQ { reg, .. } | Op::Ext { reg, .. } | Op::ExtB { reg } | Op::Swap { reg } => vec![(Ea::D(reg), Write, 4)],
        Op::MoveC { to_ctrl: false, reg, .. } | Op::MoveUsp { to_usp: false, reg } => {
            vec![(if reg < 8 { Ea::D(reg) } else { Ea::A(reg - 8) }, Write, 4)]
        }
        Op::Exg { a, b } => [a, b].iter().map(|&r| (if r < 8 { Ea::D(r) } else { Ea::A(r - 8) }, Modify, 4)).collect(),
        Op::DBcc { reg, .. } => vec![(Ea::D(reg), Modify, 2)],
        Op::Link { reg, .. } | Op::Unlk { reg } => vec![(Ea::A(reg), Modify, 4)],
        _ => Vec::new(),
    }
}

/// A 24-bit CPU32 address.
fn bus(a: u32) -> u32 {
    a & crate::cpu32::ADDR_MASK
}

fn dreg(r: u8) -> Reg {
    r as Reg
}

fn areg(r: u8) -> Reg {
    (r + 8) as Reg
}

// ---------------------------------------------------------------- CPU32 code map

/// The CPU32 code reached from the vector table.
#[derive(Debug, Default)]
pub struct Code32 {
    /// Every instruction reached, by address: the operation and its length.
    pub ops: BTreeMap<u64, (Op, u8)>,
    /// Routine entries: exception vectors and call targets.
    pub entries: BTreeSet<u64>,
    /// Branch and jump targets inside routines.
    pub labels: BTreeSet<u64>,
    /// Calls and jumps whose target the code does not show, by address.
    pub computed: BTreeSet<u64>,
}

impl Code32 {
    /// Follow the code from every exception vector that points into the image, then from
    /// the code pointers it finds: words in tables of code addresses (task lists, dispatch
    /// tables) and addresses the code reached loads or pushes, wherever they point at code
    /// that decodes cleanly. Repeated until nothing new is found.
    pub fn reach(image: &Image) -> Code32 {
        let mut c = Code32::default();
        let low = image.base + 0x400.min(image.len() as u64);
        let mut todo: Vec<u64> = Vec::new();
        for v in 1..256u64 {
            if let Some(t) = image.u32(image.base + 4 * v).map(bus)
                && t % 2 == 0
                && image.holds(u64::from(t))
                && u64::from(t) >= low
            {
                c.entries.insert(u64::from(t));
                todo.push(u64::from(t));
            }
        }
        c.follow(image, todo);
        for _ in 0..16 {
            let (entries, inside) = c.pointer_seeds(image, low);
            if entries.is_empty() && inside.is_empty() {
                break;
            }
            // Code found inside a routine is not a label: the straight-line values before it
            // still hold.
            c.entries.extend(entries.iter().copied());
            c.follow(image, entries.into_iter().chain(inside).collect());
        }
        c
    }

    /// Code addresses not reached yet that the image points at: calls by absolute address
    /// found anywhere (with the code making them); 32-bit words outside the code in runs of at
    /// least three such words (a table of routines: task lists, dispatch
    /// tables), each pointing at code already reached or at straight-line code that decodes
    /// cleanly to a return; and routine entries (a `link` or a register save) whose address
    /// the code loads or pushes. Calibration data also holds tables of addresses, and data
    /// can decode as a few instructions: hence the run and the return.
    /// Returns (routine entries, code inside routines).
    fn pointer_seeds(&self, image: &Image, low: u64) -> (Vec<u64>, Vec<u64>) {
        let fresh = |t: u64| t.is_multiple_of(2) && t >= low && image.holds(t) && !self.ops.contains_key(&t) && !self.inside(t);
        let mut out = BTreeSet::new();
        let mut inside = BTreeSet::new();
        let end = image.base + image.len() as u64;
        let mut slot = image.base + 0x400.min(image.len() as u64);
        let target = |slot: u64| {
            let v = image.u32(slot)?;
            let t = u64::from(bus(v));
            (v >> 24 == 0 && t % 2 == 0 && t >= low && image.holds(t)).then_some(t)
        };
        let code = |t: u64| self.ops.contains_key(&t) || (fresh(t) && returns(image, t));
        while slot + 12 <= end {
            let run: Option<Vec<u64>> = (0..3).map(|k| target(slot + 4 * k).filter(|_| !self.inside(slot + 4 * k))).collect();
            if let Some(run) = run
                && run.iter().all(|&t| code(t))
            {
                out.extend(run.into_iter().filter(|&t| fresh(t)));
            }
            slot += 2;
        }
        // Calls by absolute address (`jsr $xxxxxx.l`: 4EB9 and a 24-bit address) anywhere:
        // the routine called, and the code making the call, when both decode as code that
        // returns.
        let mut at = image.base;
        while at + 6 <= end {
            if image.u16(at) == Some(0x4eb9)
                && !self.inside(at)
                && let Some(t) = target(at + 2)
                && (self.ops.contains_key(&t) || (fresh(t) && returns(image, t)))
                && returns(image, at)
            {
                if fresh(t) {
                    out.insert(t);
                }
                inside.insert(at);
            }
            at += 2;
        }
        for (op, _) in self.ops.values() {
            let t = match *op {
                Op::Lea { src, .. } | Op::Pea { src } => src.fixed(),
                Op::Move { src: Ea::Imm(v), size: Size::L, .. } | Op::MoveA { src: Ea::Imm(v), size: Size::L, .. } => Some(v),
                _ => None,
            };
            if let Some(t) = t.map(|t| u64::from(bus(t)))
                && fresh(t)
                && prologue(image, t)
            {
                out.insert(t);
            }
        }
        inside.retain(|a| !out.contains(a));
        (out.into_iter().collect(), inside.into_iter().collect())
    }

    /// Follow straight-line code, branches and calls from each address in `todo`.
    fn follow(&mut self, image: &Image, mut todo: Vec<u64>) {
        let c = self;
        while let Some(start) = todo.pop() {
            let mut a = start;
            loop {
                if c.ops.contains_key(&a) || !image.holds(a) {
                    break;
                }
                let Some((op, len)) = cpu32::decode_op(image, a as u32) else { break };
                if matches!(op, Op::Unknown { .. } | Op::LineA { .. } | Op::LineF { .. }) {
                    break;
                }
                c.ops.insert(a, (op, len));
                let next = a + u64::from(len);
                let go = |t: u32, set: &mut BTreeSet<u64>, todo: &mut Vec<u64>| {
                    let t = u64::from(bus(t));
                    if t % 2 == 0 && image.holds(t) {
                        set.insert(t);
                        todo.push(t);
                    }
                };
                match op {
                    Op::Bsr { target } => go(target, &mut c.entries, &mut todo),
                    Op::Jsr { ea } => match ea.fixed() {
                        Some(t) => go(t, &mut c.entries, &mut todo),
                        None => {
                            c.computed.insert(a);
                        }
                    },
                    Op::Bcc { cond: 0, target } => {
                        go(target, &mut c.labels, &mut todo);
                        break;
                    }
                    Op::Bcc { cond: 1, .. } => {}
                    Op::Bcc { target, .. } | Op::DBcc { target, .. } => go(target, &mut c.labels, &mut todo),
                    Op::Jmp { ea } => {
                        match ea.fixed() {
                            Some(t) => go(t, &mut c.labels, &mut todo),
                            None => {
                                c.computed.insert(a);
                            }
                        }
                        break;
                    }
                    Op::Rts | Op::Rte | Op::Rtr | Op::Rtd { .. } | Op::Illegal | Op::Stop { .. } | Op::LpStop { .. } => break,
                    _ => {}
                }
                a = next;
            }
        }
    }

    /// The routine `addr` lies in: the nearest entry at or before it.
    pub fn routine_of(&self, addr: u64) -> Option<u64> {
        self.entries.range(..=addr).next_back().copied()
    }

    /// Bytes of code reached, and routines.
    pub fn coverage(&self) -> (u64, usize) {
        (self.ops.values().map(|(_, n)| u64::from(*n)).sum(), self.entries.len())
    }

    /// Instructions in address order with the register values the straight-line code before
    /// each shows (state reset at every routine entry and label, and after every end of
    /// straight-line code), calling `f` with each instruction and the state before it.
    fn walk(&self, mut f: impl FnMut(u64, &Op, u8, &Track)) {
        let mut st = Track::default();
        let mut prev_end = None;
        for (&a, &(op, len)) in &self.ops {
            if self.entries.contains(&a) || self.labels.contains(&a) || prev_end != Some(a) {
                st = Track::default();
            }
            f(a, &op, len, &st);
            st.step(&op);
            prev_end = if ends(&op) { None } else { Some(a + u64::from(len)) };
        }
    }

    /// The instructions that refer to `addr` (a 24-bit address; 16-bit absolute forms sign-
    /// extend into the top of the space), and how; also through an address register whose
    /// value the straight-line code shows, and PC-relative and indexed table bases. With
    /// `size`, any access overlapping `addr..addr+size` counts.
    pub fn references(&self, image: &Image, addr: u32, size: u8) -> Vec<Ref32> {
        let addr = bus(addr);
        let hit = |a: u32, n: u8| {
            let a = bus(a);
            let n = u32::from(n.max(1));
            a < addr + u32::from(size.max(1)) && addr < a + n
        };
        let mut out = Vec::new();
        self.walk(|at, op, _, st| {
            for (ea, u, n) in operands(op) {
                let (target, how) = match ea {
                    Ea::AbsW(a) | Ea::AbsL(a) => (Some(a), Addressing::Absolute),
                    Ea::Pc(a) => (Some(a), Addressing::PcRelative),
                    Ea::Ind(r) | Ea::Post(r) => (st.konst(areg(r)), Addressing::AddressRegister),
                    Ea::Pre(r) => (st.konst(areg(r)).map(|v| v.wrapping_sub(u32::from(n))), Addressing::AddressRegister),
                    Ea::Disp(r, d) => (st.konst(areg(r)).map(|v| v.wrapping_add(d as u32)), Addressing::Displacement),
                    Ea::Index { base: Base::Pc(p), disp, indirect: None, .. } => (Some(p.wrapping_add(disp as u32)), Addressing::IndexedPc),
                    Ea::Index { base: Base::A(r), disp, indirect: None, .. } => {
                        (st.konst(areg(r)).map(|v| v.wrapping_add(disp as u32)), Addressing::IndexedRegister)
                    }
                    Ea::Index { base: Base::None, disp, indirect: None, .. } => (Some(disp as u32), Addressing::IndexedAbsolute),
                    Ea::Imm(v) if bus(v) == addr && v > 0xff => (Some(v), Addressing::Immediate),
                    _ => continue,
                };
                let Some(t) = target else { continue };
                let matches = if how.is_indexed() || n == 0 { bus(t) == addr } else { hit(t, n) };
                if matches {
                    let u = if how == Addressing::Immediate { Use::Address } else { u };
                    // What a plain store puts there, when the code before it shows.
                    let stored = match (*op, u) {
                        (Op::Move { src, .. }, Use::Write) => st.clone().read(src, n),
                        (Op::Unary { op: Unary::Clr, .. }, Use::Write) => Some(Value::Const { value: 0 }),
                        _ => None,
                    };
                    out.push(Ref32 { at, routine: self.routine_of(at), how: u, size: n, mode: how, text: op.to_string(), stored });
                }
            }
        });
        // Pointers to it in data: 32-bit words holding the address, outside the code reached.
        let mut slot = image.base;
        let end = image.base + image.len() as u64;
        while slot + 4 <= end {
            if image.u32(slot).is_some_and(|v| v == addr || v == (addr | 0xff00_0000)) && !self.inside(slot) {
                out.push(Ref32 {
                    at: slot,
                    routine: None,
                    how: Use::Address,
                    size: 4,
                    mode: Addressing::Pointer,
                    text: format!("dc.l ${addr:x}"),
                    stored: None,
                });
            }
            slot += 2;
        }
        out
    }

    /// The tables this code looks up, found two ways: routines most of whose calls pass a
    /// pointer into the image's data in the same register (lookup routines), each distinct
    /// pointer a table, with the call's other constants and the RAM values passed; and `tbl`
    /// instructions reading a table in memory.
    pub fn find_tables(&self, image: &Image) -> (Vec<LookupRoutine>, Vec<TableUse>) {
        let reg = |r: Reg| Arch::Cpu32.reg(r);
        let calls = self.call_sites();
        // A pointer into the image's data (not code, not the vector table) among a call's registers.
        let data_ptr =
            |v: &Value| v.constant().map(u64::from).filter(|&p| image.holds(p) && p >= cpu32::VECTORS_END && !self.inside(p) && !self.entries.contains(&p));
        // Lookup routines: most of their calls carry a data pointer in the same register.
        let mut per: BTreeMap<u64, (usize, BTreeMap<Reg, usize>)> = BTreeMap::new();
        for s in &calls {
            let Some(t) = s.target else { continue };
            let e = per.entry(t).or_default();
            e.0 += 1;
            for (&r, v) in &s.regs {
                if data_ptr(v).is_some() {
                    *e.1.entry(r).or_default() += 1;
                }
            }
        }
        let lookups: BTreeMap<u64, (Reg, usize, usize)> = per
            .into_iter()
            .filter_map(|(t, (all, regs))| {
                let (r, n) = regs.into_iter().max_by_key(|x| x.1)?;
                (n >= 2 && 2 * n > all).then_some((t, (r, n, all)))
            })
            .collect();
        let mut found: BTreeMap<(u64, String), TableUse> = BTreeMap::new();
        for s in &calls {
            let Some(&(table_reg, _, _)) = s.target.and_then(|t| lookups.get(&t)) else { continue };
            let Some(data) = s.regs.get(&table_reg).and_then(data_ptr) else { continue };
            let how = format!("routine {:#x} with the table in {}", s.target.unwrap_or(0), reg(table_reg));
            let f = found.entry((data, how.clone())).or_insert_with(|| TableUse::new(data, how, None));
            f.sites.push(s.at);
            for (&r, v) in s.regs.iter().filter(|(r, _)| **r != table_reg) {
                match v {
                    Value::Mem { .. } => {
                        f.inputs.insert(format!("{}={}", reg(r), v.describe()));
                    }
                    Value::Const { value } => {
                        // Another pointer to a rising run is an axis; small numbers are sizes.
                        match data_ptr(v).and_then(|p| crate::rising(image, p, 32).filter(|x| x.values.len() >= 4)) {
                            Some(x) if f.axes.len() < 2 && !f.axes.iter().any(|(_, y)| y.addr == x.addr) => f.axes.push((reg(r), x)),
                            _ => {
                                f.constants.insert(format!("{}={value:#x}", reg(r)));
                            }
                        }
                    }
                }
            }
            for (o, (_, v)) in &s.stack {
                if matches!(v, Value::Mem { .. }) {
                    f.inputs.insert(format!("sp+{o}={}", v.describe()));
                }
            }
        }
        for t in self.tbl_lookups() {
            let how = format!("{} instruction", if t.signed { "tbls" } else { "tblu" });
            let f = found.entry((u64::from(t.table), how.clone())).or_insert_with(|| TableUse::new(u64::from(t.table), how, Some(t.element)));
            f.sites.push(t.at);
        }
        let routines = lookups.into_iter().map(|(routine, (r, with_table, calls))| LookupRoutine { routine, register: reg(r), with_table, calls }).collect();
        (routines, found.into_values().collect())
    }

    /// Every `tbl` instruction whose table address the code shows (absolute, PC-relative, or
    /// an address register the straight-line code set).
    fn tbl_lookups(&self) -> Vec<TblLookup> {
        let mut out = Vec::new();
        self.walk(|at, op, _, st| {
            let Op::Tbl { signed, size, src: TblSrc::Table(ea), .. } = *op else { return };
            let table = match ea {
                _ if ea.fixed().is_some() => ea.fixed(),
                Ea::Ind(r) => st.konst(areg(r)),
                Ea::Disp(r, d) => st.konst(areg(r)).map(|b| b.wrapping_add(d as u32)),
                Ea::Index { base: Base::Pc(p), disp, indirect: None, .. } => Some(p.wrapping_add(disp as u32)),
                Ea::Index { base: Base::A(r), disp, indirect: None, .. } => st.konst(areg(r)).map(|b| b.wrapping_add(disp as u32)),
                _ => None,
            };
            if let Some(t) = table {
                out.push(TblLookup { at, routine: self.routine_of(at), table: bus(t), element: size.bytes() as u8, signed, text: op.to_string() });
            }
        });
        out
    }

    /// The `n` instructions reached after `at`, in address order.
    pub fn after(&self, at: u64, n: usize) -> Vec<String> {
        self.ops.range(at + 1..).take(n).map(|(a, (op, _))| format!("{a:#x}: {op}")).collect()
    }

    /// Whether `addr` is inside an instruction reached.
    pub fn inside(&self, addr: u64) -> bool {
        self.ops.range(..=addr).next_back().is_some_and(|(&a, &(_, n))| addr < a + u64::from(n))
    }

    /// Every call whose target the code shows, with the values the straight-line code before
    /// it gives its registers and the stack (offsets from the stack pointer at the call: +0
    /// is the last value pushed).
    pub fn call_sites(&self) -> Vec<CallSite> {
        let mut out = Vec::new();
        self.walk(|at, op, _, st| {
            let target = match *op {
                Op::Bsr { target } => Some(u64::from(bus(target))),
                Op::Jsr { ea } => ea.fixed().map(|t| u64::from(bus(t))).or_else(|| match ea {
                    Ea::Ind(r) => st.konst(areg(r)).map(|v| u64::from(bus(v))),
                    _ => None,
                }),
                _ => return,
            };
            let stack = st.stack.iter().map(|(&o, &v)| (o - st.sp, v)).filter(|(o, _)| *o >= 0).collect();
            out.push(CallSite { at, target, regs: st.regs.clone(), stack });
        });
        out
    }
}

/// Where CPU32 code refers to an address.
#[derive(Debug, Clone, Serialize)]
pub struct Ref32 {
    pub at: u64,
    pub routine: Option<u64>,
    pub how: Use,
    /// Access size in bytes (0: an address taken or a jump).
    pub size: u8,
    pub mode: Addressing,
    pub text: String,
    /// For a plain store: the value stored, when the straight-line code before it shows.
    pub stored: Option<Value>,
}

/// How a CPU32 reference reaches the address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Addressing {
    /// The address is written in the instruction.
    #[serde(rename = "absolute")]
    Absolute,
    /// Relative to the program counter.
    #[serde(rename = "pc-relative")]
    PcRelative,
    /// An address register holding it, as the straight-line code before it shows (`(an)`,
    /// `(an)+`, `-(an)`).
    #[serde(rename = "through an address register")]
    AddressRegister,
    /// An address register the code shows, plus a displacement.
    #[serde(rename = "address register + displacement")]
    Displacement,
    /// The base of an indexed table, relative to the program counter.
    #[serde(rename = "indexed table (pc-relative base)")]
    IndexedPc,
    /// The base of an indexed table, in an address register the code shows.
    #[serde(rename = "indexed table (register base)")]
    IndexedRegister,
    /// The base of an indexed table, written in the instruction.
    #[serde(rename = "indexed table (absolute base)")]
    IndexedAbsolute,
    /// An immediate operand holding the address (above 0xff): the address taken.
    #[serde(rename = "immediate")]
    Immediate,
    /// A 32-bit word in data, outside the code reached, holding the address.
    #[serde(rename = "data word (a pointer)")]
    Pointer,
}

impl Addressing {
    /// The base of an indexed table: only its exact address counts.
    fn is_indexed(self) -> bool {
        matches!(self, Addressing::IndexedPc | Addressing::IndexedRegister | Addressing::IndexedAbsolute)
    }
}

/// A `tbl` instruction reading a table in memory.
#[derive(Debug, Clone, Serialize)]
struct TblLookup {
    pub at: u64,
    pub routine: Option<u64>,
    /// The table's first entry.
    pub table: u32,
    /// Bytes per entry.
    pub element: u8,
    pub signed: bool,
    pub text: String,
}

/// A table some CPU32 code looks up ([`Code32::find_tables`]).
#[derive(Debug, Clone, Serialize)]
pub struct TableUse {
    pub data: u64,
    /// How: through a routine (`routine 0x… with the table in a0`) or a `tbl` instruction.
    pub how: String,
    /// Where it is looked up.
    pub sites: Vec<u64>,
    /// The calls' other constants (often a row length or a scale): `d1=0x10`.
    pub constants: BTreeSet<String>,
    /// The RAM values passed (the values looked up).
    pub inputs: BTreeSet<String>,
    /// Arguments pointing at a rising run (a stored axis): register, the run.
    pub axes: Vec<(String, crate::Rising)>,
    /// Bytes per entry, from a `tbl` instruction.
    pub element: Option<u8>,
}

impl TableUse {
    fn new(data: u64, how: String, element: Option<u8>) -> Self {
        TableUse { data, how, sites: Vec::new(), constants: BTreeSet::new(), inputs: BTreeSet::new(), axes: Vec::new(), element }
    }
}

/// A routine most of whose calls pass a pointer into the image's data in one register.
#[derive(Debug, Clone, Serialize)]
pub struct LookupRoutine {
    pub routine: u64,
    pub register: String,
    /// Calls passing a table, and all its calls.
    pub with_table: usize,
    pub calls: usize,
}

/// The first instructions at `t` decode as CPU32 code: no unknown instruction, no all-zero
/// or all-one words (erased or zeroed data decodes as `ori.b #0,d0`), until a return or a jump
/// or for 12 instructions.
fn looks_like_code(image: &Image, t: u64) -> bool {
    let mut a = t;
    for _ in 0..12 {
        if matches!(image.u16(a), Some(0) | Some(0xffff) | None) {
            return false;
        }
        let Some((op, len)) = cpu32::decode_op(image, a as u32) else { return false };
        if matches!(op, Op::Unknown { .. } | Op::LineA { .. } | Op::LineF { .. } | Op::Illegal | Op::Reset | Op::Stop { .. } | Op::Bkpt { .. }) {
            return false;
        }
        if ends(&op) {
            return true;
        }
        a += u64::from(len);
    }
    true
}

/// Straight-line code at `t` decodes cleanly (as [`looks_like_code`]) until a return, within
/// 200 instructions.
fn returns(image: &Image, t: u64) -> bool {
    let mut a = t;
    for _ in 0..200 {
        if matches!(image.u16(a), Some(0) | Some(0xffff) | None) {
            return false;
        }
        let Some((op, len)) = cpu32::decode_op(image, a as u32) else { return false };
        match op {
            Op::Unknown { .. } | Op::LineA { .. } | Op::LineF { .. } | Op::Illegal | Op::Reset | Op::Stop { .. } | Op::Bkpt { .. } => return false,
            Op::Rts | Op::Rte | Op::Rtd { .. } | Op::Rtr => return true,
            Op::Jmp { .. } | Op::Bcc { cond: 0, .. } => return true,
            _ => {}
        }
        a += u64::from(len);
    }
    false
}

/// A routine's usual first instruction: `link`, or `movem.l` of registers to the stack.
fn prologue(image: &Image, t: u64) -> bool {
    matches!(cpu32::decode_op(image, t as u32), Some((Op::Link { .. } | Op::MoveM { ea: Ea::Pre(7), to_regs: false, .. }, _))) && looks_like_code(image, t)
}

fn ends(op: &Op) -> bool {
    matches!(op, Op::Bcc { cond: 0, .. } | Op::Jmp { .. } | Op::Rts | Op::Rte | Op::Rtr | Op::Rtd { .. } | Op::Illegal | Op::Stop { .. } | Op::LpStop { .. })
}

/// Register and stack values along straight-line CPU32 code.
#[derive(Debug, Clone, Default)]
struct Track {
    regs: BTreeMap<Reg, Value>,
    /// Stack slots by offset from the stack pointer at the start: (bytes, value).
    stack: BTreeMap<i32, (u8, Value)>,
    /// Stack pointer (a7) relative to the start.
    sp: i32,
}

impl Track {
    fn konst(&self, r: Reg) -> Option<u32> {
        self.regs.get(&r).and_then(Value::constant)
    }

    fn set(&mut self, r: Reg, v: Option<Value>) {
        match v {
            Some(v) => {
                self.regs.insert(r, v);
            }
            None => {
                self.regs.remove(&r);
            }
        }
    }

    /// The value an operand reads, when the code shows it.
    fn read(&mut self, ea: Ea, n: u8) -> Option<Value> {
        let mem = |a: u32| Some(Value::Mem { addr: bus(a), size: n, shift: 0, keep: None });
        match ea {
            Ea::Imm(v) => Some(Value::Const { value: v }),
            Ea::D(r) => self.regs.get(&dreg(r)).copied(),
            Ea::A(r) => self.regs.get(&areg(r)).copied(),
            Ea::AbsW(a) | Ea::AbsL(a) | Ea::Pc(a) => mem(a),
            Ea::Ind(7) | Ea::Disp(7, _) => {
                let off = self.sp + if let Ea::Disp(_, d) = ea { d } else { 0 };
                self.stack.get(&off).map(|s| s.1)
            }
            Ea::Post(7) => {
                let v = self.stack.get(&self.sp).map(|s| s.1);
                self.sp += i32::from(n.max(2));
                v
            }
            Ea::Ind(r) => self.konst(areg(r)).and_then(mem),
            Ea::Post(r) => {
                let v = self.konst(areg(r)).and_then(mem);
                self.add(areg(r), i32::from(n));
                v
            }
            Ea::Disp(r, d) => self.konst(areg(r)).and_then(|b| mem(b.wrapping_add(d as u32))),
            Ea::Pre(r) => {
                self.add(areg(r), -i32::from(n));
                None
            }
            _ => None,
        }
    }

    /// Store `v` to an operand.
    /// (A byte or word written to a data register is taken as the register's value: the
    /// part the code goes on to use.)
    fn write(&mut self, ea: Ea, n: u8, v: Option<Value>) {
        match ea {
            Ea::D(r) => self.set(dreg(r), v),
            Ea::A(r) => {
                if r == 7 {
                    self.sp = 0;
                    self.stack.clear();
                }
                self.set(areg(r), v);
            }
            Ea::Pre(7) => {
                self.sp -= i32::from(n.max(2));
                self.put(self.sp, n, v);
            }
            Ea::Ind(7) => self.put(self.sp, n, v),
            Ea::Disp(7, d) => self.put(self.sp + d, n, v),
            Ea::Pre(r) => self.add(areg(r), -i32::from(n)),
            Ea::Post(r) => self.add(areg(r), i32::from(n)),
            _ => {}
        }
    }

    fn put(&mut self, off: i32, n: u8, v: Option<Value>) {
        match v {
            Some(v) => {
                self.stack.insert(off, (n, v));
            }
            None => {
                self.stack.remove(&off);
            }
        }
    }

    fn add(&mut self, r: Reg, imm: i32) {
        if r == areg(7) {
            self.sp += imm;
            return;
        }
        let v = self.konst(r).map(|c| Value::Const { value: c.wrapping_add(imm as u32) });
        self.set(r, v);
    }

    fn step(&mut self, op: &Op) {
        match *op {
            Op::MoveQ { value, reg } => self.set(dreg(reg), Some(Value::Const { value })),
            Op::Move { size, src, dst } => {
                let n = size.bytes() as u8;
                let v = self.read(src, n);
                self.write(dst, n, v);
            }
            Op::MoveA { size, src, reg } => {
                let v = self.read(src, size.bytes() as u8).map(|v| match (v, size) {
                    (Value::Const { value }, Size::W) => Value::Const { value: value as u16 as i16 as i32 as u32 },
                    (v, _) => v,
                });
                if reg == 7 {
                    self.sp = 0;
                    self.stack.clear();
                }
                self.set(areg(reg), v);
            }
            Op::Lea { src, reg } => {
                let v = match src {
                    _ if src.fixed().is_some() => src.fixed().map(|value| Value::Const { value }),
                    Ea::Disp(7, d) if reg == 7 => {
                        self.sp += d;
                        return;
                    }
                    Ea::Disp(r, d) => self.konst(areg(r)).map(|b| Value::Const { value: bus(b.wrapping_add(d as u32)) }),
                    Ea::Ind(r) => self.konst(areg(r)).map(|value| Value::Const { value }),
                    _ => None,
                };
                self.set(areg(reg), v);
            }
            Op::Pea { src } => {
                let v = match src {
                    _ if src.fixed().is_some() => src.fixed().map(|value| Value::Const { value }),
                    Ea::Disp(r, d) => self.konst(areg(r)).map(|b| Value::Const { value: bus(b.wrapping_add(d as u32)) }),
                    _ => None,
                };
                self.sp -= 4;
                self.put(self.sp, 4, v);
            }
            Op::Unary { op: Unary::Clr, size, ea } => self.write(ea, size.bytes() as u8, Some(Value::Const { value: 0 })),
            Op::Quick { add, data, ea, .. } => match ea {
                Ea::A(r) => self.add(areg(r), if add { data as i32 } else { -(data as i32) }),
                Ea::D(r) => self.add(dreg(r), if add { data as i32 } else { -(data as i32) }),
                _ => {}
            },
            Op::AluA { op: op @ (Alu::Add | Alu::Sub), ea: Ea::Imm(v), reg, size } => {
                let v = if size == Size::W { v as u16 as i16 as i32 } else { v as i32 };
                self.add(areg(reg), if op == Alu::Add { v } else { -v });
            }
            Op::Alu { op, size: Size::L, ea, reg, to_ea: false } if op != Alu::Cmp => {
                let src = self.read(ea, 4).and_then(|v| v.constant());
                let aop = match op {
                    Alu::Add => crate::AluOp::Add,
                    Alu::Sub => crate::AluOp::Sub,
                    Alu::And => crate::AluOp::And,
                    Alu::Or => crate::AluOp::Or,
                    Alu::Eor => crate::AluOp::Xor,
                    Alu::Cmp => crate::AluOp::Other,
                };
                let v = alu(aop, self.konst(dreg(reg)), src).map(|value| Value::Const { value });
                self.set(dreg(reg), v);
            }
            Op::Bsr { .. } | Op::Jsr { .. } => {
                // The callee may use d0, d1, a0 and a1 freely (the usual 68k convention).
                for r in [dreg(0), dreg(1), areg(0), areg(1)] {
                    self.regs.remove(&r);
                }
            }
            Op::Link { reg, disp } => {
                self.sp -= 4;
                self.set(areg(reg), None);
                self.sp += disp;
            }
            Op::Unlk { .. } => {
                self.sp = 0;
                self.stack.clear();
            }
            _ => {
                for (ea, u, n) in operands(op) {
                    match (ea, u) {
                        (Ea::D(_) | Ea::A(_), Use::Write | Use::Modify) => self.write(ea, n, None),
                        (Ea::Pre(_) | Ea::Post(_), _) => {
                            let _ = self.read(ea, n);
                        }
                        _ => {}
                    }
                }
            }
        }
    }
}
