//! Motorola CPU32 (the core of the MC68332 / MC68336 / MC68376 family, used by GM's P01 and
//! P59 powertrain controllers): the 68000 instruction set with the 68010 / 68020 additions the
//! CPU32 keeps (32-bit multiply and divide, `extb`, `link.l`, `rtd`, `movec`, `moves`,
//! `cmp2` / `chk2`, `trapcc`, `bkpt`, scaled and base-displacement indexing) and its own
//! table lookup and interpolate (`tbls` / `tblu` / `tblsn` / `tblun`) and `lpstop`.
//!
//! Instructions decode to an [`Op`], which [`crate::cpu32::emu`] executes and which prints as
//! Motorola assembler text. [`decode`] gives the crate's [`Insn`] with an [`Effect`] for the
//! analyses: data registers d0–d7 are registers 0–7, address registers a0–a7 are 8–15.
//!
//! Addresses are 24-bit on these parts (A0–A23): absolute short addresses sign-extend
//! (`$fa00.w` is 0xfffa00) and every effective address is masked to 24 bits when used.
//!
//! Sources: Motorola MC68332 User's Manual §5 (instruction set summary) [M] and CPU32 Reference
//! Manual §4 (TBL formats and results) [M]; the TBL extension word layout (bit 11 signed, bit
//! 10 unrounded, bit 8 table form) agrees with the 2004 LQ4 image's 600 uses [O].

pub mod board;
pub mod crank;
pub mod emu;
pub mod mc68336;
pub mod tpu;

use std::fmt;

use crate::{AluOp, Effect, Image, Insn, Reg};

/// The end of the vector table at address 0: 256 vectors of 4 bytes [M].
pub const VECTORS_END: u64 = 0x400;

/// The CPU32 drives 24 address lines: an address is taken modulo 16 MB [M].
pub const ADDR_MASK: u32 = 0x00ff_ffff;

/// Operand size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    B,
    W,
    L,
}

impl Size {
    pub fn bytes(self) -> u32 {
        match self {
            Size::B => 1,
            Size::W => 2,
            Size::L => 4,
        }
    }
    pub fn mask(self) -> u32 {
        match self {
            Size::B => 0xff,
            Size::W => 0xffff,
            Size::L => 0xffff_ffff,
        }
    }
    pub fn msb(self) -> u32 {
        match self {
            Size::B => 0x80,
            Size::W => 0x8000,
            Size::L => 0x8000_0000,
        }
    }
    fn suffix(self) -> &'static str {
        match self {
            Size::B => "b",
            Size::W => "w",
            Size::L => "l",
        }
    }
    /// The usual two-bit size field (00 byte, 01 word, 10 long).
    fn from_bits(b: u16) -> Option<Size> {
        match b & 3 {
            0 => Some(Size::B),
            1 => Some(Size::W),
            2 => Some(Size::L),
            _ => None,
        }
    }
}

/// Index register of an indexed address: register 0–15 (d0–d7, a0–a7), word (sign-extended)
/// or long, times 1, 2, 4 or 8.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Index {
    pub reg: u8,
    pub long: bool,
    pub scale: u8,
}

/// The base of an indexed address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Base {
    A(u8),
    /// The program counter: the address of the extension word.
    Pc(u32),
    /// Suppressed (full-format extension).
    None,
}

/// An effective address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ea {
    D(u8),
    A(u8),
    Ind(u8),
    Post(u8),
    Pre(u8),
    Disp(u8, i32),
    /// `(d16,pc)`, as its target.
    Pc(u32),
    /// Indexed or base-displacement; `indirect` (memory indirect, outer displacement, whether
    /// the index applies after the indirection) only from a full-format extension word.
    Index {
        base: Base,
        disp: i32,
        index: Option<Index>,
        indirect: Option<(bool, i32)>,
    },
    AbsW(u32),
    AbsL(u32),
    Imm(u32),
}

impl Ea {
    /// Memory (not a register, not an immediate).
    pub fn is_mem(&self) -> bool {
        !matches!(self, Ea::D(_) | Ea::A(_) | Ea::Imm(_))
    }
    /// The absolute address it names, when fixed.
    pub fn fixed(&self) -> Option<u32> {
        match *self {
            Ea::AbsW(a) | Ea::AbsL(a) | Ea::Pc(a) => Some(a & ADDR_MASK),
            _ => None,
        }
    }
}

/// Two-operand ALU operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Alu {
    Add,
    Sub,
    And,
    Or,
    Eor,
    Cmp,
}

impl Alu {
    fn name(self) -> &'static str {
        match self {
            Alu::Add => "add",
            Alu::Sub => "sub",
            Alu::And => "and",
            Alu::Or => "or",
            Alu::Eor => "eor",
            Alu::Cmp => "cmp",
        }
    }
}

/// One-operand operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unary {
    Neg,
    NegX,
    Not,
    Clr,
    Tst,
}

/// Shift and rotate kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shift {
    As,
    Ls,
    Rox,
    Ro,
}

/// Bit operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BitOp {
    Tst,
    Chg,
    Clr,
    Set,
}

/// Where a bit number or shift count comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Count {
    Imm(u8),
    Reg(u8),
}

/// Condition codes, in encoding order.
pub const CONDITIONS: [&str; 16] = ["t", "f", "hi", "ls", "cc", "cs", "ne", "eq", "vc", "vs", "pl", "mi", "ge", "lt", "gt", "le"];

/// The table of a TBL instruction: entries at an address, or two data registers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TblSrc {
    Table(Ea),
    Regs(u8, u8),
}

