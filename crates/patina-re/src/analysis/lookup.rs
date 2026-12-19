//! Table lookups as the firmware makes them, learned by running it: for a call to an
//! interpolation routine, which register holds the table, how many rows and columns it has,
//! its element size, and which RAM variables move each axis with the raw value at every
//! breakpoint — followed upstream when the variable is itself a position the code computes,
//! to the inputs it is computed from and the clamp that sets the axis's length. Nothing about
//! the routines is assumed beyond interpolation between neighbouring cells.
//!
//! The probes: the caller is run from its start to the call (`emu32`), RAM read unset there
//! being its inputs. The lookup routine is then run with its table pointed at unset memory,
//! so the cells it reads are recorded: two neighbouring cells for a 1-D table, two pairs a
//! row apart for a 2-D one (the gap between the pairs is the row length). Run again on
//! synthetic tables that differ only between the next row (or column) and this one, its
//! result gives the fraction between them, so the position along each axis is known for any
//! inputs. Sweeping one input at a time finds where the position passes each breakpoint. An
//! input moving its axis linearly is a position variable: each routine writing it is run to
//! just after its store, and its inputs swept the same way.

use std::collections::BTreeSet;

use serde::Serialize;

use crate::{
    Image,
    analysis::xref::{Access, Code32},
    cpu32::emu::{Machine, RETURN},
    cpu32::{Op, TblSrc},
    sh::emu::Stop,
};

/// Memory the probes use for their synthetic tables and stack: unused by any image on the
/// CPU32's 24-bit bus that ends below it.
const SCRATCH: u32 = 0x00e0_0000;
const SCRATCH_LEN: u32 = 0x1_0000;
const STACK: u32 = 0x00e8_0000;
const ROUTINE_STEPS: u64 = 2_000_000;
const LOOKUP_STEPS: u64 = 100_000;
/// Samples across an input's range before the breakpoints are narrowed down.
const SWEEP: u64 = 64;
/// Inputs of a routine swept at most.
const MAX_INPUTS: usize = 64;

/// A RAM variable: address and bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Input {
    pub addr: u32,
    pub size: u8,
}

/// Where a lookup is: along the rows (0 for a 1-D table) and the columns, fractions included.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Position {
    pub row: f64,
    pub col: f64,
}

/// One input moving an axis: the raw value at which the position first reaches each
/// breakpoint, and, when the input is a position the code computes, what it is computed from.
#[derive(Debug, Clone, Serialize)]
pub struct AxisInput {
    pub input: Input,
    /// (breakpoint index, raw input value first reaching it).
    pub breakpoints: Vec<(u32, u64)>,
    /// The position falls as the input rises.
    pub decreasing: bool,
    /// Least-squares line through the breakpoints: (value at index 0, step per index,
    /// largest distance of a breakpoint from the line).
    pub fit: Option<(f64, f64, f64)>,
    /// The highest position the input took the axis to.
    pub top: f64,
    /// Routines writing this input, each with the inputs that move the axis through it.
    pub computed: Vec<Writer>,
}

/// A routine computing a position variable, run to just after its store.
#[derive(Debug, Clone, Serialize)]
pub struct Writer {
    pub at: u32,
    pub routine: u32,
    pub inputs: Vec<AxisInput>,
    /// Why it could not be probed, if it could not.
    pub failed: Option<String>,
}

/// An axis: rows or columns, its length, and the inputs that move it.
#[derive(Debug, Clone, Serialize)]
pub struct Axis {
    pub along: Along,
    pub count: usize,
    /// How the count is known.
    pub count_from: CountFrom,
    pub inputs: Vec<AxisInput>,
}

/// Which way an axis runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Along {
    /// Down the rows.
    Row,
    /// Across the columns (a 1-D table's one axis).
    Column,
}

/// How an axis's count is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum CountFrom {
    /// The table's layout: the row length.
    #[serde(rename = "row length")]
    RowLength,
    /// The highest position the code computes.
    #[serde(rename = "clamp")]
    Clamp,
    /// The highest the lookup's own inputs reached: with no clamp seen, an upper bound.
    #[serde(rename = "sweep")]
    Sweep,
}

