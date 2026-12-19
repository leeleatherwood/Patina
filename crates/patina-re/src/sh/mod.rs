//! Renesas SH-2 (SH7055, SH7058 and relatives): 16-bit big-endian instructions, with the
//! SH-2E's single-precision floating-point unit (FR0–FR15, FPUL, FPSCR).
//!
//! The SH-2A (SH7254R and relatives, [`Cpu::Sh2a`]) adds instructions on top: 32-bit ones
//! (`movi20`, 12-bit displacements, bit operations on memory), bit operations on registers,
//! `divs` / `divu` / `mulr`, the no-delay-slot `jsr/n` / `rts/n` / `rtv/n`, the jump table
//! base `TBR`, multiple-register moves and the register banks (`resbank`, `ldbank`,
//! `stbank`). [`decode`] is the SH-2 / SH-2E decoder as it always was; [`decode_as`] takes the
//! CPU. The encodings are those of GNU binutils' `opcodes/sh-opc.h` (its `arch_sh2a*` entries).
//!
//! Every SH-2 instruction is decoded to text; the ones that matter for finding tables also get
//! an [`Effect`]. Constants come from PC-relative loads out of literal pools, which is how the
//! code names table addresses.

pub mod emu;
pub mod read_kernel;
pub mod sh7058;

use crate::{AluOp, Effect, Image, Insn, OTHER, Reg};

/// Where an SH-2 / SH-2A part's on-chip RAM and peripheral registers lie: from here to the top
/// of the address space. The SH7058's RAM starts above it ([`crate::sh::sh7058::chip::RAM_BASE`]); larger
/// parts start lower, down to here [I]. Analysis reads addresses from here up as variables, and
/// the emulator keeps this area flat.
pub const ONCHIP_BASE: u32 = 0xfffe_0000;

/// The CPU an image's code is for: which instructions exist.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Cpu {
    /// SH-2 with the SH-2E's FPU (SH7055, SH7058).
    #[default]
    Sh2e,
    /// SH-2A with its FPU (SH7254R): the SH-2E's instructions and the SH-2A's.
    Sh2a,
}

impl Cpu {
    /// The CPU of a chip by its name (`sh7058`, `sh7254r` …), if it is one of these.
    pub fn of_chip(chip: &str) -> Option<Cpu> {
        match chip.to_ascii_lowercase().as_str() {
            "sh2" | "sh7055" | "sh7058" => Some(Cpu::Sh2e),
            "sh2a" | "sh7254r" => Some(Cpu::Sh2a),
            _ => None,
        }
    }
}

/// Decode the SH-2 / SH-2E instruction at `addr`. `None` past the end of the image or on an
/// odd address.
pub fn decode(image: &Image, addr: u64) -> Option<Insn> {
    decode_as(image, addr, Cpu::Sh2e)
}