/// A decoded instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Move {
        size: Size,
        src: Ea,
        dst: Ea,
    },
    MoveA {
        size: Size,
        src: Ea,
        reg: u8,
    },
    MoveQ {
        value: u32,
        reg: u8,
    },
    /// `move <ea>,sr` (`ccr`: only the condition codes).
    MoveToSr {
        src: Ea,
        ccr: bool,
    },
    MoveFromSr {
        dst: Ea,
        ccr: bool,
    },
    /// `move an,usp` / `move usp,an`.
    MoveUsp {
        to_usp: bool,
        reg: u8,
    },
    /// Control register: 0x000 SFC, 0x001 DFC, 0x800 USP, 0x801 VBR. `reg` 0–15.
    MoveC {
        to_ctrl: bool,
        ctrl: u16,
        reg: u8,
    },
    MoveS {
        size: Size,
        ea: Ea,
        reg: u8,
        to_mem: bool,
    },
    /// Register mask as in the instruction (reversed for predecrement).
    MoveM {
        size: Size,
        ea: Ea,
        mask: u16,
        to_regs: bool,
    },
    MoveP {
        size: Size,
        dreg: u8,
        areg: u8,
        disp: i32,
        to_mem: bool,
    },
    Lea {
        src: Ea,
        reg: u8,
    },
    Pea {
        src: Ea,
    },
    Link {
        reg: u8,
        disp: i32,
    },
    Unlk {
        reg: u8,
    },
    /// Registers 0–15.
    Exg {
        a: u8,
        b: u8,
    },
    Swap {
        reg: u8,
    },
    Ext {
        size: Size,
        reg: u8,
    },
    ExtB {
        reg: u8,
    },
    /// `op <ea>,dn` (`to_ea` false) or `op dn,<ea>`.
    Alu {
        op: Alu,
        size: Size,
        ea: Ea,
        reg: u8,
        to_ea: bool,
    },
    /// `adda` / `suba` / `cmpa`.
    AluA {
        op: Alu,
        size: Size,
        ea: Ea,
        reg: u8,
    },
    AluI {
        op: Alu,
        size: Size,
        imm: u32,
        ea: Ea,
    },
    /// `andi` / `ori` / `eori` to CCR (`sr` false) or SR.
    AluSr {
        op: Alu,
        sr: bool,
        imm: u16,
    },
    Quick {
        add: bool,
        size: Size,
        data: u32,
        ea: Ea,
    },
    /// `addx` / `subx`: `mem` is the `-(ay),-(ax)` form.
    AddX {
        sub: bool,
        size: Size,
        src: u8,
        dst: u8,
        mem: bool,
    },
    Cmpm {
        size: Size,
        src: u8,
        dst: u8,
    },
    Unary {
        op: Unary,
        size: Size,
        ea: Ea,
    },
    /// 16 × 16 → 32.
    Mul {
        signed: bool,
        ea: Ea,
        reg: u8,
    },
    /// 32 × 32 → 32 (`dh` None) or 64 (dh:dl).
    MulL {
        signed: bool,
        ea: Ea,
        dl: u8,
        dh: Option<u8>,
    },
    /// 32 / 16 → 16r:16q.
    Div {
        signed: bool,
        ea: Ea,
        reg: u8,
    },
    /// `dq` = quotient, `dr` = remainder (same register: no remainder); `wide`: 64-bit
    /// dividend dr:dq.
    DivL {
        signed: bool,
        ea: Ea,
        dq: u8,
        dr: u8,
        wide: bool,
    },
    ShiftReg {
        kind: Shift,
        left: bool,
        size: Size,
        count: Count,
        reg: u8,
    },
    ShiftMem {
        kind: Shift,
        left: bool,
        ea: Ea,
    },
    Bit {
        op: BitOp,
        bit: Count,
        ea: Ea,
    },
    Bcc {
        cond: u8,
        target: u32,
    },
    Bsr {
        target: u32,
    },
    DBcc {
        cond: u8,
        reg: u8,
        target: u32,
    },
    Scc {
        cond: u8,
        ea: Ea,
    },
    TrapCc {
        cond: u8,
    },
    Jmp {
        ea: Ea,
    },
    Jsr {
        ea: Ea,
    },
    Rts,
    Rtr,
    Rte,
    Rtd {
        disp: i32,
    },
    Trap {
        vector: u8,
    },
    TrapV,
    Nop,
    Stop {
        sr: u16,
    },
    LpStop {
        sr: u16,
    },
    Reset,
    Illegal,
    Bkpt {
        n: u8,
    },
    Chk {
        size: Size,
        ea: Ea,
        reg: u8,
    },
    /// `cmp2` / `chk2`: register 0–15 against the bounds at `ea`.
    Chk2 {
        size: Size,
        ea: Ea,
        reg: u8,
        trap: bool,
    },
    Tas {
        ea: Ea,
    },
    /// `abcd` / `sbcd`.
    Bcd {
        sub: bool,
        src: u8,
        dst: u8,
        mem: bool,
    },
    Nbcd {
        ea: Ea,
    },
    Tbl {
        signed: bool,
        round: bool,
        size: Size,
        src: TblSrc,
        dx: u8,
    },
    LineA {
        op: u16,
    },
    LineF {
        op: u16,
    },
    /// Not a CPU32 instruction.
    Unknown {
        op: u16,
    },
}

/// Fetches instruction words; `None` past what can be read.
pub trait Fetch {
    fn word(&self, addr: u32) -> Option<u16>;
}

impl Fetch for Image {
    fn word(&self, addr: u32) -> Option<u16> {
        self.u16(u64::from(addr))
    }
}

struct Reader<'a, F: Fetch + ?Sized> {
    f: &'a F,
    pc: u32,
    start: u32,
}

