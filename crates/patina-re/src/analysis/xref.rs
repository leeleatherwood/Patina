//! Cross-references: every instruction that reads, writes or takes the address of a location
//! (RAM, calibration, a chip register), and every call to a routine, with the routine each
//! sits in. The SH-2E from `flow::index` (RAM, through pointers and GBR), `code::references`
//! (literal pools) and `code::call_sites`; the CPU32 from its own walk of the code, which
//! follows address registers loaded with constants.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::{
    Effect, Image,
    analysis::code,
    analysis::flow,
    cpu32::{self, Alu, Base, BitOp, Ea, Op, Size, Unary},
    sh,
};

/// How an instruction uses the location.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    Read,
    Write,
    ReadWrite,
    /// Its address taken (loaded into a register, pushed, or held in a literal pool).
    Address,
    Call,
    Jump,
}

/// One instruction's use of the location.
#[derive(Debug, Clone, Serialize)]
pub struct Xref {
    pub at: u64,
    pub access: Access,
    /// The address the instruction reaches (or the table base, for an indexed access).
    pub addr: u32,
    /// Bytes it reads or writes there (0: no access, an address or a call).
    pub size: u32,
    /// How the address is formed when not written in the instruction: `a2 = 0xffa000`,
    /// `indexed`, `r1 (literal pool)`, `gbr`, a pointer passed by a caller.
    pub via: Option<String>,
    /// The routine the instruction belongs to, when the walk reached it from an entry point.
    pub routine: Option<u64>,
    /// Reached by following the code from its entry points; false: found only by decoding
    /// the image straight through (it may be data that decodes as an instruction).
    pub reached: bool,
    pub text: String,
    /// At a call: registers (and stack slots) with a value known there.
    pub known: Vec<String>,
}

// ------------------------------------------------------------------------------ CPU32

/// One instruction the walk reached.
#[derive(Debug, Clone)]
struct Insn32 {
    op: Op,
    size: u8,
    routine: u32,
    /// (address, bytes, access, register it was reached through, indexed).
    refs: Vec<(u32, u32, Access, Option<u8>, bool)>,
    /// At calls: registers 0–15 with a known value.
    known: Vec<(u8, u32)>,
}

/// The code of a CPU32 image as a walk from its entry points finds it.
#[derive(Debug, Default)]
pub struct Code32 {
    insns: BTreeMap<u32, Insn32>,
    pub routines: BTreeSet<u32>,
    /// Constants the code loads into a register or pushes (lea, movea, move.l #, pea): a
    /// routine passed to a scheduler is one of these.
    constants: BTreeSet<u32>,
}

#[derive(Debug, Clone, Copy, Default)]
struct Regs {
    d: [Option<u32>; 8],
    a: [Option<u32>; 8],
}

impl Regs {
    fn get(&self, r: u8) -> Option<u32> {
        if r < 8 { self.d[r as usize] } else { self.a[r as usize - 8] }
    }
    fn set(&mut self, r: u8, v: Option<u32>) {
        if r < 8 {
            self.d[r as usize] = v;
        } else if r < 15 {
            self.a[r as usize - 8] = v;
        }
    }
    /// After a call: d0–d1 and a0–a1 are the callee's to use.
    fn call(&mut self) {
        self.d[0] = None;
        self.d[1] = None;
        self.a[0] = None;
        self.a[1] = None;
    }
}

const ADDR: u32 = crate::cpu32::ADDR_MASK;

fn reg_name(r: u8) -> String {
    if r < 8 {
        format!("d{r}")
    } else if r == 15 {
        "sp".into()
    } else {
        format!("a{}", r - 8)
    }
}

