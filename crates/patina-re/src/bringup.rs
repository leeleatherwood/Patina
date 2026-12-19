//! What a controller image is missing from its board, found by running it: the questions
//! bringing a controller up in the simulator asks first (site/src/howto/bring-up.md), answered
//! in one run for any CPU Patina emulates ([`Target`]: the SH7058's [`Sim`], the CPU32's
//! [`Rig32`]).
//!
//! - **Spin loops**: where the CPU keeps running the same few instructions, and what those
//!   instructions read (a register bit that never changes is hardware not modelled).
//! - **Vectors never taken**: an interrupt vector with a handler of its own (not the default
//!   handler many vectors share) whose interrupt never came: a timer, capture or serial
//!   channel the board does not raise.
//! - **Registers no model behaves for**: peripheral registers used that the chip model keeps
//!   as plain storage.
//! - **Watchdog feeds**: the gaps between them, against the watchdog's timeout.
//! - **Frames sent** per identifier, and the **fault codes** set ([`ask_codes`], OBD-II
//!   modes 03 / 07 on the diagnostic wire).
//!
//! Also [`trace`]: every write (and optionally read) of an address range, with the code
//! address, value and time — runtime cross-references, which static analysis misses for
//! pointer and GBR-relative accesses.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::board::{Frame, Region, Target, Wire};
use crate::cpu32::board::Rig32;
use crate::sh::emu::Access;
use crate::sh::sh7058::board::{CPU_HZ, Sim};
use crate::{Image, Insn};

impl Target for Sim {
    fn hz(&self) -> f64 {
        CPU_HZ as f64
    }
    fn cycle(&self) -> u64 {
        self.machine.cycle
    }
    fn run(&mut self, n: u64) -> Option<String> {
        let stop = if self.ignition { Sim::run(self, n) } else { self.run_powered(n) };
        stop.map(|s| format!("{s:?}"))
    }
    fn pc(&self) -> u32 {
        self.machine.pc
    }
    fn vbr(&self) -> u32 {
        self.machine.vbr
    }
    fn asleep(&self) -> bool {
        self.machine.asleep()
    }
    fn history(&self) -> Vec<u32> {
        self.machine.history.iter().copied().collect()
    }
    fn keep_history(&mut self, n: usize) {
        self.machine.history_len = n;
    }
    fn taken(&self) -> BTreeMap<u8, u64> {
        self.machine.taken.clone()
    }
    fn peek(&self, addr: u32, size: u8) -> Option<u32> {
        self.machine.peek(addr, size)
    }
    fn read_span(&mut self, span: Option<(u32, u32)>) -> Vec<Access> {
        self.machine.read_span = span;
        std::mem::take(&mut self.machine.span_reads)
    }
    fn image(&self) -> &Image {
        self.machine.image()
    }
    fn decode(&self, addr: u32) -> Option<Insn> {
        crate::sh::decode_as(self.machine.image(), u64::from(addr), self.machine.cpu)
    }
    fn interrupt_vectors(&self) -> Vec<u8> {
        use crate::sh::sh7058::chip::sh7058::PRIORITIES;
        // NMI, the user break, then the on-chip sources.
        let mut v: BTreeSet<u8> = [11, 12].into_iter().collect();
        v.extend(PRIORITIES.iter().filter(|p| p.1 >= p.0).flat_map(|p| p.0..=p.1));
        v.into_iter().collect()
    }
    fn region(&self, addr: u32) -> Region {
        use crate::sh::sh7058::chip::{IO_BASE, RAM_BASE};
        if self.machine.image().holds(u64::from(addr)) {
            Region::Image
        } else if (RAM_BASE..IO_BASE).contains(&addr) {
            Region::Ram
        } else if (crate::sh::sh7058::flash::FCCS..crate::sh::sh7058::flash::FCCS + 0x10).contains(&addr) {
            Region::Register(Some("flash controller".into()))
        } else if addr >= IO_BASE {
            Region::Register(self.chip.borrow().unit(addr))
        } else {
            Region::Unmapped
        }
    }
    fn registers(&self) -> Vec<(u32, u64, u64)> {
        self.chip.borrow().io.uses.iter().map(|(a, u)| (*a, u.reads, u.writes)).collect()
    }
    fn feed_mark(&self) -> Option<u64> {
        let chip = self.chip.borrow();
        chip.fed.map(|_| chip.fed_at)
    }
    fn watchdog_ms(&self) -> Option<f64> {
        self.watchdog.map(|w| w.timeout_ms)
    }
    fn reset_due(&self) -> bool {
        Sim::reset_due(self)
    }
    fn take_frames(&mut self) -> Vec<Frame> {
        let n = self.chip.borrow().can.len();
        (0..n).flat_map(|k| self.take_sent(k).into_iter().map(move |f| Frame { bus: k, id: u32::from(f.id), data: f.data })).collect()
    }
    fn wire(&self) -> Option<Wire> {
        self.diagnostic_can.map(Wire::Can)
    }
    fn send(&mut self, f: &Frame) {
        let cycle = self.machine.cycle;
        self.chip.borrow_mut().receive(f.bus, crate::sh::sh7058::chip::CanFrame { cycle, id: f.id as u16, data: f.data.clone() });
    }
    fn watch(&mut self, from: u32, len: u32, reads: bool) {
        self.machine.watch.extend((0..len).map(|i| from.wrapping_add(i)));
        self.machine.watch_reads |= reads;
    }
    fn take_watched(&mut self) -> (Vec<Access>, Vec<Access>) {
        (std::mem::take(&mut self.machine.watched), std::mem::take(&mut self.machine.watched_reads))
    }
}