impl<F: Fetch + ?Sized> Reader<'_, F> {
    fn w(&mut self) -> Option<u16> {
        let v = self.f.word(self.pc)?;
        self.pc = self.pc.wrapping_add(2);
        Some(v)
    }
    fn l(&mut self) -> Option<u32> {
        let h = self.w()?;
        let l = self.w()?;
        Some(u32::from(h) << 16 | u32::from(l))
    }
    fn imm(&mut self, size: Size) -> Option<u32> {
        match size {
            Size::B => Some(u32::from(self.w()? & 0xff)),
            Size::W => Some(u32::from(self.w()?)),
            Size::L => self.l(),
        }
    }

    /// The effective address in `mode` / `reg`, reading its extension words.
    fn ea(&mut self, mode: u16, reg: u16, size: Size) -> Option<Ea> {
        let r = reg as u8;
        Some(match mode {
            0 => Ea::D(r),
            1 => Ea::A(r),
            2 => Ea::Ind(r),
            3 => Ea::Post(r),
            4 => Ea::Pre(r),
            5 => Ea::Disp(r, i32::from(self.w()? as i16)),
            6 => self.indexed(Base::A(r))?,
            7 => match reg {
                0 => Ea::AbsW((self.w()? as i16 as i32 as u32) & ADDR_MASK),
                1 => Ea::AbsL(self.l()?),
                2 => {
                    let at = self.pc;
                    Ea::Pc(at.wrapping_add(self.w()? as i16 as i32 as u32))
                }
                3 => {
                    let at = self.pc;
                    self.indexed(Base::Pc(at))?
                }
                4 => Ea::Imm(self.imm(size)?),
                _ => return None,
            },
            _ => return None,
        })
    }

    fn indexed(&mut self, base: Base) -> Option<Ea> {
        let ext = self.w()?;
        let index = Index { reg: (ext >> 12) as u8, long: ext & 0x800 != 0, scale: 1 << ((ext >> 9) & 3) };
        if ext & 0x100 == 0 {
            return Some(Ea::Index { base, disp: i32::from(ext as u8 as i8), index: Some(index), indirect: None });
        }
        // Full format: base / index suppress, base displacement, memory indirection.
        let base = if ext & 0x80 != 0 { Base::None } else { base };
        let index = (ext & 0x40 == 0).then_some(index);
        let disp = match (ext >> 4) & 3 {
            2 => i32::from(self.w()? as i16),
            3 => self.l()? as i32,
            1 => 0,
            _ => return None,
        };
        let iis = ext & 7;
        let indirect = match iis {
            0 => None,
            _ => {
                let od = match iis & 3 {
                    2 => i32::from(self.w()? as i16),
                    3 => self.l()? as i32,
                    _ => 0,
                };
                Some((iis & 4 != 0, od))
            }
        };
        Some(Ea::Index { base, disp, index, indirect })
    }
}

/// Decode the instruction at `addr`: the operation and its length in bytes. `None` on an odd
/// address or when its words cannot all be read.
pub fn decode_op<F: Fetch + ?Sized>(f: &F, addr: u32) -> Option<(Op, u8)> {
    if !addr.is_multiple_of(2) {
        return None;
    }
    let mut r = Reader { f, pc: addr, start: addr };
    let op = r.w()?;
    let o = decode_word(&mut r, op)?;
    Some((o, (r.pc.wrapping_sub(r.start)) as u8))
}

