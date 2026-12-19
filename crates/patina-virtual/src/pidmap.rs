//! Which RAM variable each OBD-II mode 01 PID answers from, and its scale,
//! learned by running the image on its rig and asking it — the standard PID formulas as a
//! Rosetta stone for the controller's own variables. Generic over CPUs and buses: the car
//! (`patina_virtual::UnpacedCar`) is asked over its diagnostic wire (CAN 0x7DF → 0x7E8, or J1850
//! `68 6A F1` → `48 6B`), the emulator logs which instructions read and write which RAM, and
//! variables are held (`pin_byte`) to see the answer move.
//!
//! Per PID: the RAM read while it is answered by instructions that do not also run when no
//! request is made are the candidates, less what those instructions write (their stack and
//! buffers); held in groups at two values, the groups that change the answer are split until
//! the variables that do are left; each is then held at seven values and the answer, decoded
//! by the standard formula, fitted to it.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use patina_transport::Network;
use serde::Serialize;

use crate::UnpacedCar;

/// Emulated ms to wait for an answer.
const ANSWER_MS: usize = 250;
/// PIDs whose answers are bit fields or codes, not a quantity: answered, not mapped (monitor
/// status, freeze-frame code, fuel system status, oxygen sensors present, OBD standard,
/// auxiliary input, this drive's monitors, fuel type).
pub(crate) const STATUS: [u8; 10] = [0x01, 0x02, 0x03, 0x12, 0x13, 0x1c, 0x1d, 0x1e, 0x41, 0x51];
/// Variables listed per PID at most.
const MAX_VARS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Var {
    pub addr: u32,
    pub size: u8,
}

impl Var {
    fn top(self) -> u64 {
        if self.size >= 4 { u64::from(u32::MAX) } else { (1u64 << (8 * self.size)) - 1 }
    }
    fn bytes(self, v: u64) -> Vec<u8> {
        v.to_be_bytes()[8 - self.size as usize..].to_vec()
    }
}

pub(crate) struct Asker<'a> {
    pub(crate) bench: UnpacedCar,
    pub(crate) j1850: bool,
    /// A fresh car, booted: for when a hold has left the controller unable to answer.
    pub(crate) make: Box<dyn Fn() -> Result<UnpacedCar, String> + 'a>,
    pub(crate) restarts: usize,
}