/// The memory operands of an instruction: (operand, bytes, access).
fn operands(op: &Op) -> Vec<(Ea, u32, Access)> {
    use Access::*;
    let b = |s: Size| s.bytes();
    let mut v = match *op {
        Op::Move { size, src, dst } => vec![(src, b(size), Read), (dst, b(size), Write)],
        Op::MoveA { size, src, .. } => vec![(src, b(size), Read)],
        Op::MoveToSr { src, .. } => vec![(src, 2, Read)],
        Op::MoveFromSr { dst, .. } => vec![(dst, 2, Write)],
        Op::MoveS { size, ea, to_mem, .. } => vec![(ea, b(size), if to_mem { Write } else { Read })],
        Op::MoveM { size, ea, mask, to_regs } => vec![(ea, b(size) * mask.count_ones(), if to_regs { Read } else { Write })],
        Op::MoveP { size, areg, disp, to_mem, .. } => vec![(Ea::Disp(areg, disp), b(size) * 2, if to_mem { Write } else { Read })],
        Op::Lea { src, .. } | Op::Pea { src } => vec![(src, 0, Address)],
        Op::Alu { size, ea, to_ea, .. } => vec![(ea, b(size), if to_ea { ReadWrite } else { Read })],
        Op::AluA { size, ea, .. } => vec![(ea, b(size), Read)],
        Op::AluI { op, size, ea, .. } => vec![(ea, b(size), if op == Alu::Cmp { Read } else { ReadWrite })],
        Op::Quick { size, ea, .. } => vec![(ea, b(size), ReadWrite)],
        Op::AddX { size, src, dst, mem: true, .. } => vec![(Ea::Pre(src), b(size), Read), (Ea::Pre(dst), b(size), ReadWrite)],
        Op::Bcd { src, dst, mem: true, .. } => vec![(Ea::Pre(src), 1, Read), (Ea::Pre(dst), 1, ReadWrite)],
        Op::Cmpm { size, src, dst } => vec![(Ea::Post(src), b(size), Read), (Ea::Post(dst), b(size), Read)],
        Op::Unary { op, size, ea } => vec![(
            ea,
            b(size),
            match op {
                Unary::Clr => Write,
                Unary::Tst => Read,
                _ => ReadWrite,
            },
        )],
        Op::Mul { ea, .. } | Op::Div { ea, .. } => vec![(ea, 2, Read)],
        Op::MulL { ea, .. } | Op::DivL { ea, .. } => vec![(ea, 4, Read)],
        Op::Chk { size, ea, .. } => vec![(ea, b(size), Read)],
        Op::Chk2 { size, ea, .. } => vec![(ea, b(size) * 2, Read)],
        Op::ShiftMem { ea, .. } => vec![(ea, 2, ReadWrite)],
        Op::Bit { op, ea, .. } => vec![(ea, 1, if op == BitOp::Tst { Read } else { ReadWrite })],
        Op::Scc { ea, .. } => vec![(ea, 1, Write)],
        Op::Tas { ea } | Op::Nbcd { ea } => vec![(ea, 1, ReadWrite)],
        Op::Tbl { size, src: cpu32::TblSrc::Table(ea), .. } => vec![(ea, b(size) * 2, Read)],
        Op::Jsr { ea } => vec![(ea, 0, Call)],
        Op::Jmp { ea } => vec![(ea, 0, Jump)],
        _ => Vec::new(),
    };
    v.retain(|o| o.0.is_mem());
    v
}

/// The address an operand reaches with the registers as known: (address, register, indexed).
fn reach(ea: &Ea, bytes: u32, r: &Regs) -> Option<(u32, Option<u8>, bool)> {
    let a = |n: u8| if n == 7 { None } else { r.a[n as usize] };
    Some(match *ea {
        Ea::AbsW(_) | Ea::AbsL(_) | Ea::Pc(_) => (ea.fixed()?, None, false),
        Ea::Ind(n) | Ea::Post(n) => (a(n)?, Some(n + 8), false),
        Ea::Pre(n) => (a(n)?.wrapping_sub(bytes.max(1)) & ADDR, Some(n + 8), false),
        Ea::Disp(n, d) => (a(n)?.wrapping_add(d as u32) & ADDR, Some(n + 8), false),
        Ea::Index { base, disp, index, indirect: None } => {
            let (b, via) = match base {
                Base::A(n) => (a(n)?, Some(n + 8)),
                Base::Pc(p) => (p, None),
                Base::None => (0, None),
            };
            (b.wrapping_add(disp as u32) & ADDR, via, index.is_some())
        }
        _ => return None,
    })
}

