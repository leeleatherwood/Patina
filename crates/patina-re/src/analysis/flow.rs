//! Following data through code: where the bytes of a buffer end up.
//!
//! A controller unpacks a received message in a handler: it reads the message's bytes from a
//! receive buffer, shifts and masks them into signals and stores those in RAM variables, where
//! the rest of the code reads them. [`trace`] runs through a routine once, in address order,
//! tracking for every register which bytes of the buffer its value comes from (through moves,
//! shifts, masks, arithmetic, multiplies and stack slots), and records every store of such a
//! value with its address. At a branch target the values arriving from every branch to it are
//! merged; loops are not followed round.
//!
//! The same walk serves the other direction: for a message the controller sends, every store
//! into its transmit buffer is recorded with what the stored value is made of — the RAM
//! variables and calibration constants it was computed from, and the expression (shifts,
//! masks, sums, products, calls) that computed it.
//!
//! [`dispatch`] finds the handler of a message: the place where code compares a received
//! identifier with this message's, and the routine it then calls.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::{AluOp, Effect, Image, Insn, Reg, analysis::code, sh};

/// What a register holds.
#[derive(Debug, Clone, Default, PartialEq)]
struct Val {
    /// A known constant.
    k: Option<u32>,
    /// Bytes of the buffer the value comes from.
    from: BTreeSet<u8>,
    /// Memory outside the buffer and the stack it was computed from.
    src: BTreeSet<u32>,
    /// How it was computed, when not a constant (`None`: not known).
    expr: Option<String>,
    /// High bits known to be zero.
    hi: u8,
    /// Low bits known to be zero.
    lz: u8,
}

/// Longest expression kept; longer ones become unknown (their sources are kept).
const EXPR: usize = 200;

fn mk(s: String) -> Option<String> {
    (s.len() <= EXPR).then_some(s)
}

impl Val {
    fn konst(k: u32) -> Self {
        Val { k: Some(k), hi: k.leading_zeros() as u8, lz: k.trailing_zeros() as u8, ..Val::default() }
    }

    /// The bits that can be set.
    fn possible(&self) -> u32 {
        if self.hi >= 32 || self.lz >= 32 {
            return 0;
        }
        (u32::MAX >> self.hi) & (u32::MAX << self.lz)
    }

    fn bits(mut self, hi: u8, lz: u8) -> Self {
        self.hi = hi.min(32);
        self.lz = lz.min(32);
        if self.k.is_none() && self.possible() == 0 {
            return Val { from: self.from, src: self.src, ..Val::konst(0) };
        }
        self
    }

    /// The value as text: the constant, the expression, or `?`.
    fn show(&self) -> String {
        match (self.k, &self.expr) {
            (Some(k), _) => format!("{k:#x}"),
            (None, Some(e)) => e.clone(),
            _ => "?".into(),
        }
    }

    /// A value computed from `parts` as `expr` (its constant, if all parts are constant, is `k`).
    fn of(parts: &[&Val], k: Option<u32>, expr: String) -> Val {
        let mut v = Val { k, ..Val::default() };
        for p in parts {
            v.from.extend(p.from.iter().copied());
            v.src.extend(p.src.iter().copied());
        }
        if k.is_none() {
            v.expr = mk(expr);
        }
        v
    }

    fn merge(&self, o: &Val) -> Val {
        let k = if self.k == o.k { self.k } else { None };
        let expr = if k.is_some() { None } else { merge_expr(&self.show(), &o.show()) };
        Val {
            k,
            from: self.from.union(&o.from).copied().collect(),
            src: self.src.union(&o.src).copied().collect(),
            expr,
            hi: self.hi.min(o.hi),
            lz: self.lz.min(o.lz),
        }
    }
}

/// Split `s` at top-level occurrences of `sep` (outside brackets).
pub fn split_top<'a>(s: &'a str, sep: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let (mut depth, mut start) = (0i32, 0);
    let b = s.as_bytes();
    let mut k = 0;
    while k < s.len() {
        match b[k] {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth -= 1,
            _ if depth == 0 && s[k..].starts_with(sep) => {
                out.push(&s[start..k]);
                k += sep.len();
                start = k;
                continue;
            }
            _ => {}
        }
        k += 1;
    }
    out.push(&s[start..]);
    out
}

/// The inside of `name(…)` when `e` is exactly that.
pub fn call_inner<'a>(e: &'a str, name: &str) -> Option<&'a str> {
    let inner = e.strip_prefix(name)?.strip_prefix('(')?.strip_suffix(')')?;
    // The closing bracket must be the opening one's.
    (split_top(inner, ")").len() == 1).then_some(inner)
}

/// `(x | c)` as (x, [c…]) where c is a constant or `one_of(…)` of constants; otherwise (e, []).
fn or_consts(e: &str) -> (String, Vec<String>) {
    if let Some(inner) = call_inner(e, "") {
        let parts = split_top(inner, " | ");
        if parts.len() >= 2 {
            let last = parts[parts.len() - 1];
            let consts: Vec<String> = match call_inner(last, "one_of") {
                Some(l) => split_top(l, ", ").into_iter().map(str::to_string).collect(),
                None if last.starts_with("0x") => vec![last.to_string()],
                None => Vec::new(),
            };
            if !consts.is_empty() {
                let rest = parts[..parts.len() - 1].join(" | ");
                let x = if parts.len() > 2 { format!("({rest})") } else { rest };
                return (x, consts);
            }
        }
    }
    (e.to_string(), Vec::new())
}

/// One value or another, as code joining two paths leaves it. Flag bits set on one path and
/// not the other read `(x | one_of(0x4, 0))`.
fn merge_expr(a: &str, b: &str) -> Option<String> {
    let mut alts: Vec<String> = Vec::new();
    for e in [a, b] {
        match call_inner(e, "either") {
            Some(inner) => alts.extend(split_top(inner, ", ").into_iter().map(str::to_string)),
            None => alts.push(e.to_string()),
        }
    }
    let mut seen = BTreeSet::new();
    alts.retain(|x| seen.insert(x.clone()));
    if alts.len() == 1 {
        return mk(alts.remove(0));
    }
    // (x & ~c) on one path, (x | c) on the other: bit c set or not.
    if alts.len() == 2 {
        let unsign = |e: &str| e.replace("smem", "mem").replace("sB", "B");
        let and_or = |a: &str, b: &str| -> Option<String> {
            let (ia, ib) = (call_inner(a, "")?, call_inner(b, "")?);
            let (pa, pb) = (split_top(ia, " & "), split_top(ib, " | "));
            if pa.len() != 2 || pb.len() != 2 || unsign(pa[0]) != unsign(pb[0]) {
                return None;
            }
            let m = u32::from_str_radix(pa[1].strip_prefix("0x")?, 16).ok()?;
            let c = u32::from_str_radix(pb[1].strip_prefix("0x")?, 16).ok()?;
            (c.count_ones() >= 1 && (!m & 0xff) == c).then(|| format!("(({} & {}) | one_of({}, 0))", unsign(pa[0]), pa[1], pb[1]))
        };
        if let Some(e) = and_or(&alts[0], &alts[1]).or_else(|| and_or(&alts[1], &alts[0])) {
            return mk(e);
        }
    }
    let parts: Vec<(String, Vec<String>)> = alts.iter().map(|x| or_consts(x)).collect();
    if parts.iter().all(|p| p.0 == parts[0].0) {
        let mut cs: Vec<String> = Vec::new();
        for (_, c) in &parts {
            if c.is_empty() {
                cs.push("0".into());
            }
            cs.extend(c.iter().cloned());
        }
        let mut seen = BTreeSet::new();
        cs.retain(|x| seen.insert(x.clone()));
        return mk(format!("({} | one_of({}))", parts[0].0, cs.join(", ")));
    }
    mk(format!("either({})", alts.join(", ")))
}