/// Decode the instruction at `addr` for `cpu`. An SH-2A instruction may be 4 bytes
/// ([`Insn::size`]).
pub fn decode_as(image: &Image, addr: u64, cpu: Cpu) -> Option<Insn> {
    if !addr.is_multiple_of(2) {
        return None;
    }
    let op = image.u16(addr)?;
    if cpu == Cpu::Sh2a
        && let Some(i) = sh2a(image, addr, op)
    {
        return Some(i);
    }
    let n = ((op >> 8) & 15) as Reg;
    let m = ((op >> 4) & 15) as Reg;
    let d4 = (op & 15) as i32;
    let d8 = (op & 0xff) as i32;
    let imm8 = (op & 0xff) as u8 as i8 as i32;
    let d12 = {
        let d = (op & 0xfff) as i32;
        if d > 2047 { d - 4096 } else { d }
    };
    let pc4 = addr as i64 + 4;
    let rel = |d: i32| (pc4 + 2 * d as i64) as u64;
    use Effect::*;
    let (text, effect, delayed): (String, Effect, bool) = match op >> 12 {
        0x0 => match op & 0xf {
            0x2 => match m {
                0 => (format!("stc sr,r{n}"), Clobber { reg: n }, false),
                1 => (format!("stc gbr,r{n}"), GetGbr { reg: n }, false),
                2 => (format!("stc vbr,r{n}"), Clobber { reg: n }, false),
                _ => word(op),
            },
            0x3 => match m {
                0 => (format!("bsrf r{n}"), Call { target: None, via: None }, true),
                2 => (format!("braf r{n}"), End { target: None, delayed: true }, true),
                _ => word(op),
            },
            0x4 => (format!("mov.b r{m},@(r0,r{n})"), StoreIdx { reg: m, base: n, size: 1 }, false),
            0x5 => (format!("mov.w r{m},@(r0,r{n})"), StoreIdx { reg: m, base: n, size: 2 }, false),
            0x6 => (format!("mov.l r{m},@(r0,r{n})"), StoreIdx { reg: m, base: n, size: 4 }, false),
            0x7 => (format!("mul.l r{m},r{n}"), Mul { a: m, b: n }, false),
            0x8 => match op {
                0x0008 => ("clrt".into(), Other, false),
                0x0018 => ("sett".into(), Other, false),
                0x0028 => ("clrmac".into(), Other, false),
                _ => word(op),
            },
            0x9 => match op & 0xff {
                0x09 if n == 0 => ("nop".into(), Other, false),
                0x19 if n == 0 => ("div0u".into(), Other, false),
                0x29 => (format!("movt r{n}"), Clobber { reg: n }, false),
                _ => word(op),
            },
            0xa => match m {
                0 => (format!("sts mach,r{n}"), Clobber { reg: n }, false),
                1 => (format!("sts macl,r{n}"), FromMacl { reg: n }, false),
                2 => (format!("sts pr,r{n}"), Clobber { reg: n }, false),
                5 => (format!("sts fpul,r{n}"), Clobber { reg: n }, false),
                6 => (format!("sts fpscr,r{n}"), Clobber { reg: n }, false),
                _ => word(op),
            },
            0xb => match op {
                0x000b => ("rts".into(), End { target: None, delayed: true }, true),
                0x001b => ("sleep".into(), Other, false),
                0x002b => ("rte".into(), End { target: None, delayed: true }, true),
                _ => word(op),
            },
            0xc => (format!("mov.b @(r0,r{m}),r{n}"), LoadIdx { reg: n, base: m, size: 1, signed: true }, false),
            0xd => (format!("mov.w @(r0,r{m}),r{n}"), LoadIdx { reg: n, base: m, size: 2, signed: true }, false),
            0xe => (format!("mov.l @(r0,r{m}),r{n}"), LoadIdx { reg: n, base: m, size: 4, signed: false }, false),
            0xf => (format!("mac.l @r{m}+,@r{n}+"), Other, false),
            _ => word(op),
        },
        0x1 => (format!("mov.l r{m},@({},r{n})", d4 * 4), Store { reg: m, base: n, disp: d4 * 4, size: 4, push: false }, false),
        0x2 => {
            let t = |s: &str| format!("{s} r{m},r{n}");
            match op & 0xf {
                0x0 => (format!("mov.b r{m},@r{n}"), Store { reg: m, base: n, disp: 0, size: 1, push: false }, false),
                0x1 => (format!("mov.w r{m},@r{n}"), Store { reg: m, base: n, disp: 0, size: 2, push: false }, false),
                0x2 => (format!("mov.l r{m},@r{n}"), Store { reg: m, base: n, disp: 0, size: 4, push: false }, false),
                0x4 => (format!("mov.b r{m},@-r{n}"), Store { reg: m, base: n, disp: 0, size: 1, push: true }, false),
                0x5 => (format!("mov.w r{m},@-r{n}"), Store { reg: m, base: n, disp: 0, size: 2, push: true }, false),
                0x6 => (format!("mov.l r{m},@-r{n}"), Store { reg: m, base: n, disp: 0, size: 4, push: true }, false),
                0x7 => (t("div0s"), Other, false),
                0x8 => (t("tst"), Compare { reg: n, with: Some(m), imm: None }, false),
                0x9 => (t("and"), Alu { dst: n, src: Some(m), imm: None, op: AluOp::And }, false),
                0xa => (t("xor"), Alu { dst: n, src: Some(m), imm: None, op: AluOp::Xor }, false),
                0xb => (t("or"), Alu { dst: n, src: Some(m), imm: None, op: AluOp::Or }, false),
                0xc => (t("cmp/str"), Other, false),
                0xd => (t("xtrct"), Alu { dst: n, src: Some(m), imm: None, op: AluOp::Other }, false),
                0xe => (t("mulu.w"), Mul { a: m, b: n }, false),
                0xf => (t("muls.w"), Mul { a: m, b: n }, false),
                _ => word(op),
            }
        }
        0x3 => {
            let name = match op & 0xf {
                0x0 => "cmp/eq",
                0x2 => "cmp/hs",
                0x3 => "cmp/ge",
                0x4 => "div1",
                0x5 => "dmulu.l",
                0x6 => "cmp/hi",
                0x7 => "cmp/gt",
                0x8 => "sub",
                0xa => "subc",
                0xb => "subv",
                0xc => "add",
                0xd => "dmuls.l",
                0xe => "addc",
                0xf => "addv",
                _ => return Some(insn(addr, word(op))),
            };
            let effect = match op & 0xf {
                0x0 | 0x2 | 0x3 | 0x6 | 0x7 => Compare { reg: n, with: Some(m), imm: None },
                0x8 => Alu { dst: n, src: Some(m), imm: None, op: AluOp::Sub },
                0xc => Alu { dst: n, src: Some(m), imm: None, op: AluOp::Add },
                0x4 | 0xa | 0xb | 0xe | 0xf => Alu { dst: n, src: Some(m), imm: None, op: AluOp::Other },
                _ => Other,
            };
            (format!("{name} r{m},r{n}"), effect, false)
        }
        0x4 => match op & 0xff {
            0x00 => (format!("shll r{n}"), Shift { reg: n, by: -1 }, false),
            0x01 => (format!("shlr r{n}"), Shift { reg: n, by: 1 }, false),
            0x08 => (format!("shll2 r{n}"), Shift { reg: n, by: -2 }, false),
            0x09 => (format!("shlr2 r{n}"), Shift { reg: n, by: 2 }, false),
            0x18 => (format!("shll8 r{n}"), Shift { reg: n, by: -8 }, false),
            0x19 => (format!("shlr8 r{n}"), Shift { reg: n, by: 8 }, false),
            0x28 => (format!("shll16 r{n}"), Shift { reg: n, by: -16 }, false),
            0x29 => (format!("shlr16 r{n}"), Shift { reg: n, by: 16 }, false),
            0x0b => (format!("jsr @r{n}"), Call { target: None, via: Some(n) }, true),
            0x2b => (format!("jmp @r{n}"), End { target: None, delayed: true }, true),
            0x10 => (format!("dt r{n}"), Clobber { reg: n }, false),
            0x11 => (format!("cmp/pz r{n}"), Other, false),
            0x15 => (format!("cmp/pl r{n}"), Other, false),
            0x1b => (format!("tas.b @r{n}"), Other, false),
            0x04 => (format!("rotl r{n}"), Clobber { reg: n }, false),
            0x05 => (format!("rotr r{n}"), Clobber { reg: n }, false),
            0x24 => (format!("rotcl r{n}"), Clobber { reg: n }, false),
            0x25 => (format!("rotcr r{n}"), Clobber { reg: n }, false),
            0x20 => (format!("shal r{n}"), Shift { reg: n, by: -1 }, false),
            0x21 => (format!("shar r{n}"), Alu { dst: n, src: None, imm: Some(1), op: AluOp::Sar }, false),
            0x02 => (format!("sts.l mach,@-r{n}"), Store { reg: OTHER, base: n, disp: 0, size: 4, push: true }, false),
            0x12 => (format!("sts.l macl,@-r{n}"), Store { reg: OTHER, base: n, disp: 0, size: 4, push: true }, false),
            0x22 => (format!("sts.l pr,@-r{n}"), Store { reg: OTHER, base: n, disp: 0, size: 4, push: true }, false),
            0x03 => (format!("stc.l sr,@-r{n}"), Store { reg: OTHER, base: n, disp: 0, size: 4, push: true }, false),
            0x13 => (format!("stc.l gbr,@-r{n}"), Store { reg: OTHER, base: n, disp: 0, size: 4, push: true }, false),
            0x23 => (format!("stc.l vbr,@-r{n}"), Store { reg: OTHER, base: n, disp: 0, size: 4, push: true }, false),
            0x06 => (format!("lds.l @r{n}+,mach"), AddImm { reg: n, imm: 4 }, false),
            0x16 => (format!("lds.l @r{n}+,macl"), AddImm { reg: n, imm: 4 }, false),
            0x26 => (format!("lds.l @r{n}+,pr"), AddImm { reg: n, imm: 4 }, false),
            0x07 => (format!("ldc.l @r{n}+,sr"), AddImm { reg: n, imm: 4 }, false),
            0x17 => (format!("ldc.l @r{n}+,gbr"), AddImm { reg: n, imm: 4 }, false),
            0x27 => (format!("ldc.l @r{n}+,vbr"), AddImm { reg: n, imm: 4 }, false),
            0x0a => (format!("lds r{n},mach"), Other, false),
            0x1a => (format!("lds r{n},macl"), Other, false),
            0x2a => (format!("lds r{n},pr"), Other, false),
            0x0e => (format!("ldc r{n},sr"), Other, false),
            0x1e => (format!("ldc r{n},gbr"), SetGbr { reg: n }, false),
            0x2e => (format!("ldc r{n},vbr"), Other, false),
            0x52 => (format!("sts.l fpul,@-r{n}"), Store { reg: OTHER, base: n, disp: 0, size: 4, push: true }, false),
            0x62 => (format!("sts.l fpscr,@-r{n}"), Store { reg: OTHER, base: n, disp: 0, size: 4, push: true }, false),
            0x56 => (format!("lds.l @r{n}+,fpul"), AddImm { reg: n, imm: 4 }, false),
            0x66 => (format!("lds.l @r{n}+,fpscr"), AddImm { reg: n, imm: 4 }, false),
            0x5a => (format!("lds r{n},fpul"), Other, false),
            0x6a => (format!("lds r{n},fpscr"), Other, false),
            _ if op & 0xf == 0xf => (format!("mac.w @r{m}+,@r{n}+"), Other, false),
            _ => word(op),
        },
        0x5 => (format!("mov.l @({},r{m}),r{n}", d4 * 4), Load { reg: n, base: m, disp: d4 * 4, size: 4, signed: false, post: false }, false),
        0x6 => {
            let t = |s: &str| format!("{s} r{m},r{n}");
            match op & 0xf {
                0x0 => (format!("mov.b @r{m},r{n}"), Load { reg: n, base: m, disp: 0, size: 1, signed: true, post: false }, false),
                0x1 => (format!("mov.w @r{m},r{n}"), Load { reg: n, base: m, disp: 0, size: 2, signed: true, post: false }, false),
                0x2 => (format!("mov.l @r{m},r{n}"), Load { reg: n, base: m, disp: 0, size: 4, signed: false, post: false }, false),
                0x3 => (t("mov"), Move { dst: n, src: m, keep: None }, false),
                0x4 => (format!("mov.b @r{m}+,r{n}"), Load { reg: n, base: m, disp: 0, size: 1, signed: true, post: true }, false),
                0x5 => (format!("mov.w @r{m}+,r{n}"), Load { reg: n, base: m, disp: 0, size: 2, signed: true, post: true }, false),
                0x6 => (format!("mov.l @r{m}+,r{n}"), Load { reg: n, base: m, disp: 0, size: 4, signed: false, post: true }, false),
                0xc => (t("extu.b"), Move { dst: n, src: m, keep: Some(1) }, false),
                0xd => (t("extu.w"), Move { dst: n, src: m, keep: Some(2) }, false),
                0xe => (t("exts.b"), Move { dst: n, src: m, keep: Some(1) }, false),
                0xf => (t("exts.w"), Move { dst: n, src: m, keep: Some(2) }, false),
                k => {
                    let name = ["", "", "", "", "", "", "", "not", "swap.b", "swap.w", "negc", "neg"][k as usize];
                    let op = match k {
                        0x7 => AluOp::Not,
                        0xb => AluOp::Neg,
                        _ => AluOp::Other,
                    };
                    (t(name), Alu { dst: n, src: Some(m), imm: None, op }, false)
                }
            }
        }
        0x7 => (format!("add #{imm8},r{n}"), AddImm { reg: n, imm: imm8 }, false),
        0x8 => match n {
            0x0 => (format!("mov.b r0,@({d4},r{m})"), Store { reg: 0, base: m, disp: d4, size: 1, push: false }, false),
            0x1 => (format!("mov.w r0,@({},r{m})", d4 * 2), Store { reg: 0, base: m, disp: d4 * 2, size: 2, push: false }, false),
            0x4 => (format!("mov.b @({d4},r{m}),r0"), Load { reg: 0, base: m, disp: d4, size: 1, signed: true, post: false }, false),
            0x5 => (format!("mov.w @({},r{m}),r0", d4 * 2), Load { reg: 0, base: m, disp: d4 * 2, size: 2, signed: true, post: false }, false),
            0x8 => (format!("cmp/eq #{imm8},r0"), Compare { reg: 0, with: None, imm: Some(imm8) }, false),
            0x9 => (format!("bt {:#x}", rel(imm8)), Branch { target: rel(imm8) }, false),
            0xb => (format!("bf {:#x}", rel(imm8)), Branch { target: rel(imm8) }, false),
            0xd => (format!("bt/s {:#x}", rel(imm8)), Branch { target: rel(imm8) }, true),
            0xf => (format!("bf/s {:#x}", rel(imm8)), Branch { target: rel(imm8) }, true),
            _ => word(op),
        },
        0x9 => {
            let at = (pc4 + 2 * d8 as i64) as u64;
            match image.u16(at) {
                Some(v) => {
                    let v = v as i16 as i32 as u32;
                    (format!("mov.w @({at:#x}),r{n}  ; {v:#x}"), Const { reg: n, value: v, pool: Some(at) }, false)
                }
                None => (format!("mov.w @({at:#x}),r{n}"), Clobber { reg: n }, false),
            }
        }
        0xa => (format!("bra {:#x}", rel(d12)), End { target: Some(rel(d12)), delayed: true }, true),
        0xb => (format!("bsr {:#x}", rel(d12)), Call { target: Some(rel(d12)), via: None }, true),
        0xc => match n {
            0x0 => (format!("mov.b r0,@({d8},gbr)"), StoreGbr { disp: d8, size: 1 }, false),
            0x1 => (format!("mov.w r0,@({},gbr)", d8 * 2), StoreGbr { disp: d8 * 2, size: 2 }, false),
            0x2 => (format!("mov.l r0,@({},gbr)", d8 * 4), StoreGbr { disp: d8 * 4, size: 4 }, false),
            0x3 => (format!("trapa #{d8}"), Other, false),
            0x4 => (format!("mov.b @({d8},gbr),r0"), LoadGbr { disp: d8, size: 1, signed: true }, false),
            0x5 => (format!("mov.w @({},gbr),r0", d8 * 2), LoadGbr { disp: d8 * 2, size: 2, signed: true }, false),
            0x6 => (format!("mov.l @({},gbr),r0", d8 * 4), LoadGbr { disp: d8 * 4, size: 4, signed: false }, false),
            0x7 => {
                let at = ((addr as i64 + 4) & !3) as u64 + 4 * d8 as u64;
                (format!("mova @({at:#x}),r0"), Const { reg: 0, value: at as u32, pool: None }, false)
            }
            0x8 => (format!("tst #{d8},r0"), Compare { reg: 0, with: None, imm: Some(d8) }, false),
            0x9 => (format!("and #{d8},r0"), Alu { dst: 0, src: None, imm: Some(d8), op: AluOp::And }, false),
            0xa => (format!("xor #{d8},r0"), Alu { dst: 0, src: None, imm: Some(d8), op: AluOp::Xor }, false),
            0xb => (format!("or #{d8},r0"), Alu { dst: 0, src: None, imm: Some(d8), op: AluOp::Or }, false),
            0xc => (format!("tst.b #{d8},@(r0,gbr)"), ByteGbr { imm: d8 as u8, op: None }, false),
            0xd => (format!("and.b #{d8},@(r0,gbr)"), ByteGbr { imm: d8 as u8, op: Some(AluOp::And) }, false),
            0xe => (format!("xor.b #{d8},@(r0,gbr)"), ByteGbr { imm: d8 as u8, op: Some(AluOp::Xor) }, false),
            _ => (format!("or.b #{d8},@(r0,gbr)"), ByteGbr { imm: d8 as u8, op: Some(AluOp::Or) }, false),
        },
        0xd => {
            let at = ((addr as i64 + 4) & !3) as u64 + 4 * d8 as u64;
            match image.u32(at) {
                Some(v) => (format!("mov.l @({at:#x}),r{n}  ; {v:#x}"), Const { reg: n, value: v, pool: Some(at) }, false),
                None => (format!("mov.l @({at:#x}),r{n}"), Clobber { reg: n }, false),
            }
        }
        0xe => (format!("mov #{imm8},r{n}"), Const { reg: n, value: imm8 as u32, pool: None }, false),
        _ => fpu(op, n, m),
    };
    Some(Insn { addr, size: 2, text, effect, delayed })
}