/// Ops after which the data registers are as they were (except as `step` sets them).
fn keeps_data_regs(op: &Op) -> bool {
    let not_d = |ea: &Ea| !matches!(ea, Ea::D(_));
    match op {
        Op::Move { dst, .. } => not_d(dst),
        Op::Alu { op, to_ea, .. } => *to_ea || *op == Alu::Cmp,
        Op::AluI { op, ea, .. } => *op == Alu::Cmp || not_d(ea),
        Op::Quick { ea, .. } | Op::Scc { ea, .. } => not_d(ea),
        Op::Unary { op, ea, .. } => *op == Unary::Tst || not_d(ea),
        Op::Bit { op, ea, .. } => *op == BitOp::Tst || not_d(ea),
        Op::MoveM { to_regs, .. } => !to_regs,
        Op::MoveA { .. }
        | Op::AluA { .. }
        | Op::Lea { .. }
        | Op::Pea { .. }
        | Op::Bcc { .. }
        | Op::Bsr { .. }
        | Op::Jsr { .. }
        | Op::Jmp { .. }
        | Op::Nop
        | Op::Link { .. }
        | Op::Unlk { .. }
        | Op::MoveToSr { .. }
        | Op::Cmpm { .. }
        | Op::Chk { .. }
        | Op::Chk2 { .. }
        | Op::ShiftMem { .. }
        | Op::Trap { .. }
        | Op::Stop { .. }
        | Op::Rts
        | Op::Rte => true,
        _ => false,
    }
}

/// The registers after `op`. A long word read from an absolute address in the image is known:
/// the flash does not change under the code.
fn step(image: &Image, op: &Op, r: &mut Regs) {
    let rom = |ea: &Ea| ea.fixed().filter(|&a| image.holds(u64::from(a)) && image.holds(u64::from(a) + 3)).and_then(|a| image.u32(u64::from(a)));
    let before = *r;
    if !keeps_data_regs(op) {
        r.d = [None; 8];
    }
    for (ea, bytes, _) in operands(op) {
        match ea {
            Ea::Post(n) if n != 7 => r.a[n as usize] = before.a[n as usize].map(|v| v.wrapping_add(bytes.max(1)) & ADDR),
            Ea::Pre(n) if n != 7 => r.a[n as usize] = before.a[n as usize].map(|v| v.wrapping_sub(bytes.max(1)) & ADDR),
            _ => {}
        }
    }
    match *op {
        Op::Lea { src, reg } => r.a[reg as usize] = reach(&src, 0, &before).filter(|x| !x.2).map(|x| x.0),
        Op::MoveA { size, src, reg } => {
            r.a[reg as usize] = match src {
                Ea::Imm(v) if size == Size::L => Some(v & ADDR),
                Ea::Imm(v) => Some(v as u16 as i16 as i32 as u32 & ADDR),
                Ea::A(s) if size == Size::L => before.a[s as usize],
                Ea::D(s) if size == Size::L => before.d[s as usize].map(|v| v & ADDR),
                ea if size == Size::L => rom(&ea).map(|v| v & ADDR),
                _ => None,
            }
        }
        Op::MoveQ { value, reg } => r.d[reg as usize] = Some(value),
        Op::Move { size: Size::L, src: Ea::Imm(v), dst: Ea::D(d) } => r.d[d as usize] = Some(v),
        Op::Move { size: Size::L, src: Ea::D(s), dst: Ea::D(d) } => r.d[d as usize] = before.d[s as usize],
        Op::Move { size: Size::L, src: Ea::A(s), dst: Ea::D(d) } => r.d[d as usize] = before.a[s as usize],
        Op::Move { size: Size::L, src, dst: Ea::D(d) } if rom(&src).is_some() => r.d[d as usize] = rom(&src),
        Op::Quick { add, data, ea: Ea::A(n), .. } => {
            r.a[n as usize] = before.a[n as usize].map(|v| if add { v.wrapping_add(data) } else { v.wrapping_sub(data) } & ADDR)
        }
        Op::AluA { op: o @ (Alu::Add | Alu::Sub), ea: Ea::Imm(v), reg, size } => {
            let v = if size == Size::W { v as u16 as i16 as i32 as u32 } else { v };
            r.a[reg as usize] = before.a[reg as usize].map(|x| if o == Alu::Add { x.wrapping_add(v) } else { x.wrapping_sub(v) } & ADDR)
        }
        Op::AluA { op: Alu::Cmp, .. } => {}
        Op::AluA { reg, .. } | Op::Link { reg, .. } | Op::Unlk { reg } => r.a[reg as usize] = None,
        Op::Exg { a, b } => {
            let (x, y) = (before.get(a), before.get(b));
            r.set(a, y);
            r.set(b, x);
        }
        Op::MoveM { mask, to_regs: true, .. } => {
            for i in 0..16 {
                if mask & (1 << i) != 0 {
                    r.set(i, None);
                }
            }
        }
        Op::MoveC { to_ctrl: false, reg, .. } | Op::MoveS { to_mem: false, reg, .. } => r.set(reg, None),
        Op::MoveUsp { to_usp: false, reg } => r.a[reg as usize] = None,
        _ => {}
    }
}