/// `v << n`, written so a later `>> n` can undo it (only when no bits are lost).
fn shl(v: &Val, n: u8) -> Val {
    if n == 0 {
        return v.clone();
    }
    let k = v.k.map(|k| if n >= 32 { 0 } else { k << n });
    let e = v.show();
    let text = if v.hi >= n {
        match split_shift(&e, " << ") {
            Some((x, a)) => format!("({x} << {})", a + u32::from(n)),
            None => format!("({e} << {n})"),
        }
    } else {
        format!("lsl32({e}, {n})")
    };
    Val::of(&[v], k, text).bits(v.hi.saturating_sub(n), v.lz.saturating_add(n))
}

/// `v >> n` (logical).
fn shr(v: &Val, n: u8) -> Val {
    if n == 0 {
        return v.clone();
    }
    let k = v.k.map(|k| if n >= 32 { 0 } else { k >> n });
    let e = v.show();
    let n32 = u32::from(n);
    let text = if let Some((x, a)) = split_shift(&e, " << ") {
        // A lossless left shift undone.
        match a.cmp(&n32) {
            std::cmp::Ordering::Equal => x.to_string(),
            std::cmp::Ordering::Greater => format!("({x} << {})", a - n32),
            std::cmp::Ordering::Less => format!("({x} >> {})", n32 - a),
        }
    } else if let Some((x, a)) = split_shift(&e, " >> ") {
        format!("({x} >> {})", a + n32)
    } else {
        format!("({e} >> {n})")
    };
    Val::of(&[v], k, text).bits(v.hi.saturating_add(n), v.lz.saturating_sub(n))
}

/// `(x << a)` or `(x >> a)` as (x, a).
fn split_shift<'a>(e: &'a str, op: &str) -> Option<(&'a str, u32)> {
    let inner = call_inner(e, "")?;
    let parts = split_top(inner, op);
    if parts.len() != 2 {
        return None;
    }
    Some((parts[0], parts[1].parse().ok()?))
}

/// `v & c`, dropping masks that change nothing.
fn and_const(v: &Val, c: u32, keep: &Val) -> Val {
    let p = v.possible();
    if v.k.is_none() && p & !c == 0 {
        return v.clone();
    }
    let k = v.k.map(|x| x & c);
    let hi = v.hi.max(c.leading_zeros() as u8);
    let lz = v.lz.max(c.trailing_zeros() as u8);
    let mut e = v.show();
    // A sign-extended load masked within its own width is the plain load.
    if let Some(bits) = signed_load_bits(&e)
        && u64::from(c) < (1u64 << bits)
    {
        e.remove(0);
    }
    Val::of(&[v, keep], k, format!("({e} & {c:#x})")).bits(hi, lz)
}

/// The width of a sign-extended load written `smemN[…]` or `sBk` / `sBa_b`.
fn signed_load_bits(e: &str) -> Option<u32> {
    if let Some(r) = e.strip_prefix("sB") {
        return match r.split_once('_') {
            None if r.chars().all(|c| c.is_ascii_digit()) => Some(8),
            Some((a, b)) => Some(8 * (b.parse::<u32>().ok()? - a.parse::<u32>().ok()? + 1)),
            _ => None,
        };
    }
    [8u32, 16].into_iter().find(|b| single_load(e, &format!("smem{b}[")))
}

#[derive(Debug, Clone, Default, PartialEq)]
struct St {
    regs: BTreeMap<Reg, Val>,
    macl: Val,
    /// Stack slots by offset from the stack pointer at entry.
    stack: BTreeMap<i32, Val>,
    sp: i32,
    /// The T flag: the last comparison.
    t: Val,
    /// GBR, the global base register (data addressed from it).
    gbr: Val,
}

impl St {
    fn get(&self, r: Reg) -> Val {
        self.regs.get(&r).cloned().unwrap_or_default()
    }

    fn set(&mut self, r: Reg, v: Val) {
        if v == Val::default() {
            self.regs.remove(&r);
        } else {
            self.regs.insert(r, v);
        }
    }

    fn merge(&self, o: &St) -> St {
        let keys: BTreeSet<Reg> = self.regs.keys().chain(o.regs.keys()).copied().collect();
        let mut regs = BTreeMap::new();
        for r in keys {
            let v = self.get(r).merge(&o.get(r));
            if v != Val::default() {
                regs.insert(r, v);
            }
        }
        let skeys: BTreeSet<i32> = self.stack.keys().chain(o.stack.keys()).copied().collect();
        let stack = skeys
            .into_iter()
            .map(|k| {
                let (a, b) = (self.stack.get(&k).cloned().unwrap_or_default(), o.stack.get(&k).cloned().unwrap_or_default());
                (k, a.merge(&b))
            })
            .collect();
        St {
            regs,
            macl: self.macl.merge(&o.macl),
            stack,
            sp: if self.sp == o.sp { self.sp } else { self.sp.min(o.sp) },
            t: self.t.merge(&o.t),
            gbr: self.gbr.merge(&o.gbr),
        }
    }
}

/// A store of a value derived from the buffer.
#[derive(Debug, Clone, Serialize)]
pub struct Write {
    /// The store instruction.
    pub at: u64,
    /// Where it stores, when the code shows it.
    pub addr: Option<u32>,
    pub size: u8,
    /// Bytes of the buffer the value comes from.
    pub from: Vec<u8>,
    /// How it is computed from them (`B3`: byte 3; `B0_1`: bytes 0–1 as one big-endian value).
    pub value: String,
    pub text: String,
}

/// A store into the buffer (a message being filled in before it is sent).
#[derive(Debug, Clone, Serialize)]
pub struct Fill {
    /// The store instruction.
    pub at: u64,
    /// Bytes of the buffer written.
    pub bytes: Vec<u8>,
    pub size: u8,
    /// The value: a constant, or how it was computed (`?` where the walk lost it). A store
    /// narrower than the value keeps its low bytes.
    pub value: String,
    /// How many low bits of the value can be set.
    pub bits: u8,
    /// Memory it was computed from (RAM variables; addresses inside the image are calibration).
    pub sources: Vec<u32>,
    pub text: String,
}

/// A comparison of a value derived from the buffer (a limit, a code the controller checks for).
#[derive(Debug, Clone, Serialize)]
pub struct Compare {
    pub at: u64,
    pub from: Vec<u8>,
    /// The comparison as an expression (`((B3 & 0x40) == 0)` for a bit test).
    pub expr: String,
    /// The constant it is compared with, when the code shows it.
    pub with: Option<u32>,
    pub text: String,
}

