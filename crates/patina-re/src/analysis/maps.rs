//! Tables the code looks up, found from the calls that look them up.
//!
//! A lookup routine is called with a table's address and its axes' addresses (and the values
//! to look up). Across all calls to one routine, the same registers carry the table and the
//! axes; an axis is a strictly rising run of values. So every routine whose calls carry two
//! rising runs and another address is a 3-D lookup, one rising run a 2-D lookup, and each
//! distinct (table, axes) it is called with is a table of the image.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::analysis::code::{CallSite, Value, call_sites};
use crate::{Image, Reg, Rising, rising};
use std::collections::BTreeSet;

/// How a lookup routine takes its arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Convention {
    /// The routine.
    pub routine: u64,
    /// Register carrying the table.
    pub data: Reg,
    /// Registers carrying the axes, in argument order (one for a 2-D lookup).
    pub axes: Vec<Reg>,
    /// Calls that agree with this convention.
    pub calls: usize,
}

/// A table the code looks up.
#[derive(Debug, Clone, Serialize)]
pub struct Map {
    pub data: u64,
    /// The axes in the routine's argument order. Which one runs along rows depends on the
    /// routine: read its code (or check which layout gives a smooth table) before relying on it.
    pub axes: Vec<Rising>,
    /// Bytes per value: 2 when the table's high bytes change slowly and its low bytes jump
    /// about, 1 when both change alike; `None` if neither is clear.
    pub element: Option<u8>,
    /// Roughness of the table read as bytes and as 16-bit values (lower is smoother).
    roughness: (f64, f64),
    pub routine: u64,
    /// Where it is looked up.
    pub calls: Vec<u64>,
    /// The other arguments at the first call: usually the values looked up (RAM variables).
    pub inputs: Vec<String>,
}

/// Shortest run of values counted as an axis.
const MIN_AXIS: usize = 4;

/// An axis at `addr`, if one is there.
fn axis(image: &Image, addr: u64) -> Option<Rising> {
    rising(image, addr, 32).filter(|r| r.values.len() >= MIN_AXIS)
}

/// Pointers into the image among a call's registers, as (register, address): not code (the
/// routine called, or any routine the image calls).
fn pointers(image: &Image, c: &CallSite, code: &BTreeSet<u64>) -> Vec<(Reg, u64)> {
    c.regs
        .iter()
        .filter_map(|(&r, v)| match v {
            Value::Const { value } => Some((r, u64::from(*value))),
            _ => None,
        })
        .filter(|&(_, a)| image.holds(a) && a >= 0x100 && !code.contains(&a))
        .collect()
}

/// The routines that look tables up, with how each takes its arguments.
fn conventions(image: &Image, calls: &[CallSite]) -> Vec<Convention> {
    let code: BTreeSet<u64> = calls.iter().filter_map(|c| c.target).collect();
    // For each routine, count (data, axes...) register layouts seen in its calls.
    let mut seen: BTreeMap<u64, BTreeMap<(Reg, Vec<Reg>), usize>> = BTreeMap::new();
    let mut total: BTreeMap<u64, usize> = BTreeMap::new();
    for c in calls {
        let Some(t) = c.target else { continue };
        *total.entry(t).or_default() += 1;
        let ptrs = pointers(image, c, &code);
        let axes: Vec<Reg> = ptrs.iter().filter(|(_, a)| axis(image, *a).is_some()).map(|p| p.0).collect();
        for &(d, _) in &ptrs {
            let rest: Vec<Reg> = axes.iter().copied().filter(|&r| r != d).collect();
            // Axes follow the table in argument order on the controllers seen so far; keep the
            // two (or one) registers right after it.
            let after: Vec<Reg> = rest.iter().copied().filter(|&r| r > d).take(2).collect();
            if !after.is_empty() {
                *seen.entry(t).or_default().entry((d, after)).or_default() += 1;
            }
        }
    }
    let mut out = Vec::new();
    for (routine, layouts) in seen {
        // The most common layout, preferring two axes over one when as common.
        // Kept when one layout covers most of the routine's calls: a lookup routine is always
        // called the same way, a routine that merely gets a pointer now and then is not.
        let all = total.get(&routine).copied().unwrap_or(0);
        if let Some(((data, axes), calls)) = layouts.into_iter().max_by_key(|((_, axes), n)| (*n, axes.len()))
            && 2 * calls > all
            && (calls >= 2 || axes.len() == 2)
        {
            out.push(Convention { routine, data, axes, calls });
        }
    }
    out
}