/// A lookup the firmware makes at one call.
#[derive(Debug, Clone, Serialize)]
pub struct Lookup {
    pub call: u32,
    /// The routine making the call, run from its start for the probes.
    pub caller: u32,
    /// The interpolation routine.
    pub routine: u32,
    pub table: u32,
    /// The address register holding the table (8–14 for a0–a6).
    pub table_reg: u8,
    pub rows: usize,
    pub cols: usize,
    pub element: u8,
    pub signed: bool,
    /// Rows first, then columns (one axis for a 1-D table).
    pub axes: Vec<Axis>,
    /// Every RAM variable the caller read before the call.
    pub inputs: Vec<Input>,
    /// The table's raw values, row by row.
    pub values: Vec<Vec<i64>>,
    /// Where the lookup is with the inputs given (unset RAM reads `fill`).
    at_base: Position,
    /// Inputs the probe set so the caller would reach the call (beyond those given), and
    /// what other unset memory read as.
    pub assumed: Vec<(Input, u64)>,
    pub fill: u8,
}

/// What the firmware computes at a call for stated inputs.
#[derive(Debug, Clone, Serialize)]
pub struct Evaluation {
    pub position: Position,
    /// The interpolation routine's result register (d0), whole and as the table's element.
    pub d0: u32,
    pub value: i64,
}

type Set = Vec<(Input, u64)>;
type Regs = ([u32; 8], [u32; 8]);

fn top_of(i: Input) -> u64 {
    if i.size >= 4 { u64::from(u32::MAX) } else { (1u64 << (8 * i.size)) - 1 }
}

/// A routine run from its start to an address.
struct Runner {
    m: Machine,
    entry: u32,
    stop: u32,
    /// What unset memory reads as.
    fill: u8,
    /// Hold the inputs set through the routine's own writes (`Machine::pin_byte`): a
    /// variable it computes and reads back can be swept like an input.
    hold: bool,
}

impl Runner {
    fn new(image: &Image, entry: u32, stop: u32) -> Runner {
        Runner { m: Machine::new(image), entry, stop, fill: 0, hold: false }
    }

    fn load(&mut self, set: &[(Input, u64)]) {
        self.m.clear_memory();
        self.m.fill = self.fill;
        self.m.d = [0; 8];
        self.m.a = [0; 8];
        self.m.a[7] = STACK;
        // A frame pointer in the probes' stack area, for code addressing its frame through
        // a6 without setting it up.
        self.m.a[6] = STACK - 0x800;
        self.m.sr = 0x2700;
        for (i, v) in set {
            let bytes = &v.to_be_bytes()[8 - i.size as usize..];
            self.m.set_memory(i.addr, bytes);
            if self.hold {
                for (k, b) in bytes.iter().enumerate() {
                    self.m.pin_byte(i.addr + k as u32, 0xff, *b);
                }
            }
        }
    }

    /// Run with these inputs; whether it got to the stop.
    fn run(&mut self, set: &[(Input, u64)]) -> bool {
        self.load(set);
        self.m.stop_at = BTreeSet::from([self.stop]);
        self.m.call(self.entry);
        matches!(self.m.run(ROUTINE_STEPS), Stop::StopAddress { at } if at == self.stop)
    }

    /// RAM the last run read unset (with `written`, also RAM it wrote), outside the image and
    /// the probes' memory.
    fn inputs(&self, image: &Image) -> Vec<Input> {
        self.accessed(image, false)
    }

    fn accessed(&self, image: &Image, written: bool) -> Vec<Input> {
        let mut v: Vec<Input> = self
            .m
            .inputs
            .iter()
            .chain(self.m.writes.iter().filter(|_| written))
            .filter(|r| !image.holds(u64::from(r.addr)) && !(SCRATCH..STACK + 0x1000).contains(&r.addr) && !(RETURN..RETURN + 4).contains(&r.addr))
            .map(|r| Input { addr: r.addr, size: r.size })
            .collect();
        v.sort();
        v.dedup_by_key(|i| i.addr);
        v
    }