/// The SH-2E's floating-point instructions (0xFnmX). Their registers are not tracked: only
/// the general registers they move (post-increment, pre-decrement) get an effect.
fn fpu(op: u16, n: Reg, m: Reg) -> (String, Effect, bool) {
    use Effect::*;
    let f = |s: &str| (format!("{s} fr{m},fr{n}"), Other, false);
    match op & 0xf {
        0x0 => f("fadd"),
        0x1 => f("fsub"),
        0x2 => f("fmul"),
        0x3 => f("fdiv"),
        0x4 => (format!("fcmp/eq fr{m},fr{n}"), Other, false),
        0x5 => (format!("fcmp/gt fr{m},fr{n}"), Other, false),
        0x6 => (format!("fmov.s @(r0,r{m}),fr{n}"), Other, false),
        0x7 => (format!("fmov.s fr{m},@(r0,r{n})"), Other, false),
        0x8 => (format!("fmov.s @r{m},fr{n}"), Other, false),
        0x9 => (format!("fmov.s @r{m}+,fr{n}"), AddImm { reg: m, imm: 4 }, false),
        0xa => (format!("fmov.s fr{m},@r{n}"), Other, false),
        0xb => (format!("fmov.s fr{m},@-r{n}"), Store { reg: OTHER, base: n, disp: 0, size: 4, push: true }, false),
        0xc => f("fmov"),
        0xd => match m {
            0x0 => (format!("fsts fpul,fr{n}"), Other, false),
            0x1 => (format!("flds fr{n},fpul"), Other, false),
            0x2 => (format!("float fpul,fr{n}"), Other, false),
            0x3 => (format!("ftrc fr{n},fpul"), Other, false),
            0x4 => (format!("fneg fr{n}"), Other, false),
            0x5 => (format!("fabs fr{n}"), Other, false),
            0x6 => (format!("fsqrt fr{n}"), Other, false),
            0x8 => (format!("fldi0 fr{n}"), Other, false),
            0x9 => (format!("fldi1 fr{n}"), Other, false),
            _ => word(op),
        },
        0xe => (format!("fmac fr0,fr{m},fr{n}"), Other, false),
        _ => word(op),
    }
}

