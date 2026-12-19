//! What refers to an address, and what each call is given.
//!
//! Controller code names a table by loading its address into a register (on SH-2, from a
//! literal pool) and calling a lookup routine. Following the straight-line code before a call
//! gives the call's arguments: constants (table and axis addresses) and values read from
//! memory (RAM variables such as engine speed and load).

use std::collections::BTreeMap;

use serde::Serialize;

use crate::{Effect, Image, Insn, Reg, sh};

/// A value as far as straight-line code shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Value {
    /// A constant (often an address).
    Const { value: u32 },
    /// Read from memory at `addr` (`size` bytes), then shifted right by `shift` bits (left if
    /// negative) and narrowed to `keep` bytes.
    Mem { addr: u32, size: u8, shift: i8, keep: Option<u8> },
}

impl Value {
    pub fn constant(&self) -> Option<u32> {
        match *self {
            Value::Const { value } => Some(value),
            _ => None,
        }
    }

    /// Short text: `0x9b3c`, `mem16[0xffff8464]>>8`.
    pub fn describe(&self) -> String {
        match *self {
            Value::Const { value } => format!("{value:#x}"),
            Value::Mem { addr, size, shift, keep } => {
                let mut s = format!("mem{}[{addr:#x}]", 8 * size as u32);
                if shift > 0 {
                    s += &format!(">>{shift}");
                } else if shift < 0 {
                    s += &format!("<<{}", -shift);
                }
                if let Some(k) = keep.filter(|&k| k < size || shift != 0) {
                    s += &format!(" (low {} bits)", 8 * k as u32);
                }
                s
            }
        }
    }
}

/// A call and what it is given.
#[derive(Debug, Clone, Serialize)]
pub struct CallSite {
    /// Address of the call instruction.
    pub at: u64,
    /// The routine called, when the code shows it.
    pub target: Option<u64>,
    /// Registers with a known value at the call (delay slot included).
    pub regs: BTreeMap<Reg, Value>,
    /// Values stored on the stack before the call, by offset from the stack pointer at the call.
    pub stack: BTreeMap<i32, (u8, Value)>,
}

impl CallSite {
    /// Every argument as text: `r4=0x9b3c`, `stack+2=mem16[0xffff8600]`.
    pub fn describe(&self) -> Vec<String> {
        let mut v: Vec<String> = self.regs.iter().map(|(r, x)| format!("r{r}={}", x.describe())).collect();
        v.extend(self.stack.iter().map(|(o, (_, x))| format!("stack+{o}={}", x.describe())));
        v
    }
}

/// How far back from a call the straight-line code is followed.
const WINDOW: u64 = 40;

/// Follow the straight-line code that ends with the call at `at` (and its delay slot).
pub fn call_site(image: &Image, at: u64) -> Option<CallSite> {
    let call = sh::decode(image, at)?;
    let (target, via) = match call.effect {
        Effect::Call { target, via } => (target, via),
        // `jmp @rn`: a tail call when rn holds a routine's address (the caller's frame popped,
        // its arguments set, the callee returning to the caller's caller).
        Effect::End { target: None, delayed: true } if image.u16(at).is_some_and(|op| op & 0xf0ff == 0x402b) => {
            (None, Some(((image.u16(at)? >> 8) & 0xf) as Reg))
        }
        _ => return None,
    };
    // Start after the last instruction that ends straight-line code.
    let mut start = at.saturating_sub(2 * WINDOW).max(image.base);
    let mut a = at;
    while a > start {
        a -= 2;
        if let Some(i) = sh::decode(image, a)
            && matches!(i.effect, Effect::End { .. })
        {
            start = a + 4; // past its delay slot
            break;
        }
    }
    let mut st = State::default();
    let mut pending_call = false;
    let mut a = start;
    while a <= at + 2 {
        let Some(i) = sh::decode(image, a) else { break };
        if a != at {
            st.step(&i);
        }
        if pending_call && a != at + 2 {
            // The previous call (after its delay slot) leaves r0–r7 unknown.
            for r in 0..8 {
                st.regs.remove(&r);
            }
            pending_call = false;
        }
        if a < at && matches!(i.effect, Effect::Call { .. }) {
            pending_call = true;
        }
        a += 2;
    }
    let target = target.or_else(|| via.and_then(|r| st.regs.get(&r)?.constant().map(u64::from)));
    let stack = st.stack.iter().map(|(&o, &(size, v))| (o - st.sp, (size, v))).filter(|(o, _)| *o >= 0).collect();
    Some(CallSite { at, target, regs: st.regs, stack })
}