impl Target for Rig32 {
    fn hz(&self) -> f64 {
        Rig32::hz(self)
    }
    fn cycle(&self) -> u64 {
        self.machine.cycle
    }
    fn run(&mut self, n: u64) -> Option<String> {
        match self.run_cycles(n) {
            crate::sh::emu::Stop::StepLimit => None,
            s => Some(format!("{s:?}")),
        }
    }
    fn pc(&self) -> u32 {
        self.machine.pc
    }
    fn vbr(&self) -> u32 {
        self.machine.vbr
    }
    fn asleep(&self) -> bool {
        self.machine.is_stopped()
    }
    fn history(&self) -> Vec<u32> {
        self.machine.history.iter().copied().collect()
    }
    fn keep_history(&mut self, n: usize) {
        self.machine.history_len = n;
    }
    fn taken(&self) -> BTreeMap<u8, u64> {
        self.machine.taken.clone()
    }
    fn peek(&self, addr: u32, size: u8) -> Option<u32> {
        self.machine.peek(addr, size)
    }
    fn read_span(&mut self, span: Option<(u32, u32)>) -> Vec<Access> {
        self.machine.read_span = span;
        std::mem::take(&mut self.machine.span_reads)
    }
    fn image(&self) -> &Image {
        self.machine.image()
    }
    fn decode(&self, addr: u32) -> Option<Insn> {
        crate::cpu32::decode(self.machine.image(), u64::from(addr))
    }
    fn interrupt_vectors(&self) -> Vec<u8> {
        // The autovectors (levels 1–7) and the user vectors the modules are given.
        (25..=31).chain(64..=255).collect()
    }
    fn region(&self, addr: u32) -> Region {
        let addr = addr & crate::cpu32::ADDR_MASK;
        if self.machine.image().holds(u64::from(addr)) {
            return Region::Image;
        }
        if let Some(c) = self.chips.iter().find(|c| {
            let c = c.borrow();
            (c.start..c.start + c.len).contains(&addr)
        }) {
            return Region::Register(Some(format!("board chip {}", c.borrow().name)));
        }
        if addr >= 0x00ff_f000 {
            return Region::Register(if self.chip.borrow().unknown.contains_key(&addr) { None } else { Some("MC68336 module".into()) });
        }
        Region::Ram
    }
    fn registers(&self) -> Vec<(u32, u64, u64)> {
        let mut r: Vec<(u32, u64, u64)> = self.chip.borrow().unknown.iter().map(|(a, u)| (*a, u.0, u.1)).collect();
        for c in &self.chips {
            r.extend(c.borrow().uses.iter().map(|(a, u)| (*a, u.0, u.1)));
        }
        r
    }
    fn feed_mark(&self) -> Option<u64> {
        Some(self.chip.borrow().watchdog_services)
    }
    fn watchdog_ms(&self) -> Option<f64> {
        None
    }
    fn reset_due(&self) -> bool {
        false
    }
    fn take_frames(&mut self) -> Vec<Frame> {
        self.take_sent()
            .into_iter()
            .filter(|f| f.len() >= 3)
            .map(|f| Frame { bus: 0, id: u32::from_be_bytes([0, f[0], f[1], f[2]]), data: f[3..].to_vec() })
            .collect()
    }
    fn wire(&self) -> Option<Wire> {
        Some(Wire::J1850)
    }
    fn send(&mut self, f: &Frame) {
        let mut bytes = f.id.to_be_bytes()[1..].to_vec();
        bytes.extend(&f.data);
        self.receive(&bytes);
    }
    fn watch(&mut self, from: u32, len: u32, reads: bool) {
        self.machine.watch.extend((0..len).map(|i| from.wrapping_add(i) & crate::cpu32::ADDR_MASK));
        self.machine.watch_reads |= reads;
    }
    fn take_watched(&mut self) -> (Vec<Access>, Vec<Access>) {
        (std::mem::take(&mut self.machine.watched), std::mem::take(&mut self.machine.watched_reads))
    }
}

/// A loop the CPU spun in.
#[derive(Debug, Clone, Serialize)]
pub struct Spin {
    /// The span of code the loop runs (its lowest and highest instruction).
    pub from: u32,
    pub to: u32,
    /// Share of the run's samples the CPU was found in it (asleep samples count too).
    pub share: f64,
    pub first_ms: f64,
    pub last_ms: f64,
    /// The CPU was in it when the run ended.
    pub at_end: bool,
    /// Its instructions.
    pub code: Vec<String>,
    /// Immediate masks / bit numbers (as masks) its tests and compares use.
    pub masks: Vec<u32>,
    /// What it does.
    pub kind: SpinKind,
    /// The addresses it reads again and again (outside the image).
    pub polls: Vec<Poll>,
    /// For a scan: the span read while watched (first, last address) and how many addresses.
    pub scanned: Option<(u32, u32, usize)>,
}