/// Where control can go after `op` at `at` (`next` the following instruction), and the
/// routine it calls.
fn flow32(op: &Op, next: u32, r: &Regs) -> (Vec<u32>, Option<u32>) {
    match *op {
        Op::Bcc { cond: 0, target } => (vec![target], None),
        Op::Bcc { target, .. } | Op::DBcc { target, .. } => (vec![next, target], None),
        Op::Bsr { target } => (vec![next], Some(target)),
        Op::Jsr { ea } => (vec![next], reach(&ea, 0, r).filter(|x| !x.2).map(|x| x.0)),
        Op::Jmp { ea } => (reach(&ea, 0, r).filter(|x| !x.2).map(|x| x.0).into_iter().collect(), None),
        Op::Rts | Op::Rte | Op::Rtr | Op::Rtd { .. } | Op::Illegal | Op::Unknown { .. } | Op::LineA { .. } | Op::LineF { .. } | Op::Bkpt { .. } => {
            (Vec::new(), None)
        }
        _ => (vec![next], None),
    }
}

impl Code32 {
    /// Walk the code from the reset vector, every vector of the table at the image's start
    /// and of any table the code points the VBR at, the routines they call, tables of
    /// routine addresses found in the image (runs of three or more whose targets decode
    /// cleanly), and addresses in the image the code loads as constants whose code decodes
    /// cleanly (tasks handed to a scheduler), until no more are found.
    pub fn walk(image: &Image) -> Code32 {
        let mut code = Code32::default();
        let inside = |a: u32| a.is_multiple_of(2) && image.holds(u64::from(a)) && a != 0;
        let mut seeds: Vec<u32> = Vec::new();
        let vectors = |base: u32, seeds: &mut Vec<u32>| {
            for v in 1..256u32 {
                if let Some(t) = image.u32(u64::from(base + 4 * v)).map(|t| t & ADDR).filter(|&t| inside(t)) {
                    seeds.push(t);
                }
            }
        };
        vectors(image.base as u32, &mut seeds);
        code.run(image, &mut seeds);
        // Tables the VBR is pointed at.
        let vbrs: Vec<u32> = code
            .insns
            .values()
            .filter_map(|i| match i.op {
                Op::MoveC { to_ctrl: true, ctrl: 0x801, reg } => i.known.iter().find(|k| k.0 == reg).map(|k| k.1),
                _ => None,
            })
            .collect();
        for b in vbrs {
            vectors(b, &mut seeds);
        }
        code.run(image, &mut seeds);
        // Tables of routine addresses.
        let end = image.base + image.len() as u64;
        let mut a = image.base;
        let mut run: Vec<u32> = Vec::new();
        while a + 4 <= end {
            let t = image.u32(a).map(|t| t & ADDR).unwrap_or(0);
            let entry = inside(t) && !code.insns.contains_key(&(a as u32)) && (code.routines.contains(&t) || clean(image, t));
            if entry {
                run.push(t);
            } else {
                if run.len() >= 3 {
                    seeds.append(&mut run);
                }
                run.clear();
            }
            a += 4;
        }
        if run.len() >= 3 {
            seeds.append(&mut run);
        }
        code.run(image, &mut seeds);
        for _ in 0..8 {
            let found: Vec<u32> = code.constants.iter().copied().filter(|&t| inside(t) && !code.insns.contains_key(&t) && clean(image, t)).collect();
            if found.is_empty() {
                break;
            }
            code.constants.clear();
            seeds.extend(found);
            code.run(image, &mut seeds);
        }
        code
    }