/// A call given a value derived from the buffer.
#[derive(Debug, Clone, Serialize)]
pub struct CallUse {
    pub at: u64,
    pub target: Option<u64>,
    /// Argument registers and the buffer bytes in each.
    pub args: BTreeMap<Reg, Vec<u8>>,
}

/// A call passing a RAM address in an argument register: the routine called can read and
/// write the memory through it.
#[derive(Debug, Clone, Serialize)]
pub struct PointerArg {
    pub at: u64,
    pub target: u64,
    pub reg: Reg,
    pub addr: u32,
    /// Every argument (r4 onwards), as the caller computes it.
    pub args: Vec<String>,
}

/// Whether `a` is in on-chip RAM (or the registers above it), where variables live.
fn is_ram(a: u32) -> bool {
    a >= sh::ONCHIP_BASE
}

/// What a routine does with a buffer.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Trace {
    /// Each read of the buffer: instruction, and the bytes read.
    pub reads: Vec<(u64, Vec<u8>)>,
    pub writes: Vec<Write>,
    /// Stores into the buffer.
    pub fills: Vec<Fill>,
    pub compares: Vec<Compare>,
    pub calls: Vec<CallUse>,
    /// Calls passing RAM addresses.
    pointer_args: Vec<PointerArg>,
    /// Reads from known addresses outside the buffer (instruction, address, size): the
    /// routine's other inputs, and the way to find the buffer when it is not known.
    pub other_reads: Vec<(u64, u32, u8)>,
    /// Stores to known addresses outside the buffer and the stack.
    other_writes: Vec<(u64, u32, u8)>,
    /// Stack slots read before anything here wrote them (offsets from the stack pointer at the
    /// start): values the caller left, such as a pointer to the buffer.
    pub entry_slots: Vec<i32>,
    /// Where the walk stopped.
    pub end: u64,
}

/// Instructions followed at most.
const MAX: usize = 2000;

/// Run through the routine at `start`, the buffer being `len` bytes at `buffer` (or no buffer:
/// then `other_reads` lists what the routine reads).
pub fn trace(image: &Image, start: u64, buffer: Option<(u32, u8)>, entry: &[(Reg, u32)]) -> Trace {
    trace_with(image, start, buffer, entry, &[])
}

/// [`trace`] with stack slots (offsets from the stack pointer at `start`) holding constants at
/// the start, as a caller leaves them — a pointer to the buffer, say.
pub fn trace_with(image: &Image, start: u64, buffer: Option<(u32, u8)>, entry: &[(Reg, u32)], stack: &[(i32, u32)]) -> Trace {
    let mut out = Trace::default();
    let mut st = St::default();
    for &(r, k) in entry {
        st.set(r, Val::konst(k));
    }
    for &(off, k) in stack {
        st.stack.insert(off, Val::konst(k));
    }
    let in_buf = |addr: u32, size: u8| -> Option<BTreeSet<u8>> {
        let (b, len) = buffer?;
        let lo = addr.checked_sub(b)?;
        (lo < u32::from(len)).then(|| (lo..(lo + u32::from(size)).min(u32::from(len))).map(|x| x as u8).collect())
    };
    // States waiting at branch targets.
    let mut pending: BTreeMap<u64, St> = BTreeMap::new();
    let mut furthest = start;
    let mut a = start;
    let mut live = true; // whether the previous instruction falls through
    let mut steps = 0;
    while steps < MAX {
        steps += 1;
        if let Some(w) = pending.remove(&a) {
            st = if live { st.merge(&w) } else { w };
            live = true;
        }
        let Some(i) = sh::decode(image, a) else { break };
        if !live {
            // Unreachable from what was followed: skip to the next waiting target.
            match pending.keys().next().copied() {
                Some(t) if t > a => {
                    a = t;
                    continue;
                }
                _ => break,
            }
        }
        let delay = if i.delayed { sh::decode(image, a + 2) } else { None };
        // The delay slot runs before the branch takes effect.
        if let Some(d) = &delay {
            step(&mut st, d, &in_buf, &mut out);
        }
        match i.effect {
            Effect::Branch { target } => {
                if target > a {
                    let s = pending.get(&target).map_or(st.clone(), |w| w.merge(&st));
                    pending.insert(target, s);
                    furthest = furthest.max(target);
                }
            }
            Effect::End { target, .. } => {
                if let Some(t) = target.filter(|&t| t > a) {
                    let s = pending.get(&t).map_or(st.clone(), |w| w.merge(&st));
                    pending.insert(t, s);
                    furthest = furthest.max(t);
                }
                live = false;
                if pending.keys().all(|&t| t <= a) && a >= furthest {
                    out.end = a;
                    break;
                }
            }
            _ => step(&mut st, &i, &in_buf, &mut out),
        }
        if let Effect::Call { .. } = i.effect {
            // Arguments, then the caller-saved registers are gone; r0 holds the result.
            let mut args = BTreeMap::new();
            for r in 4..=7 {
                let f = st.get(r).from;
                if !f.is_empty() {
                    args.insert(r, f.into_iter().collect());
                }
            }
            let target = code::call_site(image, a).and_then(|c| c.target);
            let given: Vec<Val> = (4..=7).map(|r| st.get(r)).collect();
            if !args.is_empty() {
                out.calls.push(CallUse { at: a, target, args });
            }
            for r in 0..=7 {
                st.regs.remove(&r);
            }
            // The result: what the routine returns, from what it was given.
            let mut last = given.len();
            while last > 0 && given[last - 1] == Val::default() {
                last -= 1;
            }
            let shown: Vec<String> = given[..last].iter().map(Val::show).collect();
            if let Some(t) = target {
                for (r, v) in (4..=7).zip(&given) {
                    if let Some(k) = v.k.filter(|&k| is_ram(k)) {
                        out.pointer_args.push(PointerArg { at: a, target: t, reg: r, addr: k, args: shown.clone() });
                    }
                }
            }
            let name = target.map_or_else(|| "call".to_string(), |t| format!("call_{t:x}"));
            let parts: Vec<&Val> = given.iter().collect();
            let mut r0 = Val::of(&parts, None, format!("{name}({})", shown.join(", ")));
            r0.from.clear();
            st.set(0, r0);
        }
        a += if delay.is_some() { 4 } else { 2 };
        out.end = a;
    }
    out
}

type InBuf<'a> = &'a dyn Fn(u32, u8) -> Option<BTreeSet<u8>>;

/// Whether `e` is one load written `prefix…]`.
fn single_load(e: &str, prefix: &str) -> bool {
    let Some(rest) = e.strip_prefix(prefix) else { return false };
    let mut depth = 1;
    for (k, c) in rest.char_indices() {
        match c {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return k == rest.len() - 1;
                }
            }
            _ => {}
        }
    }
    false
}

fn mem(size: u8, signed: bool) -> String {
    format!("{}{}", if signed && size < 4 { "smem" } else { "mem" }, 8 * u32::from(size))
}