/// What a spin loop does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SpinKind {
    /// It reads the same addresses over and over: waiting for them to change.
    Poll,
    /// It reads its way through memory: a copy, a sum, a test.
    Scan,
    /// It reads nothing outside the image: a counted wait or an idle loop.
    Delay,
}

/// An address a spin loop reads.
#[derive(Debug, Clone, Serialize)]
pub struct Poll {
    pub addr: u32,
    pub size: u8,
    pub reads: usize,
    /// The distinct values read (at most 4).
    pub values: Vec<u32>,
    /// What the address is ([`Region::describe`]).
    pub what: String,
    /// A peripheral register the chip model keeps as plain storage: nothing will change it.
    pub unmodelled: bool,
}

/// A vector with a handler of its own.
#[derive(Debug, Clone, Serialize)]
pub struct Vector {
    pub vbr: u32,
    pub vector: u8,
    pub handler: u32,
    pub taken: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Register {
    pub addr: u32,
    pub reads: u64,
    pub writes: u64,
    /// The model's unit for it; `None`: plain storage.
    pub unit: Option<String>,
}

/// The board watchdog's feeds.
#[derive(Debug, Clone, Serialize)]
pub struct Feeds {
    /// Feeds seen (changes of the feed mark, at the sampling's resolution).
    pub count: usize,
    pub first_ms: Option<f64>,
    /// The longest gap between feeds (from the start for the first), and when it ended.
    pub longest_ms: f64,
    longest_ends_ms: f64,
    median_ms: Option<f64>,
    /// Since the last feed, at the end of the run.
    since_last_ms: f64,
    pub timeout_ms: Option<f64>,
}

/// Frames sent with one identifier.
#[derive(Debug, Clone, Serialize)]
pub struct Sent {
    pub bus: usize,
    pub id: u32,
    pub count: usize,
    pub first_ms: f64,
    pub period_ms: f64,
    pub last: Vec<u8>,
    /// Each byte's value if it held it in every frame of the run, else `None`.
    pub constant: Vec<Option<u8>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub ms: f64,
    /// Why the CPU stopped, when it did.
    pub stop: Option<String>,
    pub pc: u32,
    pub asleep: bool,
    pub spins: Vec<Spin>,
    /// Vectors with a handler of their own whose interrupt never came.
    pub never_taken: Vec<Vector>,
    /// Vectors with a handler of their own that were taken.
    pub taken: Vec<Vector>,
    /// The vector table bases seen during the run.
    pub vbrs: Vec<u32>,
    /// Every interrupt and exception taken: vector → count.
    pub interrupts: BTreeMap<u8, u64>,
    /// Peripheral registers the model keeps as plain storage, most used first.
    pub unmodelled: Vec<Register>,
    /// Modelled registers used, most used first.
    pub modelled: Vec<Register>,
    pub watchdog: Option<Feeds>,
    /// When the board first came due a reset (its watchdog run out with the key on).
    pub reset_due_ms: Option<f64>,
    pub sent: Vec<Sent>,
}

/// How often the run is sampled.
const SAMPLE_MS: f64 = 0.05;
/// The instructions kept to find a loop in.
const HISTORY: usize = 64;
/// The longest loop body looked for, in instructions.
const MAX_BODY: usize = 20;

/// The smallest period the end of `h` repeats with, at least three times over.
fn period(h: &[u32]) -> Option<usize> {
    let n = h.len();
    (1..=MAX_BODY).find(|&p| {
        let need = (3 * p).max(12);
        n >= need && (n - need + p..n).all(|i| h[i] == h[i - p])
    })
}

/// Immediates of the tests and compares in a loop's instructions, as masks.
fn masks(code: &[Insn]) -> Vec<u32> {
    let mut out = BTreeSet::new();
    for i in code {
        let t = i.text.to_ascii_lowercase();
        let bit = ["btst", "bclr", "bset", "bchg", "band", "bld"].iter().any(|m| t.starts_with(m));
        let test = bit || ["tst", "and", "cmp", "or"].iter().any(|m| t.starts_with(m));
        let Some(imm) = t.split_once('#').map(|x| x.1.split([',', ' ']).next().unwrap_or("")) else { continue };
        if !test {
            continue;
        }
        let v = if let Some(h) = imm.strip_prefix("0x").or_else(|| imm.strip_prefix('$')) {
            u32::from_str_radix(h, 16).ok()
        } else {
            imm.parse::<i64>().ok().map(|v| v as u32)
        };
        if let Some(v) = v {
            out.insert(if bit { 1u32.checked_shl(v).unwrap_or(0) } else { v });
        }
    }
    out.into_iter().collect()
}

/// A loop seen: (samples in it, first and last cycle, the reads it made while watched, its
/// body's instruction addresses).
type Seen = (u64, u64, u64, Vec<Access>, Vec<u32>);
/// Frames of one identifier: (count, first and last cycle, last data, each byte's value while
/// it has held one).
type Count = (usize, u64, u64, Vec<u8>, Vec<Option<u8>>);

/// Boot (or go on running) `t` for `ms` of emulated time, giving it `sends` (at ms, frame) on
/// the way, and report what its board is missing.
pub fn observe(t: &mut dyn Target, ms: f64, sends: &[(f64, Frame)]) -> Report {
    let mut w = watch(t, ms, sends);
    let end_cycle = t.cycle();
    let spins = spins(&*t, std::mem::take(&mut w.loops), &w);
    let taken = t.taken();
    let (never, seen) = vectors(&*t, &w.vbrs, &taken);
    let (modelled, unmodelled) = registers(&*t);
    let watchdog = feeds(&*t, &w, end_cycle);
    let start = w.start;
    Report {
        ms: (w.ms(end_cycle - start) * 100.0).round() / 100.0,
        stop: w.stop.take(),
        pc: t.pc(),
        asleep: t.asleep(),
        spins,
        never_taken: never,
        taken: seen,
        vbrs: std::mem::take(&mut w.vbrs).into_iter().collect(),
        interrupts: taken,
        unmodelled,
        modelled,
        watchdog,
        reset_due_ms: w.reset_due.map(|c| (w.ms(c - start) * 100.0).round() / 100.0),
        sent: std::mem::take(&mut w.sent)
            .into_iter()
            .map(|((bus, id), (count, first, last, data, constant))| Sent {
                bus,
                id,
                count,
                first_ms: (w.ms(first - start) * 100.0).round() / 100.0,
                period_ms: if count > 1 { (w.ms(last - first) / (count - 1) as f64 * 100.0).round() / 100.0 } else { 0.0 },
                last: data,
                constant,
            })
            .collect(),
    }
}

/// What [`observe`] gathers while the target runs, sample by sample.
struct Watch {
    /// The cycle the run started at.
    start: u64,
    /// The target's clock.
    hz: f64,
    samples: u64,
    /// Why the CPU stopped, when it did.
    stop: Option<String>,
    /// Loops by span: (samples, first, last cycle, the reads seen).
    loops: BTreeMap<(u32, u32), Seen>,
    /// The loop whose reads are watched over the current slice.
    probing: Option<(u32, u32)>,
    vbrs: BTreeSet<u32>,
    /// The watchdog's feed mark when last sampled.
    mark: Option<u64>,
    /// The gaps between feeds: (length, cycle it ended).
    gaps: Vec<(u64, u64)>,
    last_feed: u64,
    /// The cycle the board first came due a reset.
    reset_due: Option<u64>,
    sent: BTreeMap<(usize, u32), Count>,
    /// The loop the CPU was in at the last sample.
    last_loop: Option<(u32, u32)>,
}

impl Watch {
    /// `c` cycles in milliseconds.
    fn ms(&self, c: u64) -> f64 {
        c as f64 * 1000.0 / self.hz
    }