fn word(op: u16) -> (String, Effect, bool) {
    (format!(".word {op:#06x}"), Effect::Other, false)
}

fn insn(addr: u64, (text, effect, delayed): (String, Effect, bool)) -> Insn {
    Insn { addr, size: 2, text, effect, delayed }
}

/// Instructions from `addr` on.
pub fn disassemble(image: &Image, addr: u64, count: usize) -> Vec<Insn> {
    (0..count as u64).map_while(|i| decode(image, addr + 2 * i)).collect()
}

/// Instructions from `addr` on for `cpu`, each after the last (SH-2A instructions may be 4
/// bytes).
pub fn disassemble_as(image: &Image, addr: u64, count: usize, cpu: Cpu) -> Vec<Insn> {
    let mut out = Vec::with_capacity(count);
    let mut at = addr;
    while out.len() < count {
        let Some(i) = decode_as(image, at, cpu) else { break };
        at += u64::from(i.size);
        out.push(i);
    }
    out
}

/// Whether the SH-2A instruction starting with `op` is 32 bits long.
pub fn sh2a_is_32bit(op: u16) -> bool {
    match op >> 12 {
        // movi20, movi20s
        0x0 => matches!(op & 0xf, 0x0 | 0x1),
        // 12-bit displacement moves (0011nnnnmmmm0001), bit operations (0011nnnn0iii1001)
        0x3 => op & 0xf == 0x1 || (op & 0xf == 0x9 && op & 0x80 == 0),
        _ => false,
    }
}