/// A load: from a stack slot, the buffer, or elsewhere. `base` is the address register's value
/// when the address is not known.
#[allow(clippy::too_many_arguments)]
fn load(st: &St, i: &Insn, addr: Option<u32>, size: u8, signed: bool, stack: Option<i32>, base: &Val, in_buf: InBuf, out: &mut Trace) -> Val {
    if let Some(off) = stack {
        return match st.stack.get(&off) {
            Some(v) => v.clone(),
            None => {
                if !out.entry_slots.contains(&off) {
                    out.entry_slots.push(off);
                }
                Val::default()
            }
        };
    }
    let Some(addr) = addr else {
        let mut v = Val::of(&[base], None, format!("{}[{}]", mem(size, signed), base.show()));
        v.from.clear();
        let hi = if signed && size < 4 { 0 } else { 32 - 8 * size };
        return v.bits(hi, 0);
    };
    match in_buf(addr, size) {
        Some(bytes) => {
            out.reads.push((i.addr, bytes.iter().copied().collect()));
            let first = bytes.first().copied().unwrap_or(0);
            let name = if bytes.len() > 1 { format!("B{first}_{}", first as usize + bytes.len() - 1) } else { format!("B{first}") };
            let signed = signed && size < 4;
            let hi = if signed { 0 } else { 32 - 8 * size };
            Val { from: bytes, expr: Some(if signed { format!("s{name}") } else { name }), ..Val::default() }.bits(hi, 0)
        }
        None => {
            out.other_reads.push((i.addr, addr, size));
            let hi = if signed && size < 4 { 0 } else { 32 - 8 * size };
            Val { src: BTreeSet::from([addr]), expr: Some(format!("{}[{addr:#x}]", mem(size, signed))), ..Val::default() }.bits(hi, 0)
        }
    }
}

/// A store: into the buffer (a fill), or elsewhere.
fn store(i: &Insn, addr: Option<u32>, size: u8, v: Val, in_buf: InBuf, out: &mut Trace) {
    if let Some(a) = addr {
        if let Some(bytes) = in_buf(a, size) {
            out.fills.push(Fill {
                at: i.addr,
                bytes: bytes.into_iter().collect(),
                size,
                bits: 32 - v.hi,
                value: v.show(),
                sources: v.src.iter().copied().collect(),
                text: i.text.clone(),
            });
        } else {
            out.other_writes.push((i.addr, a, size));
        }
    }
    if !v.from.is_empty() {
        let value = v.show();
        out.writes.push(Write { at: i.addr, addr, size, from: v.from.into_iter().collect(), value, text: i.text.clone() });
    }
}

/// One instruction's effect on the state: registers, stack, MACL, GBR and T, recording loads,
/// stores and compares of buffer bytes in `out`.
fn step(st: &mut St, i: &Insn, in_buf: InBuf, out: &mut Trace) {
    match i.effect {
        Effect::Const { reg, value, .. } => st.set(reg, Val::konst(value)),
        Effect::Load { .. } => load_disp(st, i, in_buf, out),
        Effect::LoadIdx { reg, base, size, signed } => {
            let (r0, b) = (st.get(0), st.get(base));
            let addr = match (r0.k, b.k) {
                (Some(x), Some(y)) => Some(x.wrapping_add(y)),
                _ => None,
            };
            let bx = Val::of(&[&b, &r0], None, format!("({} + {})", b.show(), r0.show()));
            let v = load(st, i, addr, size, signed, None, &bx, in_buf, out);
            st.set(reg, v);
        }
        Effect::Store { .. } => store_disp(st, i, in_buf, out),
        Effect::StoreIdx { reg, base, size } => {
            let v = st.get(reg);
            let addr = match (st.get(0).k, st.get(base).k) {
                (Some(x), Some(y)) => Some(x.wrapping_add(y)),
                _ => None,
            };
            store(i, addr, size, v, in_buf, out);
        }
        Effect::Move { dst, src, keep } => {
            let s = st.get(src);
            let v = match keep {
                Some(n) if n < 4 => extend(&s, n, i.text.starts_with("exts")),
                _ => s,
            };
            if dst == 15 {
                st.sp = 0;
            }
            st.set(dst, v);
        }
        Effect::Shift { reg, by } => {
            let v = st.get(reg);
            let r = if by > 0 { shr(&v, by as u8) } else { shl(&v, (-by) as u8) };
            st.set(reg, r);
        }
        Effect::AddImm { reg, imm } => {
            if reg == 15 {
                st.sp += imm;
            }
            let v = st.get(reg);
            st.set(reg, add_imm(&v, imm));
        }
        Effect::Alu { dst, src, imm, op } => {
            let v = alu(st, i, dst, src, imm, op);
            st.set(dst, v);
        }
        Effect::Mul { a, b } => st.macl = multiply(&st.get(a), &st.get(b), &i.text),
        Effect::FromMacl { reg } => {
            let v = st.macl.clone();
            st.set(reg, v);
        }
        Effect::SetGbr { reg } => st.gbr = st.get(reg),
        Effect::GetGbr { reg } => {
            let g = st.gbr.clone();
            st.set(reg, g);
        }
        Effect::LoadGbr { disp, size, signed } => {
            let g = st.gbr.clone();
            let addr = g.k.map(|b| b.wrapping_add(disp as u32));
            let bx = Val::of(&[&g], None, format!("(gbr + {disp:#x})"));
            let v = load(st, i, addr, size, signed, None, &bx, in_buf, out);
            st.set(0, v);
        }
        Effect::ByteGbr { imm, op } => byte_gbr(st, i, imm, op, in_buf, out),
        Effect::StoreGbr { disp, size } => {
            let addr = st.gbr.k.map(|b| b.wrapping_add(disp as u32));
            let v = st.get(0);
            store(i, addr, size, v, in_buf, out);
        }
        // movt: the T flag (0 or 1), i.e. the last comparison's outcome.
        Effect::Clobber { reg } if i.text.starts_with("movt") => {
            let v = t_flag(&st.t);
            st.set(reg, v);
        }
        Effect::Clobber { reg } => st.set(reg, Val::default()),
        Effect::Compare { reg, with, imm } => compare(st, i, reg, with, imm, out),
        _ => {}
    }
}

/// A [`Effect::Load`]: from `base` + `disp` (a stack slot when `base` is the stack pointer),
/// then `base` incremented if `post`.
fn load_disp(st: &mut St, i: &Insn, in_buf: InBuf, out: &mut Trace) {
    let Effect::Load { reg, base, disp, size, post, signed } = i.effect else { return };
    let sp = (base == 15).then_some(st.sp + disp);
    let b = st.get(base);
    let addr = b.k.map(|b| b.wrapping_add(disp as u32));
    let bx = if disp == 0 { b.clone() } else { Val::of(&[&b], None, format!("({} + {disp:#x})", b.show())) };
    let v = load(st, i, addr, size, signed, sp, &bx, in_buf, out);
    if post {
        if base == 15 {
            st.sp += i32::from(size);
        }
        st.set(base, Val { k: b.k.map(|k| k.wrapping_add(u32::from(size))), ..b });
    }
    st.set(reg, v);
}