    /// After a slice: the frames sent, the watched loop's reads, the vector base, a watchdog
    /// feed, a reset come due, and the loop the CPU is in.
    fn sample(&mut self, t: &mut dyn Target) {
        let cycle = t.cycle();
        for f in t.take_frames() {
            let e = self.sent.entry((f.bus, f.id)).or_insert_with(|| (0, cycle, cycle, Vec::new(), f.data.iter().map(|&b| Some(b)).collect()));
            e.0 += 1;
            e.2 = cycle;
            keep_constant(&mut e.4, &f.data);
            e.3 = f.data;
        }
        if let Some(span) = self.probing.take() {
            let reads = t.read_span(None);
            if let Some(l) = self.loops.get_mut(&span) {
                l.3.extend(reads);
            }
        }
        self.vbrs.insert(t.vbr());
        let m = t.feed_mark();
        if m != self.mark {
            self.gaps.push((cycle - self.last_feed, cycle));
            self.last_feed = cycle;
            self.mark = m;
        }
        if self.reset_due.is_none() && t.reset_due() {
            self.reset_due = Some(cycle);
        }
        self.samples += 1;
        self.last_loop = None;
        if !t.asleep() {
            self.find_loop(t, cycle);
        }
    }

    /// The loop the CPU is in, if the end of its history repeats: counted, and its reads
    /// watched over the next slice if none were seen yet.
    fn find_loop(&mut self, t: &mut dyn Target, cycle: u64) {
        let h = t.history();
        if let Some(p) = period(&h) {
            let body = &h[h.len() - p..];
            let span = (*body.iter().min().unwrap_or(&0), *body.iter().max().unwrap_or(&0));
            let l = self.loops.entry(span).or_insert_with(|| (0, cycle, cycle, Vec::new(), body.to_vec()));
            l.0 += 1;
            l.2 = cycle;
            if l.3.is_empty() && self.probing.is_none() {
                // Watch what it reads over the next slice.
                t.read_span(Some(span));
                self.probing = Some(span);
            }
            self.last_loop = Some(span);
        }
    }
}

/// Run `t` for `ms` of emulated time in slices of [`SAMPLE_MS`], giving it `sends` on the way
/// and sampling after each slice, until the time is up or the CPU stops.
fn watch(t: &mut dyn Target, ms: f64, sends: &[(f64, Frame)]) -> Watch {
    let hz = t.hz();
    let slice = ((SAMPLE_MS * hz / 1000.0) as u64).max(1);
    let start = t.cycle();
    let end = start + (ms * hz / 1000.0) as u64;
    t.keep_history(HISTORY);
    let mut sends: Vec<&(f64, Frame)> = sends.iter().collect();
    sends.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut sends = sends.into_iter().peekable();

    let mut w = Watch {
        start,
        hz,
        samples: 0,
        stop: None,
        loops: BTreeMap::new(),
        probing: None,
        vbrs: BTreeSet::new(),
        mark: t.feed_mark(),
        gaps: Vec::new(),
        last_feed: start,
        reset_due: None,
        sent: BTreeMap::new(),
        last_loop: None,
    };
    while t.cycle() < end {
        let now_ms = w.ms(t.cycle() - start);
        while let Some((_, f)) = sends.next_if(|s| s.0 <= now_ms) {
            t.send(f);
        }
        let next_send = sends.peek().map_or(u64::MAX, |s| start + (s.0 * hz / 1000.0).ceil() as u64);
        let n = slice.min(end - t.cycle()).min(next_send.saturating_sub(t.cycle()).max(1));
        w.stop = t.run(n);
        w.sample(t);
        if w.stop.is_some() {
            break;
        }
    }
    if w.probing.is_some() {
        t.read_span(None);
    }
    w
}

/// The loops worth reporting (seen at least three times, or the one the run ended in), the
/// largest share of the run first, at most 12.
fn spins(t: &dyn Target, loops: BTreeMap<(u32, u32), Seen>, w: &Watch) -> Vec<Spin> {
    let mut spins: Vec<Spin> = loops.into_iter().filter(|(span, l)| l.0 >= 3 || w.last_loop == Some(*span)).map(|(span, l)| spin(t, span, l, w)).collect();
    spins.sort_by(|a, b| b.share.total_cmp(&a.share));
    spins.truncate(12);
    spins
}

/// One loop as a spin: its code, and from what it read outside the image, what kind of loop
/// it is and what it polls.
fn spin(t: &dyn Target, span: (u32, u32), (n, first, last, reads, body): Seen, w: &Watch) -> Spin {
    let pcs: BTreeSet<u32> = body.into_iter().collect();
    let code: Vec<Insn> = pcs.iter().filter_map(|&a| t.decode(a)).collect();
    let mut by: BTreeMap<(u32, u8), (usize, BTreeSet<u32>)> = BTreeMap::new();
    for r in reads.iter().filter(|r| t.region(r.addr) != Region::Image) {
        let e = by.entry((r.addr, r.size)).or_default();
        e.0 += 1;
        if e.1.len() < 4 {
            e.1.insert(r.value);
        }
    }
    let once: Vec<u32> = by.iter().filter(|(_, v)| v.0 == 1).map(|(k, _)| k.0).collect();
    let scanned = (once.len() >= 4).then(|| (once[0], once[once.len() - 1], once.len()));
    let repeated = by.values().any(|v| v.0 > 1) || by.len() == 1;
    let kind = if by.is_empty() {
        SpinKind::Delay
    } else if repeated && scanned.is_none() {
        SpinKind::Poll
    } else {
        SpinKind::Scan
    };
    let polls = by
        .into_iter()
        .filter(|(_, v)| v.0 > 1 || scanned.is_none())
        .map(|((addr, size), (reads, values))| {
            let region = t.region(addr);
            Poll { addr, size, reads, values: values.into_iter().collect(), what: region.describe(), unmodelled: region == Region::Register(None) }
        })
        .collect();
    Spin {
        from: span.0,
        to: span.1,
        share: (n as f64 / w.samples.max(1) as f64 * 1000.0).round() / 1000.0,
        first_ms: (w.ms(first - w.start) * 100.0).round() / 100.0,
        last_ms: (w.ms(last - w.start) * 100.0).round() / 100.0,
        at_end: w.last_loop == Some(span),
        masks: masks(&code),
        code: code.iter().map(|i| format!("{:#07x}  {}", i.addr, i.text)).collect(),
        kind,
        polls,
        scanned,
    }
}

/// Vector tables: the handlers many vectors share are the default. The vectors with a
/// handler of their own in each table seen, as (never taken, taken).
fn vectors(t: &dyn Target, vbrs: &BTreeSet<u32>, taken: &BTreeMap<u8, u64>) -> (Vec<Vector>, Vec<Vector>) {
    let interrupts = t.interrupt_vectors();
    let (mut never, mut seen) = (Vec::new(), Vec::new());
    for &vbr in vbrs {
        let table: Vec<(u8, u32)> = (0..=255u8).filter_map(|v| Some((v, t.peek(vbr.wrapping_add(4 * u32::from(v)), 4)?))).collect();
        let mut sharing: BTreeMap<u32, usize> = BTreeMap::new();
        for (_, h) in &table {
            *sharing.entry(*h).or_default() += 1;
        }
        for &(v, h) in &table {
            let real = h != 0 && h != 0xffff_ffff && h % 2 == 0 && matches!(t.region(h), Region::Image | Region::Ram);
            if !interrupts.contains(&v) || !real || sharing[&h] > 3 {
                continue;
            }
            let n = taken.get(&v).copied().unwrap_or(0);
            let x = Vector { vbr, vector: v, handler: h, taken: n };
            if n == 0 { never.push(x) } else { seen.push(x) }
        }
    }
    (never, seen)
}

/// The peripheral registers used, most used first, as (modelled, unmodelled).
fn registers(t: &dyn Target) -> (Vec<Register>, Vec<Register>) {
    let mut regs: Vec<Register> = t
        .registers()
        .into_iter()
        .map(|(addr, reads, writes)| Register {
            addr,
            reads,
            writes,
            unit: match t.region(addr) {
                Region::Register(u) => u,
                _ => None,
            },
        })
        .collect();
    regs.sort_by_key(|r| std::cmp::Reverse(r.reads + r.writes));
    let (mut modelled, mut unmodelled): (Vec<Register>, Vec<Register>) = regs.into_iter().partition(|r| r.unit.is_some());
    modelled.truncate(40);
    unmodelled.truncate(60);
    (modelled, unmodelled)
}

/// The watchdog feeds seen up to `end_cycle`, when the board has a watchdog.
fn feeds(t: &dyn Target, w: &Watch, end_cycle: u64) -> Option<Feeds> {
    let (gaps, start) = (&w.gaps, w.start);
    w.mark.map(|_| {
        let mut g: Vec<f64> = gaps.iter().skip(1).map(|g| w.ms(g.0)).collect();
        g.sort_by(f64::total_cmp);
        let longest = gaps.iter().max_by_key(|g| g.0);
        Feeds {
            count: gaps.len(),
            first_ms: gaps.first().map(|g| (w.ms(g.1 - start) * 100.0).round() / 100.0),
            longest_ms: longest.map_or(0.0, |g| (w.ms(g.0) * 100.0).round() / 100.0),
            longest_ends_ms: longest.map_or(0.0, |g| (w.ms(g.1 - start) * 100.0).round() / 100.0),
            median_ms: g.get(g.len() / 2).map(|m| (m * 100.0).round() / 100.0),
            since_last_ms: (w.ms(end_cycle - w.last_feed) * 100.0).round() / 100.0,
            timeout_ms: t.watchdog_ms(),
        }
    })
}

/// One identifier a run sent, beside the same identifier in a capture of a real vehicle's bus.
#[derive(Debug, Clone, Serialize)]
pub struct Against {
    pub bus: usize,
    pub id: u32,
    pub period_ms: f64,
    /// The median gap between the capture's frames.
    pub capture_period_ms: f64,
    pub len: usize,
    pub capture_len: usize,
    /// Each byte as the run sent it: its value when it never changed, `..` when it did.
    pub bytes: String,
    /// The same of the capture.
    pub capture_bytes: String,
    /// Byte positions where the two disagree: both constant with different values, or one
    /// constant and the other changing.
    pub differ: Vec<usize>,
}

/// A run's frames against a capture of the real vehicle's bus ([`against_capture`]).
#[derive(Debug, Clone, Serialize)]
pub struct CaptureComparison {
    pub capture_frames: usize,
    pub capture_seconds: f64,
    /// Identifiers both carry.
    pub compared: Vec<Against>,
    /// Identifiers the run sent that the capture never carries: (bus, id).
    pub not_in_capture: Vec<(usize, u32)>,
    /// Identifiers the capture carries that the run never sent, with their period (ms): other
    /// modules' messages, or ones the controller sends only on a board or in a state the run
    /// did not give it.
    pub capture_only: Vec<(u32, f64)>,
}

/// Each byte's value while every frame so far has held it: a byte that changes in `frame`, or
/// that one frame has and another lacks, is no longer constant.
fn keep_constant(constant: &mut Vec<Option<u8>>, frame: &[u8]) {
    constant.resize(constant.len().max(frame.len()), None);
    for (k, c) in constant.iter_mut().enumerate() {
        if frame.get(k).copied() != *c {
            *c = None;
        }
    }
}

/// Each byte's value if it holds it in every one of `frames`, else `None`.
fn constant_bytes<'a>(mut frames: impl Iterator<Item = &'a [u8]>) -> Vec<Option<u8>> {
    let Some(first) = frames.next() else { return Vec::new() };
    let mut c = first.iter().map(|&b| Some(b)).collect();
    frames.for_each(|f| keep_constant(&mut c, f));
    c
}