impl Asker<'_> {
    /// The data bytes of the controller's answer to mode 01 `pid`.
    pub(crate) fn ask(&mut self, pid: u8) -> Option<Vec<u8>> {
        self.bench.take_can();
        self.bench.take_j1850();
        if self.j1850 {
            self.bench.send_j1850([&patina_obd::J1850_FUNCTIONAL[..], &[0x01, pid]].concat());
        } else {
            self.bench.send_can(patina_obd::OBD_FUNCTIONAL as u16, vec![0x02, 0x01, pid, 0, 0, 0, 0, 0]);
        }
        for _ in 0..ANSWER_MS {
            self.bench.run_for(1.0);
            if self.j1850 {
                if let Some(f) = self.bench.take_j1850().into_iter().find(|f| f.len() >= 5 && f[0] == 0x48 && f[1] == 0x6b && f[3] == 0x41 && f[4] == pid) {
                    return Some(f[5..].to_vec());
                }
            } else if let Some((_, d)) = self.bench.take_can().into_iter().find(|(id, d)| *id == 0x7e8 && d.len() >= 3 && d[1] == 0x41 && d[2] == pid) {
                let len = usize::from(d[0]).clamp(2, 7);
                return Some(d[3..(1 + len).min(d.len())].to_vec());
            }
        }
        None
    }

    /// The answer with variables held; after it each is let go at the value it had before.
    fn ask_held(&mut self, pid: u8, held: &[(Var, u64)]) -> Option<Vec<u8>> {
        let before: Vec<Option<u32>> = held.iter().map(|(v, _)| self.bench.peek(v.addr, v.size)).collect();
        for (v, x) in held {
            self.bench.hold(v.addr, &v.bytes(*x));
        }
        let a = self.ask(pid);
        for ((v, _), b) in held.iter().zip(before) {
            self.bench.release(v.addr, u32::from(v.size));
            if let Some(b) = b {
                self.bench.poke(v.addr, &v.bytes(u64::from(b)));
            }
        }
        a
    }

    /// Whether holding `set` at a sixty-fourth, a quarter and three quarters of its range
    /// changes the answer (two of them may both be past where the answer stops) — None: held,
    /// it did not answer at all (the set holds some of the request's own machinery).
    fn moves(&mut self, pid: u8, set: &[Var]) -> Option<bool> {
        let mut answers = Vec::new();
        for f in [(1, 64), (1, 4), (3, 4)] {
            let held: Vec<(Var, u64)> = set.iter().map(|v| (*v, v.top() / f.1 * f.0)).collect();
            answers.push(self.ask_held(pid, &held));
        }
        match answers.into_iter().collect::<Option<Vec<_>>>() {
            Some(a) => Some(a.windows(2).any(|w| w[0] != w[1])),
            None => {
                // Unheld, it should answer again; if it cannot, start a fresh car.
                if self.ask(pid).is_none()
                    && let Ok(b) = (self.make)()
                {
                    self.bench = b;
                    self.restarts += 1;
                }
                None
            }
        }
    }

    /// The variables of `set` that move the answer, by halving; those that silence it go to
    /// `silencing`.
    fn find(&mut self, pid: u8, set: &[Var], out: &mut Vec<Var>, silencing: &mut Vec<Var>) {
        if set.is_empty() {
            return;
        }
        match self.moves(pid, set) {
            Some(false) => return,
            None if set.len() == 1 => {
                silencing.push(set[0]);
                return;
            }
            Some(true) if set.len() == 1 => {
                out.push(set[0]);
                return;
            }
            _ => {}
        }
        let (a, b) = set.split_at(set.len() / 2);
        self.find(pid, a, out, silencing);
        self.find(pid, b, out, silencing);
    }
}

/// Raw values held and the answers they gave.
pub type Samples = Vec<(u64, Vec<u8>)>;
/// (slope, intercept, largest residual).
pub type Fit = (f64, f64, f64);

/// Least squares: (slope, intercept, largest residual).
fn line(points: &[(f64, f64)]) -> Option<(f64, f64, f64)> {
    if points.len() < 2 {
        return None;
    }
    let n = points.len() as f64;
    let (mx, my) = (points.iter().map(|p| p.0).sum::<f64>() / n, points.iter().map(|p| p.1).sum::<f64>() / n);
    let sxx: f64 = points.iter().map(|p| (p.0 - mx).powi(2)).sum();
    if sxx == 0.0 {
        return None;
    }
    let slope = points.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum::<f64>() / sxx;
    let icpt = my - slope * mx;
    let worst = points.iter().map(|p| (p.1 - (icpt + slope * p.0)).abs()).fold(0.0, f64::max);
    Some((slope, icpt, worst))
}

/// What [`map`] learned.
#[derive(Debug, Clone)]
pub struct PidMap {
    pub network: Network,
    /// The PIDs the controller says it supports.
    pub supported: BTreeSet<u8>,
    /// Fresh cars started after a hold left the controller unable to answer.
    pub restarts: usize,
    pub pids: Vec<Pid>,
}

/// One PID: its answer and the variables it answers from.
#[derive(Debug, Clone)]
pub struct Pid {
    pub pid: u8,
    pub supported: bool,
    /// Its answer's data bytes (none: no answer).
    pub answer: Option<Vec<u8>>,
    /// Why it was not mapped, or what was left out.
    pub note: Option<String>,
    /// The RAM read while it is answered, by code that does not run without a request (none:
    /// not looked for, the PID not mapped).
    pub candidates: Option<Vec<Var>>,
    /// Variables whose hold silenced the controller: its own machinery.
    pub silencing: Vec<Var>,
    pub variables: Vec<Variable>,
}

/// A variable that moves a PID's answer.
#[derive(Debug, Clone)]
pub struct Variable {
    pub var: Var,
    /// The answer, decoded, against the raw value: none when no line fits (a flag, a selector).
    pub fit: Option<Fit>,
    pub samples: Samples,
}