/// A [`Effect::Store`]: into a stack slot when `base` is the stack pointer, otherwise to
/// `base` + `disp` (`base` decremented first if `push`).
fn store_disp(st: &mut St, i: &Insn, in_buf: InBuf, out: &mut Trace) {
    let Effect::Store { reg, base, disp, size, push } = i.effect else { return };
    let v = st.get(reg);
    if base == 15 {
        if push {
            st.sp -= i32::from(size);
        }
        let off = st.sp + if push { 0 } else { disp };
        st.stack.insert(off, v);
        return;
    }
    if push {
        let b = st.get(base);
        st.set(base, Val { k: b.k.map(|k| k.wrapping_sub(u32::from(size))), ..b });
    }
    let addr = st.get(base).k.map(|b| b.wrapping_add(if push { 0 } else { disp as u32 }));
    store(i, addr, size, v, in_buf, out);
}

/// `s` narrowed to its low `n` bytes, sign-extended if `signed` (`exts`) or zero-extended.
fn extend(s: &Val, n: u8, signed: bool) -> Val {
    let bits = 8 * n;
    let mask = (1u32 << u32::from(bits)) - 1;
    let k = s.k.map(|k| if signed { if n == 1 { k as u8 as i8 as i32 as u32 } else { k as u16 as i16 as i32 as u32 } } else { k & mask });
    let e = s.show();
    let buffer_bytes = |x: &str| x.strip_prefix('B').is_some_and(|r| r.chars().all(|c| c.is_ascii_digit() || c == '_'));
    if s.lz >= bits {
        // Nothing in the low bits: both extensions give zero.
        Val { from: s.from.clone(), src: s.src.clone(), ..Val::konst(0) }
    } else if s.hi >= 32 - bits + u8::from(signed) {
        // Already fits: extending changes nothing.
        s.clone()
    } else if !signed && (single_load(&e, &format!("smem{bits}[")) || (e.starts_with('s') && buffer_bytes(&e[1..]))) {
        // An unsigned extension of a signed load is the unsigned load.
        Val { expr: Some(e[1..].to_string()), ..s.clone() }.bits(32 - bits, s.lz)
    } else if signed && single_load(&e, &format!("smem{bits}[")) {
        s.clone()
    } else if signed {
        Val::of(&[s], k, format!("s{bits}({e})")).bits(0, 0)
    } else {
        and_const(s, mask, s)
    }
}

/// `v` + `imm`.
fn add_imm(v: &Val, imm: i32) -> Val {
    let k = v.k.map(|k| k.wrapping_add(imm as u32));
    let e = if imm < 0 { format!("({} - {:#x})", v.show(), -imm) } else { format!("({} + {imm:#x})", v.show()) };
    Val::of(&[v], k, e).bits(if imm >= 0 { v.hi.saturating_sub(1) } else { 0 }, 0)
}

/// What an [`Effect::Alu`] leaves in `dst`: `dst` op `src` (or op `imm`).
fn alu(st: &St, i: &Insn, dst: Reg, src: Option<Reg>, imm: Option<i32>, op: AluOp) -> Val {
    let s = match (src, imm) {
        (Some(r), _) => st.get(r),
        (None, Some(x)) => Val::konst(x as u32),
        _ => Val::default(),
    };
    let d = st.get(dst);
    let k = code::alu(op, d.k, s.k);
    match op {
        AluOp::Not => Val::of(&[&s], k, format!("~{}", s.show())),
        AluOp::Neg => Val::of(&[&s], k, format!("-{}", s.show())),
        // x ^ x and x - x are zero, whatever x was.
        AluOp::Xor | AluOp::Sub if src == Some(dst) => Val::konst(0),
        AluOp::And => match (d.k, s.k) {
            (_, Some(c)) if d.k.is_none() => and_const(&d, c, &s),
            (Some(c), _) if s.k.is_none() => and_const(&s, c, &d),
            _ => Val::of(&[&d, &s], k, format!("({} & {})", d.show(), s.show())).bits(d.hi.max(s.hi), d.lz.max(s.lz)),
        },
        AluOp::Sar => sar(&d, imm.unwrap_or(1) as u8, k),
        AluOp::Or if d.k == Some(0) => s.clone(),
        AluOp::Or if s.k == Some(0) => d.clone(),
        AluOp::Other => alu_other(i.text.split_whitespace().next().unwrap_or("op"), &d, &s, k),
        _ => alu_infix(op, &d, &s, k),
    }
}

/// `d` shifted right arithmetically by `n`.
fn sar(d: &Val, n: u8, k: Option<u32>) -> Val {
    if d.hi >= 1 {
        shr(d, n)
    } else {
        let e = d.show();
        let text = match split_shift(&e, " >>s ") {
            Some((x, a)) => format!("({x} >>s {})", a + u32::from(n)),
            None => format!("({e} >>s {n})"),
        };
        Val::of(&[d], k, text).bits(0, d.lz.saturating_sub(n))
    }
}

/// An [`AluOp::Other`] named `name`: swap.w, swap.b and xtrct worked out, the rest written as
/// a call.
fn alu_other(name: &str, d: &Val, s: &Val, k: Option<u32>) -> Val {
    match name {
        "swap.w" => {
            // A value of 16 bits or less swapped is that value shifted up.
            if s.hi >= 16 { shl(s, 16) } else { Val::of(&[s], s.k.map(|x| x.rotate_left(16)), format!("rot16({})", s.show())) }
        }
        "swap.b" => Val::of(&[s], s.k.map(|x| (x & 0xffff_0000) | ((x & 0xff) << 8) | ((x >> 8) & 0xff)), format!("swapb({})", s.show())),
        "xtrct" => {
            // xtrct rm,rn: rn = (rm << 16) | (rn >> 16).
            let (hi16, lo16) = (shl(s, 16), shr(d, 16));
            match (hi16.k, lo16.k) {
                (Some(0), _) => lo16,
                (_, Some(0)) => hi16,
                _ => Val::of(&[&hi16, &lo16], None, format!("({} | {})", hi16.show(), lo16.show())),
            }
        }
        _ => Val::of(&[d, s], k, format!("{name}({}, {})", d.show(), s.show())),
    }
}

/// `d` op `s` for the ops written as a symbol (or, xor, add, sub), with the bits known zero.
fn alu_infix(op: AluOp, d: &Val, s: &Val, k: Option<u32>) -> Val {
    let sym = match op {
        AluOp::Or => "|",
        AluOp::Xor => "^",
        AluOp::Add => "+",
        _ => "-",
    };
    let (hi, lz) = match op {
        AluOp::Or | AluOp::Xor => (d.hi.min(s.hi), d.lz.min(s.lz)),
        AluOp::Add => (d.hi.min(s.hi).saturating_sub(1), d.lz.min(s.lz)),
        _ => (0, d.lz.min(s.lz)),
    };
    Val::of(&[d, s], k, format!("({} {sym} {})", d.show(), s.show())).bits(hi, lz)
}