/// Constant bytes as text: `4F 44 .. 00`.
fn byte_pattern(c: &[Option<u8>]) -> String {
    c.iter().map(|b| b.map_or("..".to_string(), |b| format!("{b:02X}"))).collect::<Vec<_>>().join(" ")
}

/// Compare what a run sent ([`Report::sent`]) with a capture of a real vehicle's bus (frames
/// with their time in seconds, as [`patina_core::can::read_candump`] reads them): for each
/// identifier both carry, the periods, the lengths and the bytes that hold one value in each.
/// Identifiers are matched whatever bus the run sent them on: a capture is of one bus.
pub fn against_capture(sent: &[Sent], capture: &[(f64, patina_core::CanFrame)]) -> CaptureComparison {
    let mut by: BTreeMap<u32, Vec<&(f64, patina_core::CanFrame)>> = BTreeMap::new();
    for f in capture {
        by.entry(f.1.id).or_default().push(f);
    }
    let period = |fs: &[&(f64, patina_core::CanFrame)]| {
        let mut gaps: Vec<f64> = fs.windows(2).map(|w| (w[1].0 - w[0].0) * 1000.0).collect();
        gaps.sort_by(f64::total_cmp);
        gaps.get(gaps.len() / 2).map_or(0.0, |g| (g * 100.0).round() / 100.0)
    };
    let mut compared = Vec::new();
    let mut not_in_capture = Vec::new();
    for s in sent {
        let Some(fs) = by.get(&s.id) else {
            not_in_capture.push((s.bus, s.id));
            continue;
        };
        let cap = constant_bytes(fs.iter().map(|f| f.1.payload()));
        let n = s.constant.len().max(cap.len());
        let differ = (0..n)
            .filter(|&k| {
                let (a, b) = (s.constant.get(k).copied().flatten(), cap.get(k).copied().flatten());
                a != b || k >= s.constant.len() || k >= cap.len()
            })
            .collect();
        compared.push(Against {
            bus: s.bus,
            id: s.id,
            period_ms: s.period_ms,
            capture_period_ms: period(fs),
            len: s.last.len(),
            capture_len: fs.last().map_or(0, |f| f.1.payload().len()),
            bytes: byte_pattern(&s.constant),
            capture_bytes: byte_pattern(&cap),
            differ,
        });
    }
    let capture_only = by.iter().filter(|(id, _)| !sent.iter().any(|s| s.id == **id)).map(|(id, fs)| (*id, period(fs))).collect();
    let (first, last) = (capture.first().map_or(0.0, |f| f.0), capture.last().map_or(0.0, |f| f.0));
    CaptureComparison { capture_frames: capture.len(), capture_seconds: ((last - first) * 100.0).round() / 100.0, compared, not_in_capture, capture_only }
}