/// Map `pids` (default: every supported PID but the support maps) on the car `make` starts,
/// booted and asked over its diagnostic wire. `make` starts a fresh one when a hold leaves
/// the controller unable to answer.
pub fn map<'a>(make: impl Fn() -> Result<UnpacedCar, String> + 'a, pids: Option<Vec<u8>>) -> Result<PidMap, String> {
    let bench = make()?;
    let network = bench.network();
    let j1850 = network == Network::J1850Vpw;
    if !j1850 && network != Network::HsCan {
        return Err(format!("PIDs are asked over CAN or J1850 VPW; this controller is on {network:?}"));
    }
    let mut k = Asker { bench, j1850, make: Box::new(make), restarts: 0 };
    let supported = supported_pids(&mut k)?;
    let background = background(&mut k);
    let wanted: Vec<u8> = pids.unwrap_or_else(|| supported.iter().copied().filter(|p| p % 0x20 != 0).collect());
    let mut out = Vec::new();
    // Variables whose hold silenced the controller: its own machinery, left alone afterwards.
    let mut silencing_all: BTreeSet<Var> = BTreeSet::new();
    for pid in wanted {
        out.push(map_pid(&mut k, pid, &supported, &background, &mut silencing_all));
    }
    Ok(PidMap { network, supported, restarts: k.restarts, pids: out })
}

/// The PIDs the controller says it supports, from its support maps 00, 20, 40 …
pub(crate) fn supported_pids(k: &mut Asker<'_>) -> Result<BTreeSet<u8>, String> {
    let mut supported: BTreeSet<u8> = BTreeSet::new();
    let mut base = 0u8;
    while let Some(map) = k.ask(base).filter(|m| m.len() >= 4) {
        for (i, byte) in map[..4].iter().enumerate() {
            for j in 0..8 {
                if byte & (0x80 >> j) != 0 {
                    supported.insert(base + 1 + (8 * i + j) as u8);
                }
            }
        }
        if !supported.contains(&(base.wrapping_add(0x20))) || base >= 0xc0 {
            break;
        }
        base += 0x20;
    }
    if supported.is_empty() {
        return Err("the controller did not answer mode 01 PID 00 (no supported PIDs) on its diagnostic wire".into());
    }
    Ok(supported)
}

/// The instructions that run without a request: their reads and writes are not a PID's.
fn background(k: &mut Asker<'_>) -> HashSet<u32> {
    k.bench.log_access(true);
    k.bench.run_for(300.0);
    let (r, w) = k.bench.log_access(false);
    r.iter().map(|x| x.0).chain(w.iter().map(|x| x.0)).collect()
}

/// One PID: a steady answer, then the variables that move it, each fitted to the answer.
fn map_pid(k: &mut Asker<'_>, pid: u8, supported: &BTreeSet<u8>, background: &HashSet<u32>, silencing_all: &mut BTreeSet<Var>) -> Pid {
    let def = patina_obd::pid::lookup(pid);
    let mut entry = Pid { pid, supported: supported.contains(&pid), answer: None, note: None, candidates: None, silencing: Vec::new(), variables: Vec::new() };
    let (a1, a2) = two_answers(k, pid);
    let (Some(a1), Some(a2)) = (a1, a2) else {
        entry.note = Some("no answer".into());
        return entry;
    };
    entry.answer = Some(a1.clone());
    if a1 != a2 {
        entry.note = Some("the answer changes by itself between two requests: not mapped".into());
        return entry;
    }
    if STATUS.contains(&pid) {
        entry.note = Some("a status or code PID (bits, not a quantity): not mapped".into());
        return entry;
    }
    let candidates = candidates(k, pid, background, silencing_all);
    let mut found = Vec::new();
    let mut silencing = Vec::new();
    k.find(pid, &candidates, &mut found, &mut silencing);
    entry.candidates = Some(candidates);
    silencing_all.extend(silencing.iter().copied());
    entry.silencing = silencing;
    if found.len() > MAX_VARS {
        entry.note = Some(format!("{} variables move the answer; the first {MAX_VARS} are listed", found.len()));
        found.truncate(MAX_VARS);
    }
    for v in found {
        entry.variables.push(fit_variable(k, pid, v, def));
    }
    entry
}