/// MACL after `x` × `y`, written as the instruction `text` multiplies (16 or 32 bits).
fn multiply(x: &Val, y: &Val, text: &str) -> Val {
    let k = x.k.zip(y.k).map(|(p, q)| p.wrapping_mul(q));
    let e = match text.split_whitespace().next() {
        Some("mulu.w") => format!("(u16({}) * u16({}))", y.show(), x.show()),
        Some("muls.w") => format!("(s16({}) * s16({}))", y.show(), x.show()),
        _ => format!("({} * {})", y.show(), x.show()),
    };
    let (wx, wy) = (32 - u32::from(x.hi), 32 - u32::from(y.hi));
    let hi = if wx + wy <= 32 { (32 - wx - wy) as u8 } else { 0 };
    Val::of(&[x, y], k, e).bits(hi, x.lz.saturating_add(y.lz))
}

/// An [`Effect::ByteGbr`]: the byte at GBR + r0 tested against `imm` (T, and a compare when
/// it comes from the buffer), or changed by `op` with it and stored back.
fn byte_gbr(st: &mut St, i: &Insn, imm: u8, op: Option<AluOp>, in_buf: InBuf, out: &mut Trace) {
    let (g, r0) = (st.gbr.clone(), st.get(0));
    let addr = g.k.zip(r0.k).map(|(a, b)| a.wrapping_add(b));
    let bx = Val::of(&[&g, &r0], None, format!("(gbr + {})", r0.show()));
    let v = load(st, i, addr, 1, false, None, &bx, in_buf, out);
    let c = Val::konst(u32::from(imm));
    match op {
        None => {
            st.t = Val::of(&[&v, &c], None, format!("(({} & {:#x}) == 0)", v.show(), imm));
            if !v.from.is_empty() {
                let from = v.from.iter().copied().collect();
                out.compares.push(Compare { at: i.addr, from, expr: st.t.show(), with: Some(u32::from(imm)), text: i.text.clone() });
            }
        }
        Some(o) => {
            let new = match o {
                AluOp::And => and_const(&v, u32::from(imm), &c),
                _ => {
                    let sym = if o == AluOp::Or { "|" } else { "^" };
                    Val::of(&[&v, &c], None, format!("({} {sym} {:#x})", v.show(), imm)).bits(24, 0)
                }
            };
            store(i, addr, 1, new, in_buf, out);
        }
    }
}

/// What movt writes: the T flag `t`, or `T` when nothing is known of it.
fn t_flag(t: &Val) -> Val {
    let t = t.clone();
    let v = if t.expr.is_some() || t.k.is_some() { t } else { Val { expr: Some("T".into()), ..Val::default() } };
    v.bits(31, 0)
}

/// An [`Effect::Compare`]: T = `reg` compared with `with` or `imm`, recorded as a compare when
/// either side comes from the buffer.
fn compare(st: &mut St, i: &Insn, reg: Reg, with: Option<Reg>, imm: Option<i32>, out: &mut Trace) {
    let (a, b) = (st.get(reg), with.map_or(Val::default(), |w| st.get(w)));
    // T = (rn op rm); for cmp/eq #imm,r0: r0 == imm.
    let rhs = match imm {
        Some(x) => Val::konst(x as u32),
        None => b.clone(),
    };
    let sym = match i.text.split_whitespace().next() {
        Some("tst") => "&==0",
        Some("cmp/eq") => "==",
        Some("cmp/hs") => ">=u",
        Some("cmp/ge") => ">=",
        Some("cmp/hi") => ">u",
        _ => ">",
    };
    st.t = if sym == "&==0" {
        Val::of(&[&a, &rhs], None, format!("(({} & {}) == 0)", a.show(), rhs.show()))
    } else {
        Val::of(&[&a, &rhs], None, format!("({} {sym} {})", a.show(), rhs.show()))
    };
    let from: BTreeSet<u8> = a.from.union(&b.from).copied().collect();
    if !from.is_empty() {
        let k = imm.map(|x| x as u32).or(if a.from.is_empty() { a.k } else { b.k });
        out.compares.push(Compare { at: i.addr, from: from.into_iter().collect(), expr: st.t.show(), with: k, text: i.text.clone() });
    }
}

/// Where a message is handed to its handler.
#[derive(Debug, Clone, Serialize)]
pub struct Dispatch {
    /// The comparison with the message's identifier.
    pub compare: u64,
    /// Where the code goes when it matches.
    pub path: u64,
    /// The routine called there, if the path calls one first.
    pub handler: Option<u64>,
}

/// The places where code compares a value with `word` (a message's identifier, as the code
/// holds it) and where it goes when they are equal; code inside `data` (the calibration area)
/// is not looked at.
pub fn dispatch(image: &Image, data: (u64, u64), word: u32) -> Vec<Dispatch> {
    let mut out = Vec::new();
    let loads = code::constants_in(image, word, word);
    let sites: Vec<(u64, Reg)> = loads
        .iter()
        .filter(|c| c.at < data.0 || c.at >= data.1)
        .filter_map(|c| match sh::decode(image, c.at)?.effect {
            Effect::Const { reg, .. } => Some((c.at, reg)),
            _ => None,
        })
        .collect();
    for (at, reg) in sites {
        // Follow the register until it is compared or overwritten.
        let mut a = at + 2;
        for _ in 0..400 {
            let Some(i) = sh::decode(image, a) else { break };
            match i.effect {
                Effect::Compare { reg: r, with: Some(w), .. } if (r == reg || w == reg) && i.text.starts_with("cmp/eq") => {
                    if let Some(p) = taken(image, a) {
                        let handler = first_call(image, p);
                        out.push(Dispatch { compare: a, path: p, handler });
                    }
                }
                Effect::Const { reg: r, .. }
                | Effect::Load { reg: r, .. }
                | Effect::LoadIdx { reg: r, .. }
                | Effect::Move { dst: r, .. }
                | Effect::Alu { dst: r, .. }
                | Effect::FromMacl { reg: r }
                | Effect::Clobber { reg: r }
                | Effect::GetGbr { reg: r }
                | Effect::Shift { reg: r, .. }
                | Effect::AddImm { reg: r, .. }
                    if r == reg =>
                {
                    break;
                }
                Effect::Call { .. } if reg <= 7 => break,
                // A return ends the routine; jumps within it do not.
                Effect::End { target: None, .. } => break,
                _ => {}
            }
            a += 2;
        }
    }
    out.sort_by_key(|d| d.compare);
    out.dedup_by_key(|d| d.compare);
    out
}

/// Where execution goes after the comparison at `at` when it is equal.
fn taken(image: &Image, at: u64) -> Option<u64> {
    let next = sh::decode(image, at + 2)?;
    match next.effect {
        // bt: equal goes to the target.
        Effect::Branch { target } if next.text.starts_with("bt") => Some(target),
        // bf: equal falls through, often onto a `bra` to the handler.
        Effect::Branch { .. } => {
            let f = if next.delayed { at + 6 } else { at + 4 };
            match sh::decode(image, f)?.effect {
                Effect::End { target: Some(t), .. } => Some(t),
                _ => Some(f),
            }
        }
        _ => None,
    }
}