    /// Inputs with which it gets to the stop: those given; else one more input it reads on
    /// the way set to 1 or its maximum; else unset memory reading 0xff.
    fn reach(&mut self, image: &Image, base: &[(Input, u64)]) -> Option<Set> {
        if self.run(base) {
            return Some(base.to_vec());
        }
        let read: Vec<Input> = self.inputs(image).into_iter().filter(|r| !base.iter().any(|b| b.0.addr == r.addr)).collect();
        for i in read {
            for v in [1, top_of(i)] {
                let mut set = base.to_vec();
                set.push((i, v));
                if self.run(&set) {
                    return Some(set);
                }
            }
        }
        self.fill = 0xff;
        if self.run(base) {
            return Some(base.to_vec());
        }
        self.fill = 0;
        None
    }
}

/// The breakpoints of one input from samples of the position it gives (raw value, position),
/// narrowed down with `at` (the position at a raw value). Only the first monotonic stretch
/// counts: past it the position wraps or turns back.
fn breakpoints(input: Input, samples: &[(u64, f64)], mut at: impl FnMut(u64) -> Option<f64>) -> Option<AxisInput> {
    let (first, last) = (samples.first()?.1, samples.iter().map(|s| s.1).fold(f64::NAN, f64::max));
    if samples.len() < 2 || samples.iter().all(|s| (s.1 - first).abs() < 1e-9) {
        return None;
    }
    let _ = last;
    let decreasing = samples.iter().find(|s| (s.1 - first).abs() > 1e-9).is_some_and(|s| s.1 < first);
    let mut run = vec![samples[0]];
    for &s in &samples[1..] {
        let prev = run.last().unwrap().1;
        if (decreasing && s.1 > prev + 1e-9) || (!decreasing && s.1 < prev - 1e-9) {
            break;
        }
        run.push(s);
    }
    let (lo, hi) = run.iter().fold((f64::MAX, f64::MIN), |(lo, hi), s| (lo.min(s.1), hi.max(s.1)));
    let reached = |x: f64, k: f64| if decreasing { x <= k + 1e-6 } else { x >= k - 1e-6 };
    let ks: Vec<u32> =
        if decreasing { ((lo.ceil() as u32)..=(hi.floor() as u32)).rev().collect() } else { ((lo.ceil() as u32)..=(hi.floor() as u32)).collect() };
    let mut bps = Vec::new();
    for k in ks {
        let kf = f64::from(k);
        let Some(j) = run.iter().position(|s| reached(s.1, kf)) else { continue };
        if j == 0 {
            // The position starts at k (held there below some value): the breakpoint is where
            // it leaves k.
            let j0 = run.iter().take_while(|s| (s.1 - kf).abs() < 1e-6).count();
            if j0 == 0 || j0 == run.len() {
                bps.push((k, run[0].0));
                continue;
            }
            let (mut a, mut b) = (run[j0 - 1].0, run[j0].0);
            while b - a > 1 {
                let mid = a + (b - a) / 2;
                match at(mid) {
                    Some(x) if (x - kf).abs() < 1e-6 => a = mid,
                    _ => b = mid,
                }
            }
            bps.push((k, a));
            continue;
        }
        let (mut a, mut b) = (run[j - 1].0, run[j].0);
        while b - a > 1 {
            let mid = a + (b - a) / 2;
            match at(mid) {
                Some(x) if reached(x, kf) => b = mid,
                _ => a = mid,
            }
        }
        bps.push((k, b));
    }
    bps.sort();
    let fit = fit(&bps);
    Some(AxisInput { input, breakpoints: bps, decreasing, fit, top: hi, computed: Vec::new() })
}