    fn run(&mut self, image: &Image, seeds: &mut Vec<u32>) {
        while let Some(entry) = seeds.pop() {
            if self.insns.contains_key(&entry) {
                self.routines.insert(entry);
                continue;
            }
            self.routines.insert(entry);
            let mut work = vec![(entry, Regs::default())];
            while let Some((at, mut r)) = work.pop() {
                if self.insns.contains_key(&at) || !image.holds(u64::from(at)) {
                    continue;
                }
                let Some((op, size)) = cpu32::decode_op(image, at) else { continue };
                let mut refs = Vec::new();
                for (ea, bytes, access) in operands(&op) {
                    if let Some((addr, via, indexed)) = reach(&ea, bytes, &r) {
                        refs.push((addr, bytes, access, via, indexed));
                    }
                }
                match op {
                    Op::Lea { src, .. } | Op::Pea { src } => self.constants.extend(src.fixed()),
                    Op::MoveA { size: Size::L, src: Ea::Imm(v), .. } | Op::Move { size: Size::L, src: Ea::Imm(v), .. } => {
                        self.constants.insert(v & ADDR);
                    }
                    Op::MoveA { size: Size::L, src, .. } | Op::Move { size: Size::L, src, .. } => {
                        if let Some(a) = src.fixed().filter(|&a| image.holds(u64::from(a) + 3)) {
                            self.constants.extend(image.u32(u64::from(a)).map(|v| v & ADDR));
                        }
                    }
                    _ => {}
                }
                let (next, call) = flow32(&op, at + u32::from(size), &r);
                if let Op::Bsr { target } = op {
                    refs.push((target, 0, Access::Call, None, false));
                }
                if let Some(v) = immediate(&op) {
                    refs.push((v, 0, Access::Address, None, false));
                }
                let known = if call.is_some() || matches!(op, Op::Jsr { .. } | Op::MoveC { .. }) {
                    (0..15).filter_map(|i| r.get(i).map(|v| (i, v))).collect()
                } else {
                    Vec::new()
                };
                step(image, &op, &mut r);
                if call.is_some() || matches!(op, Op::Jsr { .. }) {
                    r.call();
                }
                if let Some(c) = call.filter(|&c| c % 2 == 0 && image.holds(u64::from(c))) {
                    seeds.push(c);
                }
                self.insns.insert(at, Insn32 { op, size, routine: entry, refs, known });
                for n in next.into_iter().rev() {
                    work.push((n & ADDR, r));
                }
            }
        }
    }

    /// The routine the walk reached `at` in.
    pub fn routine_of(&self, at: u32) -> Option<u32> {
        self.insns.get(&at).map(|i| i.routine)
    }

    /// The instruction at `at` as decoded, with its length.
    pub fn op(&self, at: u32) -> Option<(Op, u8)> {
        self.insns.get(&at).map(|i| (i.op, i.size))
    }

    /// The routine a call at `at` calls, when the walk knows it.
    pub fn call_target(&self, at: u32) -> Option<u32> {
        self.insns.get(&at)?.refs.iter().find(|r| r.2 == Access::Call).map(|r| r.0)
    }

    /// Calls given `value` in a register.
    pub fn calls_passing(&self, value: u32) -> Vec<u32> {
        self.insns.iter().filter(|(_, i)| i.refs.iter().any(|r| r.2 == Access::Call) && i.known.iter().any(|k| k.1 == value)).map(|(a, _)| *a).collect()
    }

    /// Instructions reached.
    pub fn len(&self) -> usize {
        self.insns.len()
    }

    pub fn is_empty(&self) -> bool {
        self.insns.is_empty()
    }

    /// Whether the walk reached an instruction at `at`.
    pub fn reached(&self, at: u32) -> bool {
        self.insns.contains_key(&at)
    }