/// Two answers to `pid`, asked until alike or out of retries.
fn two_answers(k: &mut Asker<'_>, pid: u8) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    // Two answers alike; an answer still moving (a sensor settling) gets half a second,
    // up to three times.
    let (mut a1, mut a2) = (k.ask(pid), k.ask(pid));
    for _ in 0..3 {
        if a1 == a2 {
            break;
        }
        k.bench.run_for(500.0);
        (a1, a2) = (k.ask(pid), k.ask(pid));
    }
    (a1, a2)
}

/// The RAM read while `pid` is answered, by code outside `background`, less what that code
/// writes and the variables already found silencing.
fn candidates(k: &mut Asker<'_>, pid: u8, background: &HashSet<u32>, silencing_all: &BTreeSet<Var>) -> Vec<Var> {
    k.bench.log_access(true);
    k.ask(pid);
    let (reads, writes) = k.bench.log_access(false);
    let written: HashSet<u32> = writes.iter().filter(|x| !background.contains(&x.0)).map(|x| x.1).collect();
    let mut cands: BTreeMap<u32, u8> = BTreeMap::new();
    for &(pc, addr, size) in &reads {
        if background.contains(&pc) || (addr..addr + u32::from(size)).any(|b| written.contains(&b)) {
            continue;
        }
        let s = cands.entry(addr).or_insert(size);
        *s = (*s).max(size);
    }
    // A byte read inside a word read is the word.
    let all: Vec<(u32, u8)> = cands.iter().map(|(a, s)| (*a, *s)).collect();
    all.iter()
        .filter(|(a, _)| !all.iter().any(|(b, s)| b < a && b + u32::from(*s) > *a) && !silencing_all.iter().any(|v| v.addr == *a))
        .map(|&(addr, size)| Var { addr, size: if size == 3 { 4 } else { size } })
        .collect()
}

/// Hold `v` at seven values and fit the answer, decoded by `def`'s formula, to them.
fn fit_variable(k: &mut Asker<'_>, pid: u8, v: Var, def: Option<&patina_obd::pid::Pid>) -> Variable {
    let n = def.map_or(2, |d| usize::from(d.bytes)).max(1);
    let raw = |d: &[u8]| d.iter().take(n).fold(0u64, |acc, b| acc << 8 | u64::from(*b));
    let phys = |d: &[u8]| def.map_or(raw(d) as f64, |p| (p.decode)(d));
    // Seven values across the range, then across a quarter of it, a sixteenth …,
    // until the answer follows a line (it may clamp, or wrap where a byte overflows).
    let mut best: Option<(Samples, Option<Fit>)> = None;
    for d in [1u64, 4, 16, 64, 256] {
        let span = v.top() / d;
        let samples: Samples = (1..=7u64)
            .filter_map(|i| {
                let x = span * i / 8;
                k.ask_held(pid, &[(v, x)]).map(|a| (x, a))
            })
            .collect();
        // Clamped ends: of a run of equal answers at either end, only the innermost.
        let mut pts: Vec<(f64, f64)> = samples.iter().map(|(x, a)| (*x as f64, phys(a))).collect();
        while pts.len() > 2 && pts[0].1 == pts[1].1 {
            pts.remove(0);
        }
        while pts.len() > 2 && pts[pts.len() - 1].1 == pts[pts.len() - 2].1 {
            pts.pop();
        }
        let fit = line(&pts);
        let range = pts.iter().map(|p| p.1).fold(f64::MIN, f64::max) - pts.iter().map(|p| p.1).fold(f64::MAX, f64::min);
        let good = pts.len() >= 3 && fit.is_some_and(|f| f.2 <= 0.02 * range.max(1e-9) && f.0 != 0.0);
        let better = best.as_ref().is_none_or(|b| b.1.is_none_or(|bf| fit.is_some_and(|f| f.2 < bf.2)));
        if good || better {
            best = Some((samples, fit));
        }
        if good {
            break;
        }
    }
    let (samples, fit) = best.unwrap_or_default();
    // No line: the answer depends on it some other way (a flag, a selector).
    Variable { var: v, fit: fit.filter(|f| f.0 != 0.0), samples }
}