/// Sample a routine's inputs one at a time, the others as `base`: (input, samples).
fn sample(input: Input, base: &[(Input, u64)], mut at: impl FnMut(&[(Input, u64)]) -> Option<f64>) -> Vec<(u64, f64)> {
    let top = top_of(input);
    (0..=SWEEP)
        .map(|k| top * k / SWEEP)
        .filter_map(|v| {
            let mut s: Set = base.iter().filter(|(i, _)| i.addr != input.addr).copied().collect();
            s.push((input, v));
            at(&s).map(|x| (v, x))
        })
        .collect()
}

fn with(base: &[(Input, u64)], input: Input, v: u64) -> Set {
    let mut s: Set = base.iter().filter(|(i, _)| i.addr != input.addr).copied().collect();
    s.push((input, v));
    s
}

struct Probe {
    r: Runner,
    routine: u32,
    after: u32,
    table_reg: usize,
    element: u8,
    signed: bool,
    /// Bytes from one row to the next (0 for a 1-D table).
    stride: u32,
}

impl Probe {
    /// The registers at the call, with these inputs (None: the caller did not get there).
    fn regs_at(&mut self, set: &[(Input, u64)]) -> Option<Regs> {
        self.r.run(set).then_some((self.r.m.d, self.r.m.a))
    }

    /// Run the lookup routine with its table at the scratch area (`table`: its bytes, or
    /// unset). Its d0, and the scratch cells it read (offset, bytes).
    fn run_lookup(&mut self, regs: &Regs, table_reg: usize, table: Option<&[u8]>) -> (Option<u32>, Vec<(u32, u8)>) {
        let m = &mut self.r.m;
        m.clear_memory();
        m.fill = 0;
        (m.d, m.a) = *regs;
        m.a[table_reg] = SCRATCH;
        m.a[7] = STACK;
        if let Some(t) = table {
            m.set_memory(SCRATCH, t);
        }
        m.stop_at.clear();
        m.call(self.routine);
        let done = matches!(m.run(LOOKUP_STEPS), Stop::Returned);
        let mut reads: Vec<(u32, u8)> =
            m.inputs.iter().filter(|r| r.addr >= SCRATCH && r.addr < SCRATCH + SCRATCH_LEN).map(|r| (r.addr - SCRATCH, r.size)).collect();
        reads.sort();
        reads.dedup();
        (done.then_some(m.d[0]), reads)
    }

    /// The cell the lookup starts from: (row, column, element bytes, row stride; 0 for 1-D).
    fn cell(&mut self, regs: &Regs, table_reg: usize) -> Option<(u32, u32, u8, u32)> {
        let (_, reads) = self.run_lookup(regs, table_reg, None);
        let e = reads.first()?.1;
        let o: Vec<u32> = reads.iter().map(|r| r.0).collect();
        match o.as_slice() {
            [a, b] if b - a == u32::from(e) => Some((0, a / u32::from(e), e, 0)),
            [a, b, c, d] if b - a == u32::from(e) && d - c == u32::from(e) && c > b => {
                let stride = c - a;
                Some((a / stride, (a % stride) / u32::from(e), e, stride))
            }
            _ => None,
        }
    }

    fn mask(&self) -> u32 {
        match self.element {
            1 => 0xff,
            2 => 0xffff,
            _ => u32::MAX,
        }
    }

    /// A synthetic table, `rows` × the stride, every cell `f(row, column)`.
    fn synthetic(&self, rows: u32, f: impl Fn(u32, u32) -> u32) -> Vec<u8> {
        let e = u32::from(self.element);
        let cols = if self.stride == 0 { SCRATCH_LEN / e / 2 } else { self.stride / e };
        let mut t = Vec::new();
        for r in 0..rows.max(1) {
            for c in 0..cols {
                t.extend_from_slice(&f(r, c).to_be_bytes()[4 - e as usize..]);
            }
        }
        t
    }