fn decode_word<F: Fetch + ?Sized>(r: &mut Reader<'_, F>, op: u16) -> Option<Op> {
    let mode = (op >> 3) & 7;
    let reg = op & 7;
    let rx = ((op >> 9) & 7) as u8;
    let unknown = Op::Unknown { op };
    Some(match op >> 12 {
        0x0 => line0(r, op)?,
        0x1..=0x3 => {
            let size = match op >> 12 {
                1 => Size::B,
                3 => Size::W,
                _ => Size::L,
            };
            let src = r.ea(mode, reg, size)?;
            let dmode = (op >> 6) & 7;
            if dmode == 1 {
                if size == Size::B {
                    return Some(unknown);
                }
                Op::MoveA { size, src, reg: rx }
            } else {
                let dst = r.ea(dmode, u16::from(rx), size)?;
                if matches!(dst, Ea::Imm(_) | Ea::Pc(_) | Ea::Index { base: Base::Pc(_), .. }) {
                    return Some(unknown);
                }
                Op::Move { size, src, dst }
            }
        }
        0x4 => line4(r, op)?,
        0x5 => {
            let cond = ((op >> 8) & 15) as u8;
            if (op >> 6) & 3 == 3 {
                match mode {
                    1 => {
                        let at = r.pc;
                        let d = r.w()? as i16 as i32 as u32;
                        Op::DBcc { cond, reg: reg as u8, target: at.wrapping_add(d) }
                    }
                    7 if reg >= 2 => {
                        match reg {
                            2 => {
                                r.w()?;
                            }
                            3 => {
                                r.l()?;
                            }
                            4 => {}
                            _ => return Some(unknown),
                        }
                        Op::TrapCc { cond }
                    }
                    _ => Op::Scc { cond, ea: r.ea(mode, reg, Size::B)? },
                }
            } else {
                let size = Size::from_bits(op >> 6)?;
                let data = if rx == 0 { 8 } else { u32::from(rx) };
                if size == Size::B && mode == 1 {
                    return Some(unknown);
                }
                Op::Quick { add: op & 0x100 == 0, size, data, ea: r.ea(mode, reg, size)? }
            }
        }
        0x6 => {
            let at = r.pc;
            let d8 = op & 0xff;
            let d = match d8 {
                0 => r.w()? as i16 as i32 as u32,
                0xff => r.l()?,
                _ => d8 as u8 as i8 as i32 as u32,
            };
            let target = at.wrapping_add(d);
            match (op >> 8) & 15 {
                1 => Op::Bsr { target },
                c => Op::Bcc { cond: c as u8, target },
            }
        }
        0x7 => {
            if op & 0x100 != 0 {
                return Some(unknown);
            }
            Op::MoveQ { value: op as u8 as i8 as i32 as u32, reg: rx }
        }
        0x8 | 0xc => {
            let and = op >> 12 == 0xc;
            match (op >> 6) & 7 {
                3 => Op::Mul { signed: false, ea: r.ea(mode, reg, Size::W)?, reg: rx }.or_div(!and),
                7 => Op::Mul { signed: true, ea: r.ea(mode, reg, Size::W)?, reg: rx }.or_div(!and),
                4 if mode <= 1 => Op::Bcd { sub: !and, src: reg as u8, dst: rx, mem: mode == 1 },
                5 | 6 if and && (mode <= 1) => match ((op >> 3) & 0x1f, (op >> 6) & 7) {
                    (0x08, 5) => Op::Exg { a: rx, b: reg as u8 },
                    (0x09, 5) => Op::Exg { a: rx + 8, b: reg as u8 + 8 },
                    (0x11, 6) => Op::Exg { a: rx, b: reg as u8 + 8 },
                    _ => return Some(unknown),
                },
                5 | 6 if !and && mode <= 1 => return Some(unknown),
                om => {
                    let size = Size::from_bits(om)?;
                    let to_ea = om & 4 != 0;
                    if mode == 1 {
                        return Some(unknown);
                    }
                    Op::Alu { op: if and { Alu::And } else { Alu::Or }, size, ea: r.ea(mode, reg, size)?, reg: rx, to_ea }
                }
            }
        }
        0x9 | 0xd => {
            let alu = if op >> 12 == 0xd { Alu::Add } else { Alu::Sub };
            let om = (op >> 6) & 7;
            match om {
                3 | 7 => {
                    let size = if om == 3 { Size::W } else { Size::L };
                    Op::AluA { op: alu, size, ea: r.ea(mode, reg, size)?, reg: rx }
                }
                4..=6 if mode <= 1 => {
                    let size = Size::from_bits(om)?;
                    Op::AddX { sub: alu == Alu::Sub, size, src: reg as u8, dst: rx, mem: mode == 1 }
                }
                _ => {
                    let size = Size::from_bits(om)?;
                    if size == Size::B && mode == 1 {
                        return Some(unknown);
                    }
                    Op::Alu { op: alu, size, ea: r.ea(mode, reg, size)?, reg: rx, to_ea: om & 4 != 0 }
                }
            }
        }
        0xb => {
            let om = (op >> 6) & 7;
            match om {
                0..=2 => {
                    let size = Size::from_bits(om)?;
                    Op::Alu { op: Alu::Cmp, size, ea: r.ea(mode, reg, size)?, reg: rx, to_ea: false }
                }
                3 | 7 => {
                    let size = if om == 3 { Size::W } else { Size::L };
                    Op::AluA { op: Alu::Cmp, size, ea: r.ea(mode, reg, size)?, reg: rx }
                }
                _ => {
                    let size = Size::from_bits(om)?;
                    if mode == 1 {
                        Op::Cmpm { size, src: reg as u8, dst: rx }
                    } else {
                        Op::Alu { op: Alu::Eor, size, ea: r.ea(mode, reg, size)?, reg: rx, to_ea: true }
                    }
                }
            }
        }
        0xe => {
            let kind = |k: u16| match k & 3 {
                0 => Shift::As,
                1 => Shift::Ls,
                2 => Shift::Rox,
                _ => Shift::Ro,
            };
            let left = op & 0x100 != 0;
            if (op >> 6) & 3 == 3 {
                if op & 0x800 != 0 {
                    return Some(unknown); // bit-field instructions: not on the CPU32
                }
                Op::ShiftMem { kind: kind(op >> 9), left, ea: r.ea(mode, reg, Size::W)? }
            } else {
                let size = Size::from_bits(op >> 6)?;
                let count = if op & 0x20 != 0 { Count::Reg(rx) } else { Count::Imm(if rx == 0 { 8 } else { rx }) };
                Op::ShiftReg { kind: kind(op >> 3), left, size, count, reg: reg as u8 }
            }
        }
        0xa => Op::LineA { op },
        0xf => {
            if op & 0xffc0 == 0xf800 {
                let ext = r.w()?;
                if op == 0xf800 && ext == 0x01c0 {
                    return Some(Op::LpStop { sr: r.w()? });
                }
                let size = Size::from_bits(ext >> 6)?;
                let signed = ext & 0x800 != 0;
                let round = ext & 0x400 == 0;
                let dx = ((ext >> 12) & 7) as u8;
                if ext & 0x100 != 0 {
                    let ea = r.ea(mode, reg, size)?;
                    if !matches!(ea, Ea::Ind(_) | Ea::Disp(..) | Ea::Index { .. } | Ea::AbsW(_) | Ea::AbsL(_) | Ea::Pc(_)) {
                        return Some(unknown);
                    }
                    Op::Tbl { signed, round, size, src: TblSrc::Table(ea), dx }
                } else if mode == 0 {
                    Op::Tbl { signed, round, size, src: TblSrc::Regs(reg as u8, (ext & 7) as u8), dx }
                } else {
                    unknown
                }
            } else {
                Op::LineF { op }
            }
        }
        _ => unknown,
    })
}

impl Op {
    fn or_div(self, div: bool) -> Op {
        match (self, div) {
            (Op::Mul { signed, ea, reg }, true) => Op::Div { signed, ea, reg },
            (o, _) => o,
        }
    }
}