/// The routine called first on the path at `at` (within a few instructions), if any.
fn first_call(image: &Image, at: u64) -> Option<u64> {
    let mut a = at;
    for _ in 0..6 {
        let i = sh::decode(image, a)?;
        match i.effect {
            Effect::Call { .. } => return code::call_site(image, a).and_then(|c| c.target),
            Effect::End { .. } | Effect::Branch { .. } => return None,
            _ => {}
        }
        a += 2;
    }
    None
}

/// Every address read or written at a known place by the code: address → (routine,
/// instruction).
#[derive(Debug, Clone, Default)]
pub struct Index {
    pub reads: BTreeMap<u32, Vec<(u64, u64)>>,
    pub writes: BTreeMap<u32, Vec<(u64, u64)>>,
    /// Routines reaching memory through a pointer their caller passes: routine → the calls
    /// (caller, call) passing one, and the addresses reached through it.
    pub via: BTreeMap<u64, Vec<(u64, PointerArg, BTreeSet<u32>)>>,
    /// (routine, address) reached by the routine itself.
    pub direct: BTreeSet<(u64, u32)>,
}

impl Index {
    /// The ways to run `routine` so it reaches the `size` bytes at `addr`: `None` when it
    /// reaches them itself, else a call passing it a pointer (caller, call).
    pub fn entries(&self, routine: u64, addr: u32, size: u8) -> Vec<Option<(u64, PointerArg)>> {
        let end = addr.saturating_add(u32::from(size));
        let mut out: Vec<Option<(u64, PointerArg)>> = Vec::new();
        if (addr..end).any(|a| self.direct.contains(&(routine, a))) {
            out.push(None);
        }
        if let Some(v) = self.via.get(&routine) {
            out.extend(v.iter().filter(|(_, _, s)| s.range(addr..end).next().is_some()).map(|(c, p, _)| Some((*c, p.clone()))));
        }
        out
    }
}

/// Whether the instruction at `a` is one routines commonly start with: saving a register or
/// PR on the stack, or making room on it.
fn starts_routine(image: &Image, a: u64) -> bool {
    image.u16(a).is_some_and(|op| {
        op & 0xff0f == 0x2f06 // mov.l rm,@-r15
            || matches!(op, 0x4f22 | 0x4f12 | 0x4f02 | 0x4f13) // sts.l pr / macl / mach, stc.l gbr
            || op >> 8 == 0x7f // add #imm,r15
            || op & 0xf00f == 0xf00b && op >> 8 & 0xf == 0xf // fmov.s frm,@-r15
    })
}

/// Routines the code reaches through tables of pointers (the scheduler's task lists, interrupt
/// vectors), which no call names: runs of at least four aligned pointers to code outside
/// `data`, at least half of them to an instruction routines start with.
pub fn pointer_table_targets(image: &Image, data: (u64, u64)) -> BTreeSet<u64> {
    let outside = |a: u64| a < data.0 || a >= data.1;
    let is_code_ptr = |v: u32| {
        let v = u64::from(v);
        v % 2 == 0 && v >= image.base + 0x400 && image.holds(v) && outside(v)
    };
    let mut out = BTreeSet::new();
    let end = image.base + image.len() as u64;
    let mut a = image.base;
    let mut run: Vec<u64> = Vec::new();
    let mut flush = |run: &mut Vec<u64>| {
        let good = run.iter().filter(|&&t| starts_routine(image, t)).count();
        if run.len() >= 4 && 2 * good >= run.len() {
            out.extend(run.iter().copied());
        }
        run.clear();
    };
    while a + 4 <= end {
        match image.u32(a).filter(|&v| is_code_ptr(v)) {
            Some(v) => run.push(u64::from(v)),
            None => flush(&mut run),
        }
        a += 4;
    }
    flush(&mut run);
    out
}

/// The [`Index`] of the code: routines are the targets of calls made from outside `data` (the
/// calibration area, whose bytes can decode as calls) and of tables of pointers to code
/// ([`pointer_table_targets`]), each run through once without a buffer.
pub fn index(image: &Image, data: (u64, u64)) -> Index {
    let outside = |a: u64| a < data.0 || a >= data.1;
    let mut starts: BTreeSet<u64> = pointer_table_targets(image, data);
    for c in code::call_sites(image) {
        if let Some(t) = c.target.filter(|&t| outside(c.at) && outside(t)) {
            starts.insert(t);
        }
    }
    let mut out = Index::default();
    let mut plain: BTreeMap<u64, Trace> = BTreeMap::new();
    let mut calls: Vec<(u64, PointerArg)> = Vec::new();
    for &s in &starts {
        let t = trace(image, s, None, &[]);
        for (at, addr, _) in &t.other_reads {
            out.reads.entry(*addr).or_default().push((s, *at));
        }
        for &(at, addr, size) in &t.other_writes {
            for k in 0..u32::from(size) {
                out.writes.entry(addr.wrapping_add(k)).or_default().push((s, at));
            }
        }
        for &(_, addr, size) in t.other_reads.iter().chain(&t.other_writes) {
            for k in 0..u32::from(size) {
                out.direct.insert((s, addr.wrapping_add(k)));
            }
        }
        calls.extend(t.pointer_args.iter().map(|p| (s, p.clone())));
        plain.insert(s, t);
    }
    // Memory reached through a pointer the caller passes: the routine called is run with the
    // pointer in its register; what it reaches that it does not reach alone is through it.
    let mut done: BTreeMap<(u64, Reg, u32), BTreeSet<u32>> = BTreeMap::new();
    for (caller, p) in calls {
        if !outside(p.target) {
            continue;
        }
        let key = (p.target, p.reg, p.addr);
        if let Some(reached) = done.get(&key) {
            if !reached.is_empty() {
                out.via.entry(p.target).or_default().push((caller, p, reached.clone()));
            }
            continue;
        }
        let base: BTreeSet<(u64, u32)> = plain
            .get(&p.target)
            .map(|t| t.other_reads.iter().map(|r| (r.0, r.1)).chain(t.other_writes.iter().map(|w| (w.0, w.1))).collect())
            .unwrap_or_default();
        let t = trace(image, p.target, None, &[(p.reg, p.addr)]);
        let mut reached = BTreeSet::new();
        for &(at, addr, _) in &t.other_reads {
            if !base.contains(&(at, addr)) {
                out.reads.entry(addr).or_default().push((p.target, at));
                reached.insert(addr);
            }
        }
        for &(at, addr, size) in &t.other_writes {
            if !base.contains(&(at, addr)) {
                for k in 0..u32::from(size) {
                    out.writes.entry(addr.wrapping_add(k)).or_default().push((p.target, at));
                    reached.insert(addr.wrapping_add(k));
                }
            }
        }
        if !reached.is_empty() {
            out.via.entry(p.target).or_default().push((caller, p, reached.clone()));
        }
        done.insert(key, reached);
    }
    out
}