    /// Where the lookup is with these inputs.
    fn position(&mut self, set: &[(Input, u64)]) -> Option<Position> {
        let regs = self.regs_at(set)?;
        let (r0, c0, _, _) = self.cell(&regs, self.table_reg)?;
        let k: u32 = match (self.element, self.signed) {
            (1, true) => 100,
            (1, false) => 200,
            (2, _) => 0x4000,
            _ => 0x40_0000,
        };
        let rows = r0 + 2;
        let mask = self.mask();
        let one = self.synthetic(rows, |_, _| k);
        let full = f64::from(self.run_lookup(&regs, self.table_reg, Some(&one)).0? & mask);
        if full == 0.0 {
            return None;
        }
        let along_cols = self.synthetic(rows, |_, c| if c == c0 + 1 { k } else { 0 });
        let col = f64::from(self.run_lookup(&regs, self.table_reg, Some(&along_cols)).0? & mask) / full;
        let row = if self.stride == 0 {
            0.0
        } else {
            let along_rows = self.synthetic(rows, |r, _| if r == r0 + 1 { k } else { 0 });
            f64::from(self.run_lookup(&regs, self.table_reg, Some(&along_rows)).0? & mask) / full
        };
        Some(Position { row: f64::from(r0) + row, col: f64::from(c0) + col })
    }

    fn value_of(&self, d0: u32) -> i64 {
        let v = d0 & self.mask();
        match (self.element, self.signed) {
            (1, true) => i64::from(v as u8 as i8),
            (2, true) => i64::from(v as u16 as i16),
            (_, true) => i64::from(v as i32),
            _ => i64::from(v),
        }
    }
}

/// Set up the probes for the call at `at`, with `given` inputs (others read 0).
fn probe(image: &Image, code: &Code32, at: u32, given: &[(Input, u64)]) -> Result<(Probe, Set, Regs), String> {
    if image.holds(u64::from(SCRATCH)) || image.holds(u64::from(STACK)) {
        return Err("the image reaches into the probes' scratch memory".into());
    }
    let caller = code.routine_of(at).ok_or_else(|| format!("{at:#x}: no instruction the walk of the code reached"))?;
    let (op, size) = code.op(at).ok_or("no instruction")?;
    let routine = code.call_target(at).ok_or_else(|| format!("{at:#x} is not a call to a known routine ({op})"))?;
    // The interpolation's element signedness from its TBL instruction, when it has one.
    let mut signed = false;
    let mut a = routine;
    for _ in 0..64 {
        let Some((op, n)) = crate::cpu32::decode_op(image, a) else { break };
        if let Op::Tbl { signed: s, src: TblSrc::Table(_), .. } = op {
            signed = s;
            break;
        }
        if matches!(op, Op::Rts) {
            break;
        }
        a += u32::from(n);
    }
    let mut p = Probe { r: Runner::new(image, caller, at), routine, after: at + u32::from(size), table_reg: 8, element: 2, signed, stride: 0 };
    let base = p.r.reach(image, given).ok_or_else(|| {
        format!(
            "the caller ({caller:#x}) does not reach the call at {at:#x} with these inputs, nor with any one input it reads set to 1 or its maximum, nor with unset memory reading 0xff: give inputs that take it there"
        )
    })?;
    let regs = p.regs_at(&base).ok_or("the caller stopped reaching the call")?;
    // The table register: an address register pointing into the image whose replacement
    // the routine reads through.
    for i in (0..7).filter(|&i| image.holds(u64::from(regs.1[i]))) {
        if let Some((_, _, e, stride)) = p.cell(&regs, i) {
            p.table_reg = i;
            p.element = e;
            p.stride = stride;
            return Ok((p, base, regs));
        }
    }
    Err(format!(
        "the routine at {routine:#x} reads no table through an address register holding an address in the image, two neighbouring cells (or two pairs a row apart) at a time: not an interpolation this probe knows"
    ))
}