fn line0<F: Fetch + ?Sized>(r: &mut Reader<'_, F>, op: u16) -> Option<Op> {
    let mode = (op >> 3) & 7;
    let reg = op & 7;
    let unknown = Op::Unknown { op };
    // Immediate to CCR / SR.
    match op {
        0x003c | 0x007c | 0x023c | 0x027c | 0x0a3c | 0x0a7c => {
            let imm = r.w()?;
            let alu = match op >> 8 {
                0x00 => Alu::Or,
                0x02 => Alu::And,
                _ => Alu::Eor,
            };
            let sr = op & 0x40 != 0;
            return Some(Op::AluSr { op: alu, sr, imm: if sr { imm } else { imm & 0xff } });
        }
        _ => {}
    }
    if op & 0x100 != 0 {
        // Dynamic bit operations, or movep.
        let dn = ((op >> 9) & 7) as u8;
        if mode == 1 {
            let disp = i32::from(r.w()? as i16);
            let size = if op & 0x40 != 0 { Size::L } else { Size::W };
            return Some(Op::MoveP { size, dreg: dn, areg: reg as u8, disp, to_mem: op & 0x80 != 0 });
        }
        let bop = bit_op(op >> 6);
        let size = if mode == 0 { Size::L } else { Size::B };
        let ea = r.ea(mode, reg, size)?;
        return Some(Op::Bit { op: bop, bit: Count::Reg(dn), ea });
    }
    let top = (op >> 9) & 7;
    let sz = (op >> 6) & 3;
    match top {
        0..=3 | 5 | 6 if sz == 3 => {
            // cmp2 / chk2 (0x00c0, 0x02c0, 0x04c0); 0x06c0 rtm is not on the CPU32.
            let size = match top {
                0 => Size::B,
                1 => Size::W,
                2 => Size::L,
                _ => return Some(unknown),
            };
            let ext = r.w()?;
            let ea = r.ea(mode, reg, size)?;
            Some(Op::Chk2 { size, ea, reg: (ext >> 12) as u8, trap: ext & 0x800 != 0 })
        }
        4 => {
            // Static bit operations.
            let n = (r.w()? & 0xff) as u8;
            let size = if mode == 0 { Size::L } else { Size::B };
            let ea = r.ea(mode, reg, size)?;
            Some(Op::Bit { op: bit_op(op >> 6), bit: Count::Imm(n), ea })
        }
        7 => {
            // moves
            let size = Size::from_bits(sz)?;
            let ext = r.w()?;
            let ea = r.ea(mode, reg, size)?;
            Some(Op::MoveS { size, ea, reg: (ext >> 12) as u8, to_mem: ext & 0x800 != 0 })
        }
        _ => {
            let size = Size::from_bits(sz)?;
            let alu = match top {
                0 => Alu::Or,
                1 => Alu::And,
                2 => Alu::Sub,
                3 => Alu::Add,
                5 => Alu::Eor,
                6 => Alu::Cmp,
                _ => return Some(unknown),
            };
            let imm = r.imm(size)?;
            let ea = r.ea(mode, reg, size)?;
            if matches!(ea, Ea::A(_) | Ea::Imm(_)) {
                return Some(unknown);
            }
            Some(Op::AluI { op: alu, size, imm, ea })
        }
    }
}

fn bit_op(b: u16) -> BitOp {
    match b & 3 {
        0 => BitOp::Tst,
        1 => BitOp::Chg,
        2 => BitOp::Clr,
        _ => BitOp::Set,
    }
}

fn line4<F: Fetch + ?Sized>(r: &mut Reader<'_, F>, op: u16) -> Option<Op> {
    let mode = (op >> 3) & 7;
    let reg = op & 7;
    let rx = ((op >> 9) & 7) as u8;
    let unknown = Op::Unknown { op };
    if op & 0x100 != 0 {
        return Some(match (op >> 6) & 3 {
            3 if mode == 0 && rx == 4 => Op::ExtB { reg: reg as u8 },
            3 => Op::Lea { src: r.ea(mode, reg, Size::L)?, reg: rx },
            2 => Op::Chk { size: Size::W, ea: r.ea(mode, reg, Size::W)?, reg: rx },
            0 => Op::Chk { size: Size::L, ea: r.ea(mode, reg, Size::L)?, reg: rx },
            _ => unknown,
        });
    }
    let sz = (op >> 6) & 3;
    Some(match (op >> 8) & 0xf {
        0x0 | 0x2 | 0x4 | 0x6 if sz == 3 => match (op >> 8) & 0xf {
            0x0 => Op::MoveFromSr { dst: r.ea(mode, reg, Size::W)?, ccr: false },
            0x2 => Op::MoveFromSr { dst: r.ea(mode, reg, Size::W)?, ccr: true },
            0x4 => Op::MoveToSr { src: r.ea(mode, reg, Size::W)?, ccr: true },
            _ => Op::MoveToSr { src: r.ea(mode, reg, Size::W)?, ccr: false },
        },
        0x0 | 0x2 | 0x4 | 0x6 => {
            let size = Size::from_bits(sz)?;
            let u = match (op >> 8) & 0xf {
                0x0 => Unary::NegX,
                0x2 => Unary::Clr,
                0x4 => Unary::Neg,
                _ => Unary::Not,
            };
            Op::Unary { op: u, size, ea: r.ea(mode, reg, size)? }
        }
        0x8 => match sz {
            0 if mode == 1 => Op::Link { reg: reg as u8, disp: r.l()? as i32 },
            0 => Op::Nbcd { ea: r.ea(mode, reg, Size::B)? },
            1 => match mode {
                0 => Op::Swap { reg: reg as u8 },
                1 => Op::Bkpt { n: reg as u8 },
                _ => Op::Pea { src: r.ea(mode, reg, Size::L)? },
            },
            _ if mode == 0 => Op::Ext { size: if sz == 2 { Size::W } else { Size::L }, reg: reg as u8 },
            _ => {
                let mask = r.w()?;
                Op::MoveM { size: if sz == 2 { Size::W } else { Size::L }, ea: r.ea(mode, reg, Size::L)?, mask, to_regs: false }
            }
        },
        0xa => match op {
            0x4afc => Op::Illegal,
            _ if sz == 3 => Op::Tas { ea: r.ea(mode, reg, Size::B)? },
            _ => {
                let size = Size::from_bits(sz)?;
                Op::Unary { op: Unary::Tst, size, ea: r.ea(mode, reg, size)? }
            }
        },
        0xc => match sz {
            0 | 1 => {
                let ext = r.w()?;
                let ea = r.ea(mode, reg, Size::L)?;
                let signed = ext & 0x800 != 0;
                let lo = ((ext >> 12) & 7) as u8;
                let hi = (ext & 7) as u8;
                let wide = ext & 0x400 != 0;
                if sz == 0 { Op::MulL { signed, ea, dl: lo, dh: wide.then_some(hi) } } else { Op::DivL { signed, ea, dq: lo, dr: hi, wide } }
            }
            _ => {
                let mask = r.w()?;
                Op::MoveM { size: if sz == 2 { Size::W } else { Size::L }, ea: r.ea(mode, reg, Size::L)?, mask, to_regs: true }
            }
        },
        0xe => match op {
            0x4e70 => Op::Reset,
            0x4e71 => Op::Nop,
            0x4e72 => Op::Stop { sr: r.w()? },
            0x4e73 => Op::Rte,
            0x4e74 => Op::Rtd { disp: i32::from(r.w()? as i16) },
            0x4e75 => Op::Rts,
            0x4e76 => Op::TrapV,
            0x4e77 => Op::Rtr,
            0x4e7a | 0x4e7b => {
                let ext = r.w()?;
                Op::MoveC { to_ctrl: op & 1 != 0, ctrl: ext & 0xfff, reg: (ext >> 12) as u8 }
            }
            _ => match (op >> 3) & 0x1ff {
                0x1c8 | 0x1c9 => Op::Trap { vector: (op & 15) as u8 },
                0x1ca => Op::Link { reg: reg as u8, disp: i32::from(r.w()? as i16) },
                0x1cb => Op::Unlk { reg: reg as u8 },
                0x1cc => Op::MoveUsp { to_usp: true, reg: reg as u8 },
                0x1cd => Op::MoveUsp { to_usp: false, reg: reg as u8 },
                _ => match sz {
                    2 => Op::Jsr { ea: r.ea(mode, reg, Size::L)? },
                    3 => Op::Jmp { ea: r.ea(mode, reg, Size::L)? },
                    _ => unknown,
                },
            },
        },
        _ => unknown,
    })
}