    /// The text of `n` instructions before and after `at` (the walk's where it reached them,
    /// otherwise straight through).
    pub fn context(&self, image: &Image, at: u32, n: usize) -> (Vec<String>, Vec<String>) {
        let line = |a: u32, op: &Op| format!("{a:06x}  {op}");
        if self.insns.contains_key(&at) {
            let before: Vec<String> = self.insns.range(..at).rev().take(n).map(|(a, i)| line(*a, &i.op)).collect();
            let after = self.insns.range(at + 1..).take(n).map(|(a, i)| line(*a, &i.op)).collect();
            (before.into_iter().rev().collect(), after)
        } else {
            let mut after = Vec::new();
            let mut a = at;
            if let Some((_, s)) = cpu32::decode_op(image, a) {
                a += u32::from(s);
            }
            while after.len() < n {
                let Some((op, s)) = cpu32::decode_op(image, a) else { break };
                after.push(line(a, &op));
                a += u32::from(s);
            }
            (Vec::new(), after)
        }
    }

    /// Every use of `[addr, addr + size)`: the walk's, then a straight decode of the image
    /// for instructions naming it outright that the walk did not reach.
    pub fn xrefs(&self, image: &Image, addr: u32, size: u32) -> Vec<Xref> {
        let hit = |a: u32, bytes: u32| a < addr + size.max(1) && a + bytes.max(1) > addr;
        let mut out = Vec::new();
        for (&at, i) in &self.insns {
            for &(a, bytes, access, via, indexed) in &i.refs {
                if hit(a, bytes) {
                    let via = match (via, indexed) {
                        (Some(r), true) => Some(format!("{} indexed, base {a:#x}", reg_name(r))),
                        (None, true) => Some(format!("indexed, base {a:#x}")),
                        (Some(r), false) => Some(format!("{} = {:#x}", reg_name(r), a)),
                        (None, false) => None,
                    };
                    let known = if matches!(access, Access::Call | Access::Jump) {
                        i.known.iter().map(|(r, v)| format!("{}={v:#x}", reg_name(*r))).collect()
                    } else {
                        Vec::new()
                    };
                    out.push(Xref {
                        at: u64::from(at),
                        access,
                        addr: a,
                        size: bytes,
                        via,
                        routine: Some(u64::from(i.routine)),
                        reached: true,
                        text: i.op.to_string(),
                        known,
                    });
                }
            }
        }
        // Straight through, for what the walk missed.
        let end = (image.base + image.len() as u64) as u32;
        let mut at = image.base as u32;
        while at + 2 <= end {
            if let Some(i) = self.insns.get(&at) {
                at += u32::from(i.size);
                continue;
            }
            let Some((op, s)) = cpu32::decode_op(image, at) else {
                at += 2;
                continue;
            };
            let overlaps = self.insns.range(at + 1..at + u32::from(s)).next().is_some();
            if !overlaps {
                let mut refs: Vec<(u32, u32, Access)> = operands(&op).into_iter().filter_map(|(ea, b, acc)| ea.fixed().map(|a| (a, b, acc))).collect();
                if let Op::Bsr { target } = op {
                    refs.push((target, 0, Access::Call));
                }
                if let Some(v) = immediate(&op) {
                    refs.push((v, 0, Access::Address));
                }
                for (a, bytes, access) in refs {
                    if hit(a, bytes) {
                        out.push(Xref {
                            at: u64::from(at),
                            access,
                            addr: a,
                            size: bytes,
                            via: None,
                            routine: None,
                            reached: false,
                            text: op.to_string(),
                            known: Vec::new(),
                        });
                    }
                }
            }
            at += if overlaps { 2 } else { u32::from(s) };
        }
        out.sort_by_key(|x| (!x.reached, x.at));
        out
    }
}

/// A long constant loaded into a register or stored (`movea.l #`, `move.l #`): possibly an
/// address.
fn immediate(op: &Op) -> Option<u32> {
    match *op {
        Op::MoveA { size: Size::L, src: Ea::Imm(v), .. } | Op::Move { size: Size::L, src: Ea::Imm(v), .. } => Some(v & ADDR),
        _ => None,
    }
}