/// The routines writing a position variable, each run to just after its store with its
/// inputs swept: what moves the axis through it. `pos` turns the variable's value into the
/// position.
fn upstream(image: &Image, code: &Code32, var: Input, pos: impl Fn(f64) -> f64) -> Vec<Writer> {
    let mut out = Vec::new();
    let writes: Vec<_> =
        code.xrefs(image, var.addr, u32::from(var.size)).into_iter().filter(|x| x.reached && matches!(x.access, Access::Write | Access::ReadWrite)).collect();
    for x in writes.into_iter().take(3) {
        let (Some(routine), Some((_, n))) = (x.routine, code.op(x.at as u32)) else { continue };
        let mut w = Writer { at: x.at as u32, routine: routine as u32, inputs: Vec::new(), failed: None };
        let mut r = Runner::new(image, routine as u32, x.at as u32 + u32::from(n));
        r.hold = true;
        let Some(base) = r.reach(image, &[]) else {
            w.failed = Some("the routine does not reach the store with any inputs tried".into());
            out.push(w);
            continue;
        };
        r.run(&base);
        // What it reads, and what it computes before the store (held at each value tried).
        let inputs: Vec<Input> = r
            .accessed(image, true)
            .into_iter()
            .filter(|i| i.addr != var.addr && !(STACK - 0x1000..STACK + 0x1000).contains(&i.addr))
            .take(MAX_INPUTS)
            .collect();
        let mut at = |set: &[(Input, u64)]| -> Option<f64> {
            if !r.run(set) {
                return None;
            }
            r.m.peek(var.addr, var.size).map(|v| pos(f64::from(v)))
        };
        for i in inputs {
            let s = sample(i, &base, &mut at);
            if let Some(ai) = breakpoints(i, &s, |v| at(&with(&base, i, v))) {
                w.inputs.push(ai);
            }
        }
        out.push(w);
    }
    out
}

/// Learn the lookup at the call `at` (inputs `given`; others read 0 unless the probe has to
/// set some to reach the call, which it reports).
pub fn decode(image: &Image, code: &Code32, at: u32, given: &[(Input, u64)]) -> Result<Lookup, String> {
    let (mut p, base, regs) = probe(image, code, at, given)?;
    let assumed: Vec<(Input, u64)> = base.iter().filter(|b| !given.iter().any(|g| g.0.addr == b.0.addr)).copied().collect();
    let table = regs.1[p.table_reg];
    let at_base = p.position(&base).ok_or("the probe could not place the lookup with the inputs given")?;
    p.r.run(&base);
    let inputs = p.r.inputs(image);
    let two_d = p.stride != 0;
    let mut axes = vec![
        Axis { along: Along::Row, count: 0, count_from: CountFrom::Sweep, inputs: Vec::new() },
        Axis { along: Along::Column, count: 0, count_from: CountFrom::Sweep, inputs: Vec::new() },
    ];
    for &input in &inputs {
        let positions: Vec<(u64, Position)> = {
            let top = top_of(input);
            (0..=SWEEP).map(|k| top * k / SWEEP).filter_map(|v| p.position(&with(&base, input, v)).map(|q| (v, q))).collect()
        };
        // An input moving the columns runs along them (past the last it wraps into the next
        // row); one moving only the rows runs along the rows.
        let col: Vec<(u64, f64)> = positions.iter().map(|(v, q)| (*v, q.col)).collect();
        let row: Vec<(u64, f64)> = positions.iter().map(|(v, q)| (*v, q.row)).collect();
        let moves = |s: &[(u64, f64)]| s.iter().any(|x| (x.1 - s[0].1).abs() > 1e-9);
        let (axis, samples, pick): (usize, _, fn(&Position) -> f64) = if !positions.is_empty() && moves(&col) {
            (1, col, |q| q.col)
        } else if two_d && !positions.is_empty() && moves(&row) {
            (0, row, |q| q.row)
        } else {
            continue;
        };
        if let Some(ai) = breakpoints(input, &samples, |v| p.position(&with(&base, input, v)).map(|q| pick(&q))) {
            axes[axis].inputs.push(ai);
        }
    }
    // Inputs that are positions the code computes (the lookup's position linear in them):
    // followed to the routines computing them.
    for axis in &mut axes {
        for ai in &mut axis.inputs {
            if let Some((start, step, worst)) = ai.fit.filter(|f| f.2 <= 1.0 && f.1.abs() > 1e-9) {
                let _ = worst;
                ai.computed = upstream(image, code, ai.input, move |v| (v - start) / step);
            }
        }
    }
    for (k, axis) in axes.iter_mut().enumerate() {
        let clamp = axis.inputs.iter().flat_map(|i| i.computed.iter()).flat_map(|w| w.inputs.iter()).map(|i| i.top).fold(f64::NAN, f64::max);
        let swept = axis.inputs.iter().map(|i| i.top).fold(if k == 0 { at_base.row } else { at_base.col }, f64::max);
        (axis.count, axis.count_from) = if k == 1 && two_d {
            ((p.stride / u32::from(p.element)) as usize, CountFrom::RowLength)
        } else if clamp.is_finite() {
            (clamp.floor() as usize + 1, CountFrom::Clamp)
        } else {
            (swept.floor() as usize + 1, CountFrom::Sweep)
        };
    }
    if !two_d {
        axes.remove(0);
        axes[0].count = axes[0].count.max(2);
    }
    let rows = if two_d { axes[0].count } else { 1 };
    let cols = axes.last().unwrap().count;
    let e = u64::from(p.element);
    let values = (0..rows)
        .map(|r| {
            (0..cols)
                .map(|c| {
                    let a = u64::from(table) + (r * cols + c) as u64 * e;
                    let raw = match e {
                        1 => image.bytes.get((a - image.base) as usize).map(|&b| u32::from(b)),
                        2 => image.u16(a).map(u32::from),
                        _ => image.u32(a),
                    };
                    raw.map_or(0, |v| p.value_of(v))
                })
                .collect()
        })
        .collect();
    Ok(Lookup {
        call: at,
        caller: p.r.entry,
        routine: p.routine,
        table,
        table_reg: p.table_reg as u8 + 8,
        rows,
        cols,
        element: p.element,
        signed: p.signed,
        axes,
        inputs,
        values,
        at_base,
        assumed,
        fill: p.r.fill,
    })
}