// ---------------------------------------------------------------- text

fn hex(v: u32) -> String {
    if v < 10 { format!("{v}") } else { format!("${v:x}") }
}

fn shex(v: i32) -> String {
    if v < 0 { format!("-{}", hex(v.unsigned_abs())) } else { hex(v as u32) }
}

fn rn(r: u8) -> String {
    if r < 8 { format!("d{r}") } else { format!("a{}", r - 8) }
}

impl fmt::Display for Ea {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Ea::D(r) => write!(f, "d{r}"),
            Ea::A(r) => write!(f, "a{r}"),
            Ea::Ind(r) => write!(f, "(a{r})"),
            Ea::Post(r) => write!(f, "(a{r})+"),
            Ea::Pre(r) => write!(f, "-(a{r})"),
            Ea::Disp(r, d) => write!(f, "{}(a{r})", shex(d)),
            Ea::Pc(t) => write!(f, "${t:x}(pc)"),
            Ea::AbsW(a) => write!(f, "${:x}.w", a & 0xffff),
            Ea::AbsL(a) => write!(f, "${a:x}.l"),
            Ea::Imm(v) => write!(f, "#{}", hex(v)),
            Ea::Index { base, disp, index, indirect } => {
                let b = match base {
                    Base::A(r) => format!("a{r}"),
                    Base::Pc(_) => "pc".to_string(),
                    Base::None => "z".to_string(),
                };
                let x = index.map(|i| {
                    let s = if i.scale > 1 { format!("*{}", i.scale) } else { String::new() };
                    format!("{}.{}{s}", rn(i.reg), if i.long { "l" } else { "w" })
                });
                match indirect {
                    None => match x {
                        Some(x) => write!(f, "{}({b},{x})", shex(disp)),
                        None => write!(f, "({},{b})", shex(disp)),
                    },
                    Some((post, od)) => match (x, post) {
                        (Some(x), false) => write!(f, "([{},{b},{x}],{})", shex(disp), shex(od)),
                        (Some(x), true) => write!(f, "([{},{b}],{x},{})", shex(disp), shex(od)),
                        (None, _) => write!(f, "([{},{b}],{})", shex(disp), shex(od)),
                    },
                }
            }
        }
    }
}

fn mask_text(mask: u16, predec: bool) -> String {
    let mut regs = Vec::new();
    for i in 0..16u8 {
        let bit = if predec { 15 - i } else { i };
        if mask >> bit & 1 != 0 {
            regs.push(rn(i));
        }
    }
    regs.join("/")
}