/// Whether code at `at` runs a while without an undefined instruction before it returns or
/// jumps: a start of a routine, not data.
fn clean(image: &Image, at: u32) -> bool {
    let mut seen = BTreeSet::new();
    let mut work = vec![at];
    let mut n = 0;
    while let Some(a) = work.pop() {
        if !seen.insert(a) {
            continue;
        }
        n += 1;
        if n > 400 {
            return true;
        }
        let Some((op, size)) = cpu32::decode_op(image, a) else { return false };
        if matches!(
            op,
            Op::Illegal | Op::Unknown { .. } | Op::LineA { .. } | Op::LineF { .. } | Op::Bkpt { .. } | Op::Reset | Op::Stop { .. } | Op::LpStop { .. }
        ) {
            return false;
        }
        let (next, _) = flow32(&op, a + u32::from(size), &Regs::default());
        for t in next {
            if t % 2 != 0 || !image.holds(u64::from(t)) {
                return false;
            }
            work.push(t);
        }
    }
    n >= 3
}

// ------------------------------------------------------------------------------ SH-2E

/// Every use of `[addr, addr + size)` in an SH-2E image: reads and writes the index found
/// (RAM and registers outside the calibration, through pointers and GBR), literal-pool slots
/// holding an address in the range, and calls into it.
pub fn sh(image: &Image, idx: &flow::Index, addr: u32, size: u32) -> Vec<Xref> {
    let end = addr.saturating_add(size.max(1));
    let text = |at: u64| sh::decode(image, at).map_or_else(String::new, |i| i.text);
    let mut by_at: BTreeMap<u64, Xref> = BTreeMap::new();
    for (map, access) in [(&idx.reads, Access::Read), (&idx.writes, Access::Write)] {
        for (&a, v) in map.range(addr..end) {
            for &(routine, at) in v {
                let passed = idx.via.get(&routine).is_some_and(|calls| calls.iter().any(|c| c.2.contains(&a)));
                // The width, and the base register's value when the address is base + offset.
                let (size, base) = match sh::decode(image, at).map(|i| i.effect) {
                    Some(Effect::Load { base, disp, size, .. } | Effect::Store { base, disp, size, .. }) => {
                        (u32::from(size), (disp != 0).then(|| format!("r{base} = {:#x}", a.wrapping_sub(disp as u32))))
                    }
                    _ => (0, None),
                };
                let via = match (passed, base) {
                    (true, Some(b)) => Some(format!("{b}, a pointer its caller passes")),
                    (true, None) => Some("a pointer its caller passes".to_string()),
                    (false, b) => b,
                };
                by_at
                    .entry(at)
                    .and_modify(|x| {
                        if x.access != access {
                            x.access = Access::ReadWrite;
                        }
                    })
                    .or_insert(Xref { at, access, addr: a, size, via, routine: Some(routine), reached: true, text: text(at), known: Vec::new() });
            }
        }
    }
    let mut out: Vec<Xref> = by_at.into_values().collect();
    for a in addr..end {
        for r in code::references(image, a) {
            let at = r.at.or(r.pool).unwrap_or(0);
            let via = r.pool.map(|p| format!("literal pool {p:#x}"));
            out.push(Xref {
                at,
                access: Access::Address,
                addr: a,
                size: 0,
                via,
                routine: None,
                reached: r.at.is_some(),
                text: r.text.unwrap_or_default(),
                known: Vec::new(),
            });
        }
    }
    for c in code::call_sites(image).into_iter().chain(code::tail_calls(image)) {
        if let Some(t) = c.target.filter(|&t| t >= u64::from(addr) && t < u64::from(end)) {
            out.push(Xref {
                at: c.at,
                access: Access::Call,
                addr: t as u32,
                size: 0,
                via: None,
                routine: None,
                reached: true,
                text: text(c.at),
                known: c.describe(),
            });
        }
    }
    out.sort_by_key(|x| x.at);
    out
}

/// `n` SH-2E instructions before and after `at`.
pub fn sh_context(image: &Image, at: u64, n: usize) -> (Vec<String>, Vec<String>) {
    let line = |i: &crate::Insn| format!("{:06x}  {}", i.addr, i.text);
    let start = at.saturating_sub(2 * n as u64).max(image.base);
    let before = sh::disassemble(image, start, ((at - start) / 2) as usize).iter().map(line).collect();
    let after = sh::disassemble(image, at + 2, n).iter().map(line).collect();
    (before, after)
}