/// Ask the controller for its OBD-II trouble codes on its diagnostic wire: `service` 0x03
/// (stored) or 0x07 (pending), functionally addressed, waiting up to `wait_ms` of emulated
/// time. The codes as their two bytes, by the answering node; an error when none answered.
pub fn ask_codes(t: &mut dyn Target, service: u8, wait_ms: f64) -> Result<Vec<(u32, [u8; 2])>, String> {
    let wire = t.wire().ok_or("no diagnostic wire")?;
    let hz = t.hz();
    let end = t.cycle() + (wait_ms * hz / 1000.0) as u64;
    let step = ((hz / 1000.0) as u64).max(1);
    let answer = service + 0x40;
    let mut codes = Vec::new();
    let mut answered = false;
    match wire {
        Wire::Can(k) => {
            t.send(&Frame { bus: k, id: 0x7df, data: vec![0x01, service, 0, 0, 0, 0, 0, 0] });
            // Multi-frame answers per node: (bytes expected, bytes so far).
            let mut long: BTreeMap<u32, (usize, Vec<u8>)> = BTreeMap::new();
            let mut done: BTreeMap<u32, Vec<u8>> = BTreeMap::new();
            while t.cycle() < end {
                if let Some(s) = t.run(step) {
                    return Err(format!("the CPU stopped: {s}"));
                }
                for f in t.take_frames().into_iter().filter(|f| f.bus == k && (0x7e8..=0x7ef).contains(&f.id) && !f.data.is_empty()) {
                    let d = &f.data;
                    match d[0] >> 4 {
                        0 => {
                            let n = usize::from(d[0] & 15).min(d.len() - 1);
                            done.insert(f.id, d[1..1 + n].to_vec());
                        }
                        1 if d.len() >= 2 => {
                            let n = usize::from(d[0] & 15) << 8 | usize::from(d[1]);
                            long.insert(f.id, (n, d[2..].to_vec()));
                            t.send(&Frame { bus: k, id: f.id - 8, data: vec![0x30, 0, 0, 0, 0, 0, 0, 0] });
                        }
                        2 => {
                            if let Some((n, b)) = long.get_mut(&f.id) {
                                b.extend(&d[1..]);
                                if b.len() >= *n {
                                    b.truncate(*n);
                                    done.insert(f.id, std::mem::take(b));
                                    long.remove(&f.id);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            for (id, p) in done {
                if p.first() != Some(&answer) {
                    continue;
                }
                answered = true;
                // CAN answers carry a count after the service byte.
                for c in p.get(2..).unwrap_or(&[]).as_chunks::<2>().0 {
                    if *c != [0, 0] {
                        codes.push((id, [c[0], c[1]]));
                    }
                }
            }
        }
        Wire::J1850 => {
            t.send(&Frame { bus: 0, id: 0x0068_6af1, data: vec![service] });
            while t.cycle() < end {
                if let Some(s) = t.run(step) {
                    return Err(format!("the CPU stopped: {s}"));
                }
                for f in t.take_frames() {
                    if f.data.first() != Some(&answer) {
                        continue;
                    }
                    answered = true;
                    // Three codes a frame (no count), padded with zeros, then the CRC.
                    for c in f.data[1..f.data.len().saturating_sub(1).max(1)].as_chunks::<2>().0 {
                        if *c != [0, 0] {
                            codes.push((f.id & 0xff, [c[0], c[1]]));
                        }
                    }
                }
            }
            // A node with no codes may stay silent on J1850 (the GM P59 does): it has none if
            // it answers otherwise.
            if !answered {
                t.send(&Frame { bus: 0, id: 0x0068_6af1, data: vec![0x01, 0x00] });
                let end = t.cycle() + (wait_ms * hz / 1000.0) as u64;
                while t.cycle() < end && !answered {
                    if let Some(s) = t.run(step) {
                        return Err(format!("the CPU stopped: {s}"));
                    }
                    answered = t.take_frames().iter().any(|f| f.data.first() == Some(&0x41));
                }
            }
        }
    }
    if answered { Ok(codes) } else { Err(format!("no answer to service {service:02X} in {wait_ms} ms")) }
}

/// One access in a trace.
#[derive(Debug, Clone, Serialize)]
pub struct Traced {
    pub ms: f64,
    pub pc: u32,
    pub addr: u32,
    pub size: u8,
    pub value: u32,
    pub write: bool,
}

/// What a trace found.
#[derive(Debug, Clone, Serialize)]
pub struct Trace {
    pub ms: f64,
    pub stop: Option<String>,
    /// Accesses in time order (the first `limit`).
    pub accesses: Vec<Traced>,
    /// Accesses made in all (beyond `limit` too, up to the emulator's own cap).
    pub total: usize,
    /// By code address: (pc, write, count, first / last value).
    by_code: Vec<(u32, bool, usize, u32, u32)>,
}

/// Run `t` for `ms`, keeping every write (and with `reads` every read) of `len` bytes from
/// `from`: which code touches the range, what it stores, when.
pub fn trace(t: &mut dyn Target, from: u32, len: u32, reads: bool, ms: f64, sends: &[(f64, Frame)], limit: usize) -> Trace {
    let hz = t.hz();
    let start = t.cycle();
    t.watch(from, len, reads);
    let mut sends: Vec<&(f64, Frame)> = sends.iter().collect();
    sends.sort_by(|a, b| a.0.total_cmp(&b.0));
    let end = start + (ms * hz / 1000.0) as u64;
    let mut stop = None;
    let mut all: Vec<Traced> = Vec::new();
    let mut by: BTreeMap<(u32, bool), (usize, u32, u32)> = BTreeMap::new();
    let mut total = 0;
    let to_ms = |c: u64| ((c.saturating_sub(start)) as f64 * 1000.0 / hz * 1000.0).round() / 1000.0;
    let mut collect = |t: &mut dyn Target| {
        let (w, r) = t.take_watched();
        let mut batch: Vec<(Access, bool)> = w.into_iter().map(|a| (a, true)).chain(r.into_iter().map(|a| (a, false))).collect();
        batch.sort_by_key(|(a, _)| a.cycle);
        for (a, write) in batch {
            total += 1;
            let e = by.entry((a.pc, write)).or_insert((0, a.value, a.value));
            e.0 += 1;
            e.2 = a.value;
            if all.len() < limit {
                all.push(Traced { ms: to_ms(a.cycle), pc: a.pc, addr: a.addr, size: a.size, value: a.value, write });
            }
        }
    };
    for (at, f) in
        sends.iter().map(|s| (start + (s.0 * hz / 1000.0) as u64, &s.1)).chain(std::iter::once((end, &Frame { bus: 0, id: u32::MAX, data: Vec::new() })))
    {
        let at = at.min(end);
        while stop.is_none() && t.cycle() < at {
            let n = (at - t.cycle()).min((hz / 100.0) as u64);
            stop = t.run(n);
            collect(t);
            let _ = t.take_frames();
        }
        if stop.is_some() || f.id == u32::MAX {
            break;
        }
        t.send(f);
    }
    collect(t);
    Trace { ms: to_ms(t.cycle()), stop, accesses: all, total, by_code: by.into_iter().map(|((pc, w), (n, a, b))| (pc, w, n, a, b)).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use patina_core::CanFrame;

    fn sent(id: u32, constant: &[Option<u8>]) -> Sent {
        Sent { bus: 1, id, count: 10, first_ms: 0.0, period_ms: 10.0, last: constant.iter().map(|b| b.unwrap_or(0)).collect(), constant: constant.to_vec() }
    }

    #[test]
    fn constant_bytes_drop_what_changes() {
        let c = constant_bytes([&[1u8, 2, 3][..], &[1, 5, 3], &[1, 2]].into_iter());
        assert_eq!(c, [Some(1), None, None]);
        assert_eq!(byte_pattern(&c), "01 .. ..");
    }

    #[test]
    fn a_run_against_a_capture() {
        let capture: Vec<(f64, CanFrame)> = (0..5)
            .flat_map(|k| {
                let t = f64::from(k) * 0.01;
                [(t, CanFrame::new(0x160, &[0x4F, k as u8, 0])), (t + 0.001, CanFrame::new(0x174, &[0xAA]))]
            })
            .collect();
        let run = [sent(0x160, &[Some(0x4F), Some(7), Some(0)]), sent(0x22B, &[Some(2)])];
        let r = against_capture(&run, &capture);
        assert_eq!(r.capture_frames, 10);
        assert_eq!(r.compared.len(), 1);
        let a = &r.compared[0];
        assert_eq!((a.capture_period_ms, a.capture_len), (10.0, 3));
        assert_eq!((a.bytes.as_str(), a.capture_bytes.as_str()), ("4F 07 00", "4F .. 00"));
        assert_eq!(a.differ, [1]);
        assert_eq!(r.not_in_capture, [(1, 0x22B)]);
        assert_eq!(r.capture_only, [(0x174, 10.0)]);
    }
}