#[derive(Default)]
struct State {
    regs: BTreeMap<Reg, Value>,
    /// Stack slots by offset from the stack pointer at the start.
    stack: BTreeMap<i32, (u8, Value)>,
    /// Stack pointer relative to the start.
    sp: i32,
    /// GBR, when a constant.
    gbr: Option<u32>,
}

impl State {
    fn step(&mut self, i: &Insn) {
        match i.effect {
            Effect::Const { reg, value, .. } => {
                self.regs.insert(reg, Value::Const { value });
            }
            Effect::Load { reg, base, disp, size, post, .. } => {
                let v = match self.regs.get(&base) {
                    Some(Value::Const { value }) => Some(Value::Mem { addr: value.wrapping_add(disp as u32), size, shift: 0, keep: None }),
                    _ if base == 15 => self.stack.get(&(self.sp + disp)).map(|s| s.1),
                    _ => None,
                };
                if post {
                    self.add(base, size as i32);
                }
                set(&mut self.regs, reg, v);
            }
            Effect::Store { reg, base, disp, size, push } => {
                if base == 15 {
                    if push {
                        self.sp -= size as i32;
                    }
                    let off = self.sp + if push { 0 } else { disp };
                    match self.regs.get(&reg) {
                        Some(&v) => {
                            self.stack.insert(off, (size, v));
                        }
                        None => {
                            self.stack.remove(&off);
                        }
                    }
                } else if push {
                    self.regs.remove(&base);
                }
            }
            Effect::Move { dst, src, keep } => {
                let v = self.regs.get(&src).copied().map(|v| match (v, keep) {
                    (Value::Const { value }, Some(k)) => Value::Const { value: value & mask(k) },
                    (Value::Mem { addr, size, shift, keep: old }, Some(k)) => Value::Mem { addr, size, shift, keep: Some(old.map_or(k, |o| o.min(k))) },
                    (v, None) => v,
                });
                set(&mut self.regs, dst, v);
            }
            Effect::Shift { reg, by } => {
                let v = self.regs.get(&reg).copied().map(|v| match v {
                    Value::Const { value } => Value::Const { value: if by > 0 { value >> by } else { value << -by } },
                    Value::Mem { addr, size, shift, keep } => Value::Mem { addr, size, shift: shift + by, keep },
                });
                set(&mut self.regs, reg, v);
            }
            Effect::AddImm { reg, imm } => self.add(reg, imm),
            Effect::Alu { dst, src, imm, op } => {
                let k = |r: Reg| self.regs.get(&r).and_then(Value::constant);
                let b = match (src, imm) {
                    (Some(s), _) => k(s),
                    (None, Some(i)) => Some(i as u32),
                    _ => None,
                };
                let v = alu(op, k(dst), b).map(|value| Value::Const { value });
                set(&mut self.regs, dst, v);
            }
            Effect::LoadIdx { reg, base, size, .. } => {
                let k = |r: Reg| self.regs.get(&r).and_then(Value::constant);
                let v = match (k(0), k(base)) {
                    (Some(a), Some(b)) => Some(Value::Mem { addr: a.wrapping_add(b), size, shift: 0, keep: None }),
                    _ => None,
                };
                set(&mut self.regs, reg, v);
            }
            Effect::FromMacl { reg } | Effect::Clobber { reg } => {
                self.regs.remove(&reg);
            }
            Effect::SetGbr { reg } => self.gbr = self.regs.get(&reg).and_then(Value::constant),
            Effect::GetGbr { reg } => set(&mut self.regs, reg, self.gbr.map(|value| Value::Const { value })),
            Effect::LoadGbr { disp, size, .. } => {
                let v = self.gbr.map(|g| Value::Mem { addr: g.wrapping_add(disp as u32), size, shift: 0, keep: None });
                set(&mut self.regs, 0, v);
            }
            _ => {}
        }
    }
}

impl State {
    /// `reg` += `imm` (the stack pointer is followed).
    fn add(&mut self, reg: Reg, imm: i32) {
        if reg == 15 {
            self.sp += imm;
        }
        let v = match self.regs.get(&reg) {
            Some(Value::Const { value }) => Some(Value::Const { value: value.wrapping_add(imm as u32) }),
            _ => None,
        };
        set(&mut self.regs, reg, v);
    }
}

/// The constant an [`Effect::Alu`] gives, when its operands are constants.
pub fn alu(op: crate::AluOp, dst: Option<u32>, src: Option<u32>) -> Option<u32> {
    use crate::AluOp::*;
    Some(match op {
        And => dst? & src?,
        Or => dst? | src?,
        Xor => dst? ^ src?,
        Add => dst?.wrapping_add(src?),
        Sub => dst?.wrapping_sub(src?),
        Not => !src?,
        Neg => 0u32.wrapping_sub(src?),
        Sar => ((dst? as i32) >> src?.min(31)) as u32,
        Other => return None,
    })
}