impl fmt::Display for Op {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let cc = |c: u8| CONDITIONS[usize::from(c)];
        match *self {
            Op::Move { size, src, dst } => write!(f, "move.{} {src},{dst}", size.suffix()),
            Op::MoveA { size, src, reg } => write!(f, "movea.{} {src},a{reg}", size.suffix()),
            Op::MoveQ { value, reg } => write!(f, "moveq #{},d{reg}", value as i32),
            Op::MoveToSr { src, ccr } => write!(f, "move.w {src},{}", if ccr { "ccr" } else { "sr" }),
            Op::MoveFromSr { dst, ccr } => write!(f, "move.w {},{dst}", if ccr { "ccr" } else { "sr" }),
            Op::MoveUsp { to_usp: true, reg } => write!(f, "move.l a{reg},usp"),
            Op::MoveUsp { to_usp: false, reg } => write!(f, "move.l usp,a{reg}"),
            Op::MoveC { to_ctrl, ctrl, reg } => {
                let c = match ctrl {
                    0x000 => "sfc".to_string(),
                    0x001 => "dfc".to_string(),
                    0x800 => "usp".to_string(),
                    0x801 => "vbr".to_string(),
                    o => format!("cr{o:#x}"),
                };
                if to_ctrl { write!(f, "movec {},{c}", rn(reg)) } else { write!(f, "movec {c},{}", rn(reg)) }
            }
            Op::MoveS { size, ea, reg, to_mem } => {
                if to_mem {
                    write!(f, "moves.{} {},{ea}", size.suffix(), rn(reg))
                } else {
                    write!(f, "moves.{} {ea},{}", size.suffix(), rn(reg))
                }
            }
            Op::MoveM { size, ea, mask, to_regs } => {
                let regs = mask_text(mask, matches!(ea, Ea::Pre(_)));
                if to_regs { write!(f, "movem.{} {ea},{regs}", size.suffix()) } else { write!(f, "movem.{} {regs},{ea}", size.suffix()) }
            }
            Op::MoveP { size, dreg, areg, disp, to_mem } => {
                if to_mem {
                    write!(f, "movep.{} d{dreg},{}(a{areg})", size.suffix(), shex(disp))
                } else {
                    write!(f, "movep.{} {}(a{areg}),d{dreg}", size.suffix(), shex(disp))
                }
            }
            Op::Lea { src, reg } => write!(f, "lea {src},a{reg}"),
            Op::Pea { src } => write!(f, "pea {src}"),
            Op::Link { reg, disp } => write!(f, "link a{reg},#{}", shex(disp)),
            Op::Unlk { reg } => write!(f, "unlk a{reg}"),
            Op::Exg { a, b } => write!(f, "exg {},{}", rn(a), rn(b)),
            Op::Swap { reg } => write!(f, "swap d{reg}"),
            Op::Ext { size, reg } => write!(f, "ext.{} d{reg}", size.suffix()),
            Op::ExtB { reg } => write!(f, "extb.l d{reg}"),
            Op::Alu { op, size, ea, reg, to_ea } => {
                if to_ea {
                    write!(f, "{}.{} d{reg},{ea}", op.name(), size.suffix())
                } else {
                    write!(f, "{}.{} {ea},d{reg}", op.name(), size.suffix())
                }
            }
            Op::AluA { op, size, ea, reg } => write!(f, "{}a.{} {ea},a{reg}", op.name(), size.suffix()),
            Op::AluI { op, size, imm, ea } => write!(f, "{}i.{} #{},{ea}", op.name(), size.suffix(), hex(imm)),
            Op::AluSr { op, sr, imm } => write!(f, "{}i #{},{}", op.name(), hex(u32::from(imm)), if sr { "sr" } else { "ccr" }),
            Op::Quick { add, size, data, ea } => write!(f, "{}q.{} #{data},{ea}", if add { "add" } else { "sub" }, size.suffix()),
            Op::AddX { sub, size, src, dst, mem } => {
                let n = if sub { "subx" } else { "addx" };
                if mem { write!(f, "{n}.{} -(a{src}),-(a{dst})", size.suffix()) } else { write!(f, "{n}.{} d{src},d{dst}", size.suffix()) }
            }
            Op::Cmpm { size, src, dst } => write!(f, "cmpm.{} (a{src})+,(a{dst})+", size.suffix()),
            Op::Unary { op, size, ea } => {
                let n = match op {
                    Unary::Neg => "neg",
                    Unary::NegX => "negx",
                    Unary::Not => "not",
                    Unary::Clr => "clr",
                    Unary::Tst => "tst",
                };
                write!(f, "{n}.{} {ea}", size.suffix())
            }
            Op::Mul { signed, ea, reg } => write!(f, "mul{}.w {ea},d{reg}", if signed { "s" } else { "u" }),
            Op::MulL { signed, ea, dl, dh } => match dh {
                Some(h) => write!(f, "mul{}.l {ea},d{h}:d{dl}", if signed { "s" } else { "u" }),
                None => write!(f, "mul{}.l {ea},d{dl}", if signed { "s" } else { "u" }),
            },
            Op::Div { signed, ea, reg } => write!(f, "div{}.w {ea},d{reg}", if signed { "s" } else { "u" }),
            Op::DivL { signed, ea, dq, dr, wide } => {
                let s = if signed { "s" } else { "u" };
                if wide {
                    write!(f, "div{s}.l {ea},d{dr}:d{dq}")
                } else if dr == dq {
                    write!(f, "div{s}.l {ea},d{dq}")
                } else {
                    write!(f, "div{s}l.l {ea},d{dr}:d{dq}")
                }
            }
            Op::ShiftReg { kind, left, size, count, reg } => {
                let c = match count {
                    Count::Imm(n) => format!("#{n}"),
                    Count::Reg(r) => format!("d{r}"),
                };
                write!(f, "{}{}.{} {c},d{reg}", shift_name(kind), if left { "l" } else { "r" }, size.suffix())
            }
            Op::ShiftMem { kind, left, ea } => write!(f, "{}{}.w {ea}", shift_name(kind), if left { "l" } else { "r" }),
            Op::Bit { op, bit, ea } => {
                let n = match op {
                    BitOp::Tst => "btst",
                    BitOp::Chg => "bchg",
                    BitOp::Clr => "bclr",
                    BitOp::Set => "bset",
                };
                let s = if matches!(ea, Ea::D(_)) { "l" } else { "b" };
                match bit {
                    Count::Imm(b) => write!(f, "{n}.{s} #{b},{ea}"),
                    Count::Reg(r) => write!(f, "{n}.{s} d{r},{ea}"),
                }
            }
            Op::Bcc { cond: 0, target } => write!(f, "bra ${target:x}"),
            Op::Bcc { cond, target } => write!(f, "b{} ${target:x}", cc(cond)),
            Op::Bsr { target } => write!(f, "bsr ${target:x}"),
            Op::DBcc { cond, reg, target } => write!(f, "db{} d{reg},${target:x}", if cond == 1 { "ra" } else { cc(cond) }),
            Op::Scc { cond, ea } => write!(f, "s{} {ea}", cc(cond)),
            Op::TrapCc { cond } => write!(f, "trap{}", cc(cond)),
            Op::Jmp { ea } => write!(f, "jmp {ea}"),
            Op::Jsr { ea } => write!(f, "jsr {ea}"),
            Op::Rts => write!(f, "rts"),
            Op::Rtr => write!(f, "rtr"),
            Op::Rte => write!(f, "rte"),
            Op::Rtd { disp } => write!(f, "rtd #{}", shex(disp)),
            Op::Trap { vector } => write!(f, "trap #{vector}"),
            Op::TrapV => write!(f, "trapv"),
            Op::Nop => write!(f, "nop"),
            Op::Stop { sr } => write!(f, "stop #${sr:04x}"),
            Op::LpStop { sr } => write!(f, "lpstop #${sr:04x}"),
            Op::Reset => write!(f, "reset"),
            Op::Illegal => write!(f, "illegal"),
            Op::Bkpt { n } => write!(f, "bkpt #{n}"),
            Op::Chk { size, ea, reg } => write!(f, "chk.{} {ea},d{reg}", size.suffix()),
            Op::Chk2 { size, ea, reg, trap } => write!(f, "{}2.{} {ea},{}", if trap { "chk" } else { "cmp" }, size.suffix(), rn(reg)),
            Op::Tas { ea } => write!(f, "tas {ea}"),
            Op::Bcd { sub, src, dst, mem } => {
                let n = if sub { "sbcd" } else { "abcd" };
                if mem { write!(f, "{n} -(a{src}),-(a{dst})") } else { write!(f, "{n} d{src},d{dst}") }
            }
            Op::Nbcd { ea } => write!(f, "nbcd {ea}"),
            Op::Tbl { signed, round, size, src, dx } => {
                let n = format!("tbl{}{}", if signed { "s" } else { "u" }, if round { "" } else { "n" });
                match src {
                    TblSrc::Table(ea) => write!(f, "{n}.{} {ea},d{dx}", size.suffix()),
                    TblSrc::Regs(m, n2) => write!(f, "{n}.{} d{m}:d{n2},d{dx}", size.suffix()),
                }
            }
            Op::LineA { op } | Op::LineF { op } | Op::Unknown { op } => write!(f, "dc.w ${op:04x}"),
        }
    }
}