/// The SH-2A's own instructions; `None` for the ones it shares with the SH-2E.
fn sh2a(image: &Image, addr: u64, op: u16) -> Option<Insn> {
    use Effect::*;
    let n = ((op >> 8) & 15) as Reg;
    let m = ((op >> 4) & 15) as Reg;
    let i3 = (op & 7) as u8;
    let one = |text: String, effect: Effect| Some(Insn { addr, size: 2, text, effect, delayed: false });
    if sh2a_is_32bit(op) {
        let lo = image.u16(addr + 2)?;
        let four = |text: String, effect: Effect| Some(Insn { addr, size: 4, text, effect, delayed: false });
        return match op >> 12 {
            0x0 => {
                // The 20-bit immediate: bits 7..4 of the first word, then the second word,
                // sign-extended; movi20s shifts it left 8.
                let imm = (((u32::from(op) >> 4) & 0xf) << 16 | u32::from(lo)) << 12;
                let imm = (imm as i32 >> 12) as u32;
                if op & 0xf == 0 {
                    four(format!("movi20 #{},r{n}", imm as i32), Const { reg: n, value: imm, pool: None })
                } else {
                    let v = imm << 8;
                    four(format!("movi20s #{},r{n}", v as i32), Const { reg: n, value: v, pool: None })
                }
            }
            _ if op & 0xf == 0x1 => {
                let d = i32::from(lo & 0xfff);
                match lo >> 12 {
                    0x0 => four(format!("mov.b r{m},@({d},r{n})"), Store { reg: m, base: n, disp: d, size: 1, push: false }),
                    0x1 => four(format!("mov.w r{m},@({},r{n})", d * 2), Store { reg: m, base: n, disp: d * 2, size: 2, push: false }),
                    0x2 => four(format!("mov.l r{m},@({},r{n})", d * 4), Store { reg: m, base: n, disp: d * 4, size: 4, push: false }),
                    0x3 => four(format!("fmov.s fr{m},@({},r{n})", d * 4), Other),
                    0x4 => four(format!("mov.b @({d},r{m}),r{n}"), Load { reg: n, base: m, disp: d, size: 1, signed: true, post: false }),
                    0x5 => four(format!("mov.w @({},r{m}),r{n}", d * 2), Load { reg: n, base: m, disp: d * 2, size: 2, signed: true, post: false }),
                    0x6 => four(format!("mov.l @({},r{m}),r{n}", d * 4), Load { reg: n, base: m, disp: d * 4, size: 4, signed: false, post: false }),
                    0x7 => four(format!("fmov.s @({},r{m}),fr{n}", d * 4), Other),
                    0x8 => four(format!("movu.b @({d},r{m}),r{n}"), Load { reg: n, base: m, disp: d, size: 1, signed: false, post: false }),
                    0x9 => four(format!("movu.w @({},r{m}),r{n}", d * 2), Load { reg: n, base: m, disp: d * 2, size: 2, signed: false, post: false }),
                    _ => four(format!(".long {:#010x}", u32::from(op) << 16 | u32::from(lo)), Other),
                }
            }
            _ => {
                let d = lo & 0xfff;
                let name = match lo >> 12 {
                    0x0 => "bclr.b",
                    0x1 => "bset.b",
                    0x2 => "bst.b",
                    0x3 => "bld.b",
                    0x4 => "band.b",
                    0x5 => "bor.b",
                    0x6 => "bxor.b",
                    0xb => "bldnot.b",
                    0xc => "bandnot.b",
                    0xd => "bornot.b",
                    _ => return four(format!(".long {:#010x}", u32::from(op) << 16 | u32::from(lo)), Other),
                };
                let i = (op >> 4) & 7;
                four(format!("{name} #{i},@({d},r{n})"), Other)
            }
        };
    }
    match op >> 12 {
        0x0 => match op & 0xff {
            0x4a => one(format!("stc tbr,r{n}"), Clobber { reg: n }),
            0x39 => one(format!("movrt r{n}"), Clobber { reg: n }),
            0x83 => one(format!("pref @r{n}"), Other),
            0x68 if n == 0 => one("nott".into(), Other),
            0x5b if n == 0 => one("resbank".into(), Other),
            0x6b if n == 0 => one("rts/n".into(), End { target: None, delayed: false }),
            0x7b => one(format!("rtv/n r{n}"), End { target: None, delayed: false }),
            _ => None,
        },
        0x4 => match op & 0xff {
            0x4a => one(format!("ldc r{n},tbr"), Other),
            0x4b => one(format!("jsr/n @r{n}"), Call { target: None, via: Some(n) }),
            0x80 => one(format!("mulr r0,r{n}"), Alu { dst: n, src: Some(0), imm: None, op: AluOp::Other }),
            0x81 => one(format!("clipu.b r{n}"), Clobber { reg: n }),
            0x84 => one(format!("divu r0,r{n}"), Alu { dst: n, src: Some(0), imm: None, op: AluOp::Other }),
            0x85 => one(format!("clipu.w r{n}"), Clobber { reg: n }),
            0x91 => one(format!("clips.b r{n}"), Clobber { reg: n }),
            0x94 => one(format!("divs r0,r{n}"), Alu { dst: n, src: Some(0), imm: None, op: AluOp::Other }),
            0x95 => one(format!("clips.w r{n}"), Clobber { reg: n }),
            // Post-increment stores and pre-decrement loads through r0: the pointer's change is
            // not tracked.
            0x8b => one(format!("mov.b r0,@r{n}+"), Store { reg: 0, base: n, disp: 0, size: 1, push: false }),
            0x9b => one(format!("mov.w r0,@r{n}+"), Store { reg: 0, base: n, disp: 0, size: 2, push: false }),
            0xab => one(format!("mov.l r0,@r{n}+"), Store { reg: 0, base: n, disp: 0, size: 4, push: false }),
            0xcb => one(format!("mov.b @-r{n},r0"), Clobber { reg: 0 }),
            0xdb => one(format!("mov.w @-r{n},r0"), Clobber { reg: 0 }),
            0xeb => one(format!("mov.l @-r{n},r0"), Clobber { reg: 0 }),
            0xe1 => one(format!("stbank r0,@r{n}"), Other),
            0xe5 => one(format!("ldbank @r{n},r0"), Clobber { reg: 0 }),
            0xf0 => one(format!("movmu.l r{n},@-r15"), Other),
            0xf1 => one(format!("movml.l r{n},@-r15"), Other),
            0xf4 => one(format!("movmu.l @r15+,r{n}"), Other),
            0xf5 => one(format!("movml.l @r15+,r{n}"), Other),
            _ => match op & 0xf {
                0xc => one(format!("shad r{m},r{n}"), Alu { dst: n, src: Some(m), imm: None, op: AluOp::Other }),
                0xd => one(format!("shld r{m},r{n}"), Alu { dst: n, src: Some(m), imm: None, op: AluOp::Other }),
                _ => None,
            },
        },
        0x8 => match n {
            0x3 => one(format!("jsr/n @@({},tbr)", (op & 0xff) * 4), Call { target: None, via: None }),
            0x6 => {
                let r = m;
                let name = if op & 8 == 0 { "bclr" } else { "bset" };
                one(format!("{name} #{i3},r{r}"), Clobber { reg: r })
            }
            0x7 => {
                let r = m;
                if op & 8 == 0 { one(format!("bst #{i3},r{r}"), Clobber { reg: r }) } else { one(format!("bld #{i3},r{r}"), Other) }
            }
            _ => None,
        },
        0xf => match op & 0xff {
            _ if op == 0xf3fd => one("fschg".into(), Other),
            0xbd if n.is_multiple_of(2) => one(format!("fcnvds dr{n},fpul"), Other),
            0xad if n.is_multiple_of(2) => one(format!("fcnvsd fpul,dr{n}"), Other),
            _ => None,
        },
        _ => None,
    }
}