fn mask(bytes: u8) -> u32 {
    if bytes >= 4 { u32::MAX } else { (1u32 << (8 * bytes as u32)) - 1 }
}

fn set(regs: &mut BTreeMap<Reg, Value>, r: Reg, v: Option<Value>) {
    match v {
        Some(v) => {
            regs.insert(r, v);
        }
        None => {
            regs.remove(&r);
        }
    }
}

/// Every call in the image whose target the code shows.
pub fn call_sites(image: &Image) -> Vec<CallSite> {
    let mut out = Vec::new();
    let mut a = image.base;
    while a + 2 <= image.base + image.len() as u64 {
        if let Some(op) = image.u16(a)
            && (op & 0xf0ff == 0x400b || op >> 12 == 0xb)
            && let Some(c) = call_site(image, a)
            && c.target.is_some_and(|t| image.holds(t))
        {
            out.push(c);
        }
        a += 2;
    }
    out
}

/// Every tail call: a `jmp @rn` whose register the straight-line code before it sets to an
/// address in the image. A jump to a constant address inside a routine looks the same; the
/// instruction's text (`jmp`) tells the two apart for whoever reads it.
pub fn tail_calls(image: &Image) -> Vec<CallSite> {
    let mut out = Vec::new();
    let mut a = image.base;
    while a + 2 <= image.base + image.len() as u64 {
        if image.u16(a).is_some_and(|op| op & 0xf0ff == 0x402b)
            && let Some(c) = call_site(image, a)
            && c.target.is_some_and(|t| image.holds(t))
        {
            out.push(c);
        }
        a += 2;
    }
    out
}

/// Where the code refers to an address.
#[derive(Debug, Clone, Serialize)]
pub struct Reference {
    /// The literal-pool slot holding the address, if it came from one.
    pub pool: Option<u64>,
    /// The instruction that loads it.
    pub at: Option<u64>,
    pub text: Option<String>,
}

/// Literal-pool slots holding `addr` (32-bit, or a 16-bit value that sign-extends to it) and
/// the instructions that load them. Addresses reached as base + offset are not found here:
/// call sites show those.
pub fn references(image: &Image, addr: u32) -> Vec<Reference> {
    let mut out = Vec::new();
    let end = image.base + image.len() as u64;
    let short = (addr as i32 >= -0x8000 && (addr as i32) < 0x8000).then_some(addr as u16);
    let mut slot = image.base;
    while slot + 2 <= end {
        let long = slot.is_multiple_of(4) && image.u32(slot) == Some(addr);
        let word = short.is_some() && image.u16(slot) == short;
        if long || word {
            let mut loads = Vec::new();
            let lo = slot.saturating_sub(if long { 1020 } else { 510 }).max(image.base);
            let mut a = lo & !1;
            while a < slot {
                if let Some(i) = sh::decode(image, a)
                    && let Effect::Const { pool: Some(p), value, .. } = i.effect
                    && p == slot
                    && value == addr
                {
                    loads.push(i);
                }
                a += 2;
            }
            if loads.is_empty() && long {
                out.push(Reference { pool: Some(slot), at: None, text: None });
            }
            for i in loads {
                out.push(Reference { pool: Some(slot), at: Some(i.addr), text: Some(i.text) });
            }
        }
        slot += 2;
    }
    out
}

/// An instruction loading a constant from a literal pool.
#[derive(Debug, Clone, Serialize)]
pub struct ConstLoad {
    pub at: u64,
    pub value: u32,
    pub text: String,
}

/// Every literal-pool load of a constant in `lo..=hi`: who uses a peripheral's registers or a
/// region of RAM.
pub fn constants_in(image: &Image, lo: u32, hi: u32) -> Vec<ConstLoad> {
    let mut out = Vec::new();
    let mut a = image.base;
    while a + 2 <= image.base + image.len() as u64 {
        if let Some(i) = sh::decode(image, a)
            && let Effect::Const { value, pool: Some(_), .. } = i.effect
            && (lo..=hi).contains(&value)
        {
            out.push(ConstLoad { at: a, value, text: i.text });
        }
        a += 2;
    }
    out
}

/// Literal-pool loads of constants by the instructions in `from..to`.
pub fn constants_in_span(image: &Image, from: u64, to: u64) -> Vec<ConstLoad> {
    let mut out = Vec::new();
    let mut a = from & !1;
    while a < to {
        if let Some(i) = sh::decode(image, a)
            && let Effect::Const { value, pool: Some(_), .. } = i.effect
        {
            out.push(ConstLoad { at: a, value, text: i.text });
        }
        a += 2;
    }
    out
}