/// Every table looked up through a routine in `conventions`.
pub fn find(image: &Image) -> (Vec<Convention>, Vec<Map>) {
    let calls = call_sites(image);
    let conv = conventions(image, &calls);
    let by_routine: BTreeMap<u64, &Convention> = conv.iter().map(|c| (c.routine, c)).collect();
    let mut maps: BTreeMap<(u64, Vec<u64>), Map> = BTreeMap::new();
    for c in &calls {
        let Some(cv) = c.target.and_then(|t| by_routine.get(&t)) else { continue };
        let get = |r: Reg| c.regs.get(&r).and_then(Value::constant).map(u64::from).filter(|&a| image.holds(a));
        let Some(data) = get(cv.data) else { continue };
        let axes: Option<Vec<Rising>> = cv.axes.iter().map(|&r| get(r).and_then(|a| axis(image, a))).collect();
        let Some(axes) = axes else { continue };
        let key = (data, axes.iter().map(|a| a.addr).collect());
        if let Some(m) = maps.get_mut(&key) {
            m.calls.push(c.at);
            continue;
        }
        let (r8, r16) = (roughness(image, data, &axes, 1), roughness(image, data, &axes, 2));
        let cells: usize = axes.iter().map(|a| a.values.len()).product();
        let element = element_size(image, data, cells);
        let used: Vec<Reg> = std::iter::once(cv.data).chain(cv.axes.iter().copied()).collect();
        // Arguments travel in r4–r7, then on the stack (SH-2 calling convention).
        let inputs = c
            .regs
            .iter()
            .filter(|(r, v)| (4..=7).contains(*r) && !used.contains(r) && matches!(v, Value::Mem { .. }))
            .map(|(r, v)| format!("r{r}={}", v.describe()))
            .chain(c.stack.iter().filter(|(_, (_, v))| matches!(v, Value::Mem { .. })).map(|(o, (_, v))| format!("stack+{o}={}", v.describe())))
            .collect();
        maps.insert(key, Map { data, axes, element, roughness: (r8, r16), routine: cv.routine, calls: vec![c.at], inputs });
    }
    // Tables looked up by one routine share their element size: fill in the unclear ones.
    let mut maps: Vec<Map> = maps.into_values().collect();
    let mut votes: BTreeMap<u64, [usize; 3]> = BTreeMap::new();
    for m in &maps {
        if let Some(e) = m.element {
            votes.entry(m.routine).or_default()[e as usize] += 1;
        }
    }
    for m in maps.iter_mut().filter(|m| m.element.is_none()) {
        if let Some(v) = votes.get(&m.routine) {
            m.element = match (v[1], v[2]) {
                (a, 0) if a > 0 => Some(1),
                (0, b) if b > 0 => Some(2),
                _ => None,
            };
        }
    }
    (conv, maps)
}

/// Whether a table holds bytes or 16-bit values, from its first `cells` bytes: in 16-bit data
/// the even (high) bytes change slowly and the odd (low) bytes jump about or carry everything
/// (small values); in byte data both halves are cells of the same table and change alike.
fn element_size(image: &Image, data: u64, cells: usize) -> Option<u8> {
    let b = image.values(data, cells.max(4) & !1, 1)?;
    let step = |odd: usize| {
        let v: Vec<f64> = b.iter().skip(odd).step_by(2).map(|&x| f64::from(x)).collect();
        if v.len() < 2 {
            return 0.0;
        }
        v.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f64>() / (v.len() - 1) as f64
    };
    let (even, odd) = (step(0), step(1));
    if even == 0.0 && odd == 0.0 {
        None
    } else if odd > 2.0 * even + 1.0 {
        Some(2)
    } else if odd <= 2.0 * even {
        Some(1)
    } else {
        None
    }
}

/// Mean step between neighbouring cells relative to the value range, with the first axis
/// along rows. A table read with the wrong element size jumps about; a real one is smooth.
fn roughness(image: &Image, data: u64, axes: &[Rising], size: u8) -> f64 {
    let (rows, cols) = match axes {
        [x] => (1, x.values.len()),
        [y, x, ..] => (y.values.len(), x.values.len()),
        [] => return f64::INFINITY,
    };
    let Some(v) = image.values(data, rows * cols, size) else { return f64::INFINITY };
    let v: Vec<f64> = v.into_iter().map(f64::from).collect();
    let (lo, hi) = v.iter().fold((f64::MAX, f64::MIN), |(l, h), &x| (l.min(x), h.max(x)));
    if hi <= lo {
        return 0.0;
    }
    let mut sum = 0.0;
    let mut n = 0.0;
    for r in 0..rows {
        for c in 0..cols {
            let x = v[r * cols + c];
            if c + 1 < cols {
                sum += (v[r * cols + c + 1] - x).abs();
                n += 1.0;
            }
            if r + 1 < rows {
                sum += (v[(r + 1) * cols + c] - x).abs();
                n += 1.0;
            }
        }
    }
    if n == 0.0 { 0.0 } else { sum / n / (hi - lo) }
}