/// The calibration area: from the first to the last table (or axis) the code looks up. Code
/// lies outside it; bytes inside it can decode as instructions and are not followed. Empty
/// (`(0, 0)`) when no table is found.
pub fn calibration_span(image: &Image) -> (u64, u64) {
    let (_, maps) = crate::analysis::maps::find(image);
    let mut span: Option<(u64, u64)> = None;
    for m in &maps {
        let mut add = |a: u64, b: u64| span = Some(span.map_or((a, b), |(lo, hi)| (lo.min(a), hi.max(b))));
        add(m.data, m.data + 1);
        for a in &m.axes {
            add(a.addr, a.addr + a.values.len() as u64 * u64::from(a.size));
        }
    }
    span.unwrap_or((0, 0))
}

/// A store to a variable: the routine, the instruction, and what the stored value is made of.
#[derive(Debug, Clone, Serialize)]
pub struct VarWrite {
    pub routine: u64,
    pub at: u64,
    /// Bytes of the variable written, and the store's width.
    pub bytes: Vec<u8>,
    pub size: u8,
    /// How the value is computed; `self` is the variable's own value before the store.
    pub value: String,
    /// Memory it is computed from (RAM variables; addresses inside the image are calibration).
    pub sources: Vec<u32>,
    /// When the routine writes it through a pointer its caller passes: the caller and its call.
    pub via: Option<(u64, PointerArg)>,
}

/// Every store the code makes to the `size`-byte variable at `addr` (found through `idx`),
/// with what each stored value is made of.
pub fn writers(image: &Image, idx: &Index, addr: u32, size: u8) -> Vec<VarWrite> {
    let routines: BTreeSet<u64> = idx.writes.range(addr..addr.saturating_add(u32::from(size))).flat_map(|(_, v)| v.iter().map(|(r, _)| *r)).collect();
    let whole = if size > 1 { format!("B0_{}", size - 1) } else { "B0".into() };
    let mut out = Vec::new();
    for r in routines {
        for via in idx.entries(r, addr, size) {
            let entry: Vec<(Reg, u32)> = via.iter().map(|(_, p)| (p.reg, p.addr)).collect();
            for f in trace(image, r, Some((addr, size)), &entry).fills {
                let value = f.value.replace(&format!("s{whole}"), "self").replace(&whole, "self");
                out.push(VarWrite { routine: r, at: f.at, bytes: f.bytes, size: f.size, value, sources: f.sources, via: via.clone() });
            }
        }
    }
    out.sort_by_key(|w| (w.at, w.via.as_ref().map(|v| v.1.at)));
    out.dedup_by_key(|w| (w.at, w.via.as_ref().map(|v| v.1.at)));
    out
}

/// The routines reading the variable at `addr`.
pub fn readers(idx: &Index, addr: u32, size: u8) -> BTreeSet<u64> {
    idx.reads.range(addr..addr.saturating_add(u32::from(size))).flat_map(|(_, v)| v.iter().map(|(r, _)| *r)).collect()
}

/// Which bits of `token` (a buffer byte or bytes as the walk names them: `B3`, `B0_1`) can
/// affect the value of `expr`, through masks, shifts, sums, comparisons and calls. A bit a mask
/// removes, or a shift moves out, cannot.
pub fn influence(expr: &str, token: &str) -> u32 {
    let width = match token.split_once('_') {
        Some((a, b)) => {
            let a: u32 = a.trim_start_matches('B').parse().unwrap_or(0);
            let b: u32 = b.parse().unwrap_or(a);
            8 * (b.saturating_sub(a) + 1)
        }
        None => 8,
    };
    inf(expr.trim(), token, u32::MAX, width)
}

/// Bits up to and including the highest of `m` (a sum's or product's low result bits depend on
/// the operands' bits at or below them).
fn low_up_to(m: u32) -> u32 {
    if m == 0 { 0 } else { u32::MAX >> m.leading_zeros() }
}

fn inf(e: &str, tok: &str, m: u32, width: u32) -> u32 {
    if m == 0 {
        return 0;
    }
    let full = if width >= 32 { u32::MAX } else { (1u32 << width) - 1 };
    if e == tok {
        return m & full;
    }
    if e.strip_prefix('s') == Some(tok) {
        // Sign-extended: bits above the token copy its top bit.
        return (m & full) | if m & !full != 0 { 1 << (width - 1) } else { 0 };
    }
    if let Some(x) = e.strip_prefix('~') {
        return inf(x, tok, m, width);
    }
    if let Some(x) = e.strip_prefix('-') {
        return inf(x, tok, low_up_to(m), width);
    }
    let hex = |s: &str| s.strip_prefix("0x").and_then(|h| u32::from_str_radix(h, 16).ok());
    if let Some(inner) = call_inner(e, "") {
        for op in [" == ", " >=u ", " >u ", " >= ", " > ", " | ", " ^ ", " + ", " - ", " * ", " & ", " >>s ", " >> ", " << "] {
            let parts = split_top(inner, op);
            if parts.len() < 2 {
                continue;
            }
            let all = |mm: u32| parts.iter().fold(0, |acc, p| acc | inf(p, tok, mm, width));
            return match op {
                " == " | " >=u " | " >u " | " >= " | " > " => all(u32::MAX),
                " | " | " ^ " => all(m),
                " + " | " - " | " * " => all(low_up_to(m)),
                " & " => {
                    // A constant mask keeps only its bits of the rest.
                    let mut mm = m;
                    let mut rest = Vec::new();
                    for p in &parts {
                        match hex(p) {
                            Some(c) => mm &= c,
                            None => rest.push(*p),
                        }
                    }
                    rest.iter().fold(0, |acc, p| acc | inf(p, tok, mm, width))
                }
                _ => {
                    let Ok(k) = parts[1].parse::<u32>() else { return all(u32::MAX) };
                    let k = k.min(31);
                    match op {
                        " << " => inf(parts[0], tok, m >> k, width),
                        " >> " => inf(parts[0], tok, m << k, width),
                        // Arithmetic: the top bit is copied down.
                        _ => inf(parts[0], tok, (m << k) | if m >> (32 - k).min(31) != 0 { 1 << 31 } else { 0 }, width),
                    }
                }
            };
        }
        return inf(inner, tok, m, width);
    }
    // name(args): narrowing keeps the low bits; anything else depends on all of its arguments.
    if let Some(open) = e.find('(')
        && e.ends_with(')')
    {
        let name = &e[..open];
        let args = split_top(&e[open + 1..e.len() - 1], ", ");
        let narrow = |bits: u32, signed: bool| {
            let f = (1u32 << bits) - 1;
            (m & f) | if signed && m & !f != 0 { 1 << (bits - 1) } else { 0 }
        };
        let mm = match name {
            "u8" => narrow(8, false),
            "u16" => narrow(16, false),
            "s8" => narrow(8, true),
            "s16" => narrow(16, true),
            "one_of" | "either" => m,
            _ => u32::MAX,
        };
        return args.iter().fold(0, |acc, a| acc | inf(a, tok, mm, width));
    }
    // memN[address]: another variable, unless the address is computed from this one.
    if let Some(open) = e.find('[')
        && e.ends_with(']')
    {
        return inf(&e[open + 1..e.len() - 1], tok, u32::MAX, width);
    }
    0
}