fn shift_name(k: Shift) -> &'static str {
    match k {
        Shift::As => "as",
        Shift::Ls => "ls",
        Shift::Rox => "rox",
        Shift::Ro => "ro",
    }
}

// ---------------------------------------------------------------- effects

fn dreg(r: u8) -> Reg {
    r as Reg
}

fn areg(r: u8) -> Reg {
    (r + 8) as Reg
}

/// What `op` means to the analyses (see the module documentation for register numbering).
pub fn effect(op: &Op) -> Effect {
    use Effect::*;
    match *op {
        Op::MoveQ { value, reg } => Const { reg: dreg(reg), value, pool: None },
        Op::Move { size: Size::L, src: Ea::Imm(v), dst: Ea::D(r) } => Const { reg: dreg(r), value: v, pool: None },
        Op::MoveA { src: Ea::Imm(v), reg, size } => {
            Const { reg: areg(reg), value: if size == Size::W { v as u16 as i16 as i32 as u32 } else { v }, pool: None }
        }
        Op::Lea { src, reg } => match src.fixed() {
            Some(a) => Const { reg: areg(reg), value: a, pool: None },
            None => Clobber { reg: areg(reg) },
        },
        Op::Move { src: Ea::D(s), dst: Ea::D(d), size: Size::L } => Move { dst: dreg(d), src: dreg(s), keep: None },
        Op::Move { size, src: Ea::Disp(b, d), dst: Ea::D(r) } => {
            Load { reg: dreg(r), base: areg(b), disp: d, size: size.bytes() as u8, signed: false, post: false }
        }
        Op::Move { size, src: Ea::D(r), dst: Ea::Disp(b, d) } => Store { reg: dreg(r), base: areg(b), disp: d, size: size.bytes() as u8, push: false },
        Op::Move { dst: Ea::D(r), .. } => Clobber { reg: dreg(r) },
        Op::MoveA { reg, .. } => Clobber { reg: areg(reg) },
        Op::Quick { add, data, ea: Ea::A(r), .. } => AddImm { reg: areg(r), imm: if add { data as i32 } else { -(data as i32) } },
        Op::Quick { add, data, ea: Ea::D(r), size: Size::L } => AddImm { reg: dreg(r), imm: if add { data as i32 } else { -(data as i32) } },
        Op::Alu { op, size: Size::L, ea: Ea::D(s), reg, to_ea: false } if op != self::Alu::Cmp => Alu {
            dst: dreg(reg),
            src: Some(dreg(s)),
            imm: None,
            op: match op {
                self::Alu::Add => AluOp::Add,
                self::Alu::Sub => AluOp::Sub,
                self::Alu::And => AluOp::And,
                self::Alu::Or => AluOp::Or,
                _ => AluOp::Other,
            },
        },
        Op::Alu { op: self::Alu::Cmp, ea: Ea::D(s), reg, .. } => Compare { reg: dreg(reg), with: Some(dreg(s)), imm: None },
        Op::Alu { op: self::Alu::Cmp, ea: Ea::Imm(v), reg, .. } | Op::AluI { op: self::Alu::Cmp, imm: v, ea: Ea::D(reg), .. } => {
            Compare { reg: dreg(reg), with: None, imm: Some(v as i32) }
        }
        Op::Alu { to_ea: false, reg, .. } => Clobber { reg: dreg(reg) },
        Op::Jsr { ea } => match ea {
            Ea::AbsL(t) | Ea::AbsW(t) | Ea::Pc(t) => Call { target: Some(u64::from(t & ADDR_MASK)), via: None },
            Ea::Ind(r) => Call { target: None, via: Some(areg(r)) },
            _ => Call { target: None, via: None },
        },
        Op::Bsr { target } => Call { target: Some(u64::from(target & ADDR_MASK)), via: None },
        Op::Jmp { ea } => End { target: ea.fixed().map(u64::from), delayed: false },
        Op::Bcc { cond: 0, target } => End { target: Some(u64::from(target & ADDR_MASK)), delayed: false },
        Op::Bcc { cond: 1, .. } => Other,
        Op::Bcc { target, .. } | Op::DBcc { target, .. } => Branch { target: u64::from(target & ADDR_MASK) },
        Op::Rts | Op::Rte | Op::Rtr | Op::Rtd { .. } | Op::Illegal | Op::Stop { .. } => End { target: None, delayed: false },
        Op::Ext { reg, .. } | Op::ExtB { reg } | Op::Swap { reg } => Clobber { reg: dreg(reg) },
        _ => Other,
    }
}

/// Decode the instruction at `addr` in `image`.
pub fn decode(image: &Image, addr: u64) -> Option<Insn> {
    let a = u32::try_from(addr).ok()?;
    let (op, size) = decode_op(image, a)?;
    Some(Insn { addr, size, text: op.to_string(), effect: effect(&op), delayed: false })
}

/// `count` instructions from `addr` on, in a straight line.
pub fn disassemble(image: &Image, addr: u64, count: usize) -> Vec<Insn> {
    let mut out = Vec::new();
    let mut a = addr;
    while out.len() < count {
        let Some(i) = decode(image, a) else { break };
        a += u64::from(i.size);
        out.push(i);
    }
    out
}