/// What the firmware computes at the call `at` with these inputs (others read 0): the caller
/// run to the call, then through it.
pub fn evaluate(image: &Image, code: &Code32, at: u32, given: &[(Input, u64)]) -> Result<Evaluation, String> {
    let (mut p, set, _) = probe(image, code, at, given)?;
    let position = p.position(&set).ok_or("the probe could not place the lookup with these inputs")?;
    p.regs_at(&set).ok_or("the caller does not reach the call with these inputs")?;
    p.r.m.stop_at = BTreeSet::from([p.after]);
    match p.r.m.run(LOOKUP_STEPS) {
        Stop::StopAddress { .. } => {}
        s => return Err(format!("the lookup did not return to {:#x}: {s:?}", p.after)),
    }
    let d0 = p.r.m.d[0];
    Ok(Evaluation { position, d0, value: p.value_of(d0) })
}

fn fit(b: &[(u32, u64)]) -> Option<(f64, f64, f64)> {
    if b.len() < 2 {
        return None;
    }
    let n = b.len() as f64;
    let (sx, sy) = b.iter().fold((0.0, 0.0), |(sx, sy), (k, v)| (sx + f64::from(*k), sy + *v as f64));
    let (mx, my) = (sx / n, sy / n);
    let (sxy, sxx) = b.iter().fold((0.0, 0.0), |(a, c), (k, v)| (a + (f64::from(*k) - mx) * (*v as f64 - my), c + (f64::from(*k) - mx).powi(2)));
    let step = sxy / sxx;
    let start = my - step * mx;
    let worst = b.iter().map(|(k, v)| (*v as f64 - (start + step * f64::from(*k))).abs()).fold(0.0, f64::max);
    Some((start, step, worst))
}
