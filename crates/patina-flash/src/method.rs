//! Reading and reprogramming a controller over its bus: the core runs the steps, a vendor crate
//! supplies them.
//!
//! A [`Method`] (registered by a vendor crate under the name a controller definition's
//! `[flash] method` gives) knows how to talk to one family's controllers: read memory, enter
//! its reprogramming mode, erase, write a block, have it verify, finish. [`read_controller`]
//! and [`flash_controller`] run those steps in order and enforce, between them, what no method
//! can skip:
//!
//! - the image is the one that was shown: its SHA-256 matches the hash the caller confirmed;
//! - it is the software the method applies to, of the right size, and every sum the
//!   controller checks holds;
//! - a backup is read from the controller, checked (its software, its sums) and handed to the
//!   caller to keep before anything is erased; the caller must say it is stored;
//! - everything outside the span the method writes is already what the controller holds
//!   (nothing the method cannot write is expected to change);
//! - the method's own preconditions on what the controller holds (`Method::check`);
//! - after writing, the controller is read back: the written span must be the image, the rest
//!   what it held, apart from the spans its own reprogramming code keeps.
//!
//! [`recover_controller`] finishes a write that stopped after the erase: the controller runs
//! only its loader and cannot be read, so the backup kept by the failed write stands for what
//! it held. It is refused while the controller still answers reads (write it normally), the
//! same checks are made against that backup, and the read-back afterwards must agree with it
//! outside the written and kept spans — proof that it was this controller's.

use std::collections::BTreeMap;
use std::time::Duration;

use patina_cal::sha256_hex;
use patina_defs::{ControllerDef, FlashDef};
use patina_transport::CanChannel;

/// What a method needs besides the channel: the definition's `[flash]`, and the image that
/// the controller holds (the backup), for methods that need facts from it (a key, a code).
pub struct Target<'a> {
    pub flash: &'a FlashDef,
    /// What the controller held before (once read).
    pub backup: Option<&'a [u8]>,
}

/// Where a run is, for a progress display.
#[derive(Debug, Clone, PartialEq)]
pub enum Progress {
    /// Reading: bytes done of total.
    Reading { done: u64, total: u64 },
    /// A step that has no counts (unlock, erase, verify, finish), and what it is doing.
    Step(String),
    /// Writing: bytes done of total.
    Writing { done: u64, total: u64 },
    /// Reading back what was written: bytes done of total.
    Checking { done: u64, total: u64 },
}

/// One controller family's steps. Every step talks to the controller over `ch` and says what
/// went wrong in words a person can act on.
pub trait Method: Send + Sync {
    /// The name a definition gives (`nissan-ncs-can`).
    fn id(&self) -> &'static str;
    /// Whether a definition's `[flash.params]` are what this method reads: every key known,
    /// every value usable. Checked with the definitions, before any controller is near.
    fn check_params(&self, params: &toml::Table) -> Result<(), String> {
        let _ = params;
        Ok(())
    }
    /// `flash` with the method talking to another module, by its diagnostic CAN ids (tester →
    /// module, module → tester): for trying the read on a controller beside the one defined.
    /// Only ever read with: what else `flash` says is still the defined controller's.
    fn aimed_at(&self, flash: &FlashDef, request: u32, response: u32) -> Result<FlashDef, String> {
        let _ = (flash, request, response);
        Err(format!("{} cannot be aimed at another module", self.id()))
    }
    /// Read `len` bytes from address `addr` of the running controller (entering whatever mode
    /// reading needs). `progress` gets the bytes read so far.
    fn read(&self, ch: &mut dyn CanChannel, t: &Target, addr: u64, len: u64, progress: &mut dyn FnMut(u64)) -> Result<Vec<u8>, String>;
    /// Whether the method can write `image` over `backup` (what the controller holds): its
    /// own preconditions, such as a security key it knows. Nothing is sent.
    fn check(&self, t: &Target, backup: &[u8], image: &[u8]) -> Result<(), String>;
    /// Enter reprogramming: session, security. After this the controller runs its loader.
    fn unlock(&self, ch: &mut dyn CanChannel, t: &Target, backup: &[u8]) -> Result<(), String>;
    /// Erase what [`FlashDef::writes`] covers.
    fn erase(&self, ch: &mut dyn CanChannel, t: &Target) -> Result<(), String>;
    /// Write one block at `addr` (inside the write span; blocks come in address order).
    fn write(&self, ch: &mut dyn CanChannel, t: &Target, addr: u64, data: &[u8]) -> Result<(), String>;
    /// The block size [`Method::write`] takes.
    fn block(&self, t: &Target) -> usize;
    /// Have the controller check what was written, as it does.
    fn verify(&self, ch: &mut dyn CanChannel, t: &Target) -> Result<(), String>;
    /// Make the new software start, and restart the controller into it.
    fn finish(&self, ch: &mut dyn CanChannel, t: &Target, backup: &[u8]) -> Result<(), String>;
    /// How long the controller takes to restart into its software, before it can be read.
    fn restart_time(&self) -> Duration {
        Duration::from_secs(2)
    }
}

/// The methods a program was built with, by name.
#[derive(Default)]
pub struct Methods {
    list: BTreeMap<&'static str, Box<dyn Method>>,
}

impl Methods {
    pub fn register(&mut self, m: Box<dyn Method>) {
        self.list.insert(m.id(), m);
    }

    pub fn get(&self, id: &str) -> Option<&dyn Method> {
        self.list.get(id).map(|b| b.as_ref())
    }

    pub fn ids(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.list.keys().copied()
    }
}

/// The controllers among `candidates` whose `[flash]` method is in `methods`, with that method.
pub fn flashable<'a>(methods: &'a Methods, candidates: impl IntoIterator<Item = &'a ControllerDef>) -> Vec<(&'a ControllerDef, &'a FlashDef, &'a dyn Method)> {
    candidates
        .into_iter()
        .filter_map(|c| {
            let f = c.flash.as_ref()?;
            Some((c, f, methods.get(&f.method)?))
        })
        .collect()
}

/// The controllers whose `[flash]` applies to `image` (its size and software), with a method
/// in `methods`. Nothing is sent.
pub fn for_image<'a>(
    methods: &'a Methods,
    candidates: impl IntoIterator<Item = &'a ControllerDef>,
    image: &[u8],
) -> Vec<(&'a ControllerDef, &'a FlashDef, &'a dyn Method)> {
    flashable(methods, candidates).into_iter().filter(|(_, f, _)| f.fits(image)).collect()
}

/// Which of `candidates` is the controller on `ch`: the first whose method reads back, from the
/// controller, the bytes its `[flash] match` names (its software). Each try sends the method's
/// read requests; nothing is erased or written.
pub fn identify<'a>(
    methods: &'a Methods,
    candidates: impl IntoIterator<Item = &'a ControllerDef>,
    ch: &mut dyn CanChannel,
) -> Option<(&'a ControllerDef, &'a FlashDef, &'a dyn Method)> {
    flashable(methods, candidates).into_iter().find(|(_, f, m)| {
        let t = Target { flash: f, backup: None };
        f.matches.iter().all(|(at, b)| m.read(ch, &t, *at, b.len() as u64, &mut |_| {}).is_ok_and(|r| r == *b))
    })
}

impl Progress {
    /// In words, for a status line: "writing 0x8200 of 0xf7e00 bytes".
    pub fn describe(&self) -> String {
        match self {
            Progress::Reading { done, total } => format!("reading {done} of {total} bytes"),
            Progress::Step(s) => s.clone(),
            Progress::Writing { done, total } => format!("writing {done} of {total} bytes"),
            Progress::Checking { done, total } => format!("reading back {done} of {total} bytes"),
        }
    }

    /// How far the counted part has got, 0 to 1; `None` for a step.
    pub fn fraction(&self) -> Option<f32> {
        match self {
            Progress::Reading { done, total } | Progress::Writing { done, total } | Progress::Checking { done, total } => {
                Some(if *total == 0 { 1.0 } else { (*done as f64 / *total as f64) as f32 })
            }
            Progress::Step(_) => None,
        }
    }
}

/// Let `time` pass listening on `ch`, dropping what arrives: a wait between polls, or for a
/// controller to restart. Waiting on the channel rather than sleeping keeps a simulated
/// controller (whose time passes only while it is listened to) in step; `time` is on the
/// channel's clock.
pub fn listen(ch: &mut dyn CanChannel, time: Duration) {
    let end = ch.now() + time;
    loop {
        let left = end.saturating_duration_since(ch.now());
        if left.is_zero() || ch.recv(left).is_err() {
            return;
        }
    }
}

/// Why an image cannot go to this controller as it is: size, software, sums. Empty: it can.
pub fn image_problems(flash: &FlashDef, image: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    if image.len() as u64 != flash.size {
        out.push(format!("the image is {} bytes, the controller's is {}", image.len(), flash.size));
        return out;
    }
    if !flash.fits(image) {
        out.push("the image is not the software the flash method was worked out on".into());
    }
    let reg = patina_cal::Registry::default();
    let map = sums_map(flash);
    match reg.bad_checksums(&map, image) {
        Ok(bad) => out.extend(bad.into_iter().map(|b| format!("checksum {b} does not hold: the controller would refuse it"))),
        Err(e) => out.push(e),
    }
    out
}

fn sums_map(flash: &FlashDef) -> patina_defs::CalibrationMap {
    flash.map()
}

/// `flash` with `params` over its own `[flash.params]`, checked as a definition's are: for trying
/// a setting on a controller that has no definition yet. Only ever to read with.
pub fn with_params(method: &dyn Method, flash: &FlashDef, params: &toml::Table) -> Result<FlashDef, String> {
    let mut f = flash.clone();
    f.params.extend(params.clone());
    method.check_params(&f.params)?;
    Ok(f)
}

/// The most [`read_memory`] reads at once: it is for a look, not for an image.
pub const READ_MEMORY_MAX: u64 = 0x1000;

/// Read `len` bytes at `addr` the way `flash`'s controller is read, whatever controller is on
/// `ch`: nothing about its software is assumed or checked. For finding out whether a controller
/// Patina does not know yet is read as one it does. Erases and writes nothing, but moves the
/// controller into the sessions the method's reading needs.
pub fn read_memory(method: &dyn Method, flash: &FlashDef, ch: &mut dyn CanChannel, addr: u64, len: u64) -> Result<Vec<u8>, String> {
    if len == 0 || len > READ_MEMORY_MAX {
        return Err(format!("{len} bytes: from 1 to {READ_MEMORY_MAX} at a time"));
    }
    if addr.checked_add(len).is_none_or(|end| end > 1 << 32) {
        return Err(format!("{addr:#x} + {len} is past the end of 32-bit memory"));
    }
    let bytes = method.read(ch, &Target { flash, backup: None }, addr, len, &mut |_| {})?;
    if bytes.len() as u64 != len {
        return Err(format!("the read gave {} bytes, not {len}", bytes.len()));
    }
    Ok(bytes)
}

/// How many bytes at a piece's end [`read_range`] reads again, and at each end of what it resumes.
const CHECKED: u64 = 64;

/// Read `len` bytes from `addr` in pieces, as [`read_memory`] reads, handing each to `keep` in
/// order: a long read of a controller Patina does not know, which can stop and go on later.
/// `have` is what an earlier read of the same range kept; both its ends must still be what the
/// controller holds. A piece is kept only when its last bytes, asked for again, agree: an answer
/// need not say which address it is for, so one that came late would otherwise shift the rest
/// unseen. A piece that fails is tried again twice.
#[allow(clippy::too_many_arguments)]
pub fn read_range(
    method: &dyn Method,
    flash: &FlashDef,
    ch: &mut dyn CanChannel,
    addr: u64,
    len: u64,
    have: &[u8],
    keep: &mut dyn FnMut(&[u8]) -> Result<(), String>,
    progress: &mut dyn FnMut(Progress),
) -> Result<(), String> {
    let mut done = have.len() as u64;
    if done > len {
        return Err(format!("{done} bytes were kept already, more than the {len} asked for"));
    }
    if addr.checked_add(len).is_none_or(|end| end > 1 << 32) {
        return Err(format!("{addr:#x} + {len} is past the end of 32-bit memory"));
    }
    if done > 0 {
        let n = done.min(CHECKED);
        for at in [0, done - n] {
            if read_memory(method, flash, ch, addr + at, n)? != have[at as usize..(at + n) as usize] {
                return Err(format!("what was kept is not what the controller holds at {:#x}: another controller, or another address", addr + at));
            }
        }
    }
    while done < len {
        let (at, n) = (addr + done, (len - done).min(READ_MEMORY_MAX));
        let mut tries = 0;
        let piece = loop {
            tries += 1;
            let end = n.min(CHECKED);
            let r = read_memory(method, flash, ch, at, n).and_then(|p| {
                let again = read_memory(method, flash, ch, at + n - end, end)?;
                if p[(n - end) as usize..] == again { Ok(p) } else { Err(format!("{:#x} read differently the second time", at + n - end)) }
            });
            match r {
                Ok(p) => break p,
                Err(e) if tries == 3 => return Err(format!("stopped at {at:#x}, {done} of {len} bytes kept: {e}")),
                Err(_) => listen(ch, Duration::from_secs(1)),
            }
        };
        keep(&piece)?;
        done += n;
        progress(Progress::Reading { done, total: len });
    }
    Ok(())
}

/// Read the controller's whole image, and check it is whole: its software and its sums.
pub fn read_controller(method: &dyn Method, flash: &FlashDef, ch: &mut dyn CanChannel, progress: &mut dyn FnMut(Progress)) -> Result<Vec<u8>, String> {
    let t = Target { flash, backup: None };
    let total = flash.size;
    let image = method.read(ch, &t, 0, total, &mut |done| progress(Progress::Reading { done, total }))?;
    if image.len() as u64 != total {
        return Err(format!("the read gave {} bytes, not {total}", image.len()));
    }
    let problems = image_problems(flash, &image);
    if !problems.is_empty() {
        return Err(format!("the image read from the controller is not whole or not the expected software: {}", problems.join("; ")));
    }
    Ok(image)
}

/// Why a write or a recovery stopped, and whether the controller was changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlashError {
    /// Refused or stopped before the controller entered reprogramming: it holds what it held.
    Untouched(String),
    /// Stopped once reprogramming began: the controller may hold neither image (recover it
    /// with the backup).
    Changed(String),
}

impl FlashError {
    /// Whether the controller was changed (reprogramming began).
    pub fn changed(&self) -> bool {
        matches!(self, FlashError::Changed(_))
    }

    /// What happened, in words.
    pub fn message(&self) -> &str {
        match self {
            FlashError::Untouched(m) | FlashError::Changed(m) => m,
        }
    }
}

impl std::fmt::Display for FlashError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for FlashError {}

impl From<FlashError> for String {
    fn from(e: FlashError) -> String {
        e.message().to_string()
    }
}

/// What a flash did.
#[derive(Debug, Clone)]
pub struct Flashed {
    /// The image's SHA-256.
    pub sha256: String,
    /// The backup read before writing, and its SHA-256.
    pub backup_sha256: String,
    /// Bytes written.
    pub written: u64,
    /// What the controller holds afterwards (read back), and its SHA-256.
    pub after: Vec<u8>,
    pub after_sha256: String,
    /// Bytes that differ from the image afterwards, all inside the kept spans.
    pub kept_differences: u64,
}

/// Write `image` to the controller on `ch`. `confirmed` is the SHA-256 the person was shown and
/// agreed to; anything else is refused before a byte is sent. `keep_backup` must store the
/// backup read from the controller (and say where) before anything is erased.
pub fn flash_controller(
    method: &dyn Method,
    flash: &FlashDef,
    ch: &mut dyn CanChannel,
    image: &[u8],
    confirmed: &str,
    keep_backup: &mut dyn FnMut(&[u8]) -> Result<String, String>,
    progress: &mut dyn FnMut(Progress),
) -> Result<Flashed, FlashError> {
    let sha = sha256_hex(image);
    if !confirmed.eq_ignore_ascii_case(&sha) {
        return Err(FlashError::Untouched(format!("the image's SHA-256 is {sha}, not the {confirmed} that was confirmed: nothing sent")));
    }
    let problems = image_problems(flash, image);
    if !problems.is_empty() {
        return Err(FlashError::Untouched(format!("refused, nothing sent: {}", problems.join("; "))));
    }
    let t = Target { flash, backup: None };
    if method.block(&t) == 0 || !(flash.writes.1 - flash.writes.0).is_multiple_of(method.block(&t) as u64) {
        return Err(FlashError::Untouched(format!("the method's block size {} does not divide the write span", method.block(&t))));
    }

    // The backup, before anything is changed.
    let backup = read_controller(method, flash, ch, progress).map_err(|e| FlashError::Untouched(format!("nothing written: reading the backup: {e}")))?;
    let backup_sha256 = sha256_hex(&backup);
    let differ: Vec<u64> =
        (0..flash.size).filter(|&a| !(flash.writes.0..flash.writes.1).contains(&a) && !flash.is_kept(a) && backup[a as usize] != image[a as usize]).collect();
    if let Some(&a) = differ.first() {
        return Err(FlashError::Untouched(format!(
            "refused, nothing written: the image differs from what the controller holds outside the span the method writes ({} bytes, the first at {a:#x}); it was built for another controller",
            differ.len()
        )));
    }
    let t = Target { flash, backup: Some(&backup) };
    method.check(&t, &backup, image).map_err(|e| FlashError::Untouched(format!("refused, nothing written: {e}")))?;
    let kept = keep_backup(&backup).map_err(|e| FlashError::Untouched(format!("refused, nothing written: the backup could not be stored ({e})")))?;
    progress(Progress::Step(format!("backup {backup_sha256} kept: {kept}")));
    program(method, flash, ch, image, &backup, progress).map_err(FlashError::Changed)
}

/// Finish a write that stopped after the erase: the controller on `ch` runs only its
/// reprogramming code (its loader) and does not answer reads, so `backup` — the image the
/// failed write read from it and kept — stands for what it held. Refused, with nothing sent but
/// a read, while the controller still answers reads (use [`flash_controller`]). The same checks
/// as a write, against `backup`: the confirmed SHA-256, the image's software and sums, the
/// backup's, nothing outside the write span differing, the method's own preconditions. After
/// writing, the controller is read back; outside the written and kept spans it must hold the
/// backup, which shows the backup was this controller's.
pub fn recover_controller(
    method: &dyn Method,
    flash: &FlashDef,
    ch: &mut dyn CanChannel,
    image: &[u8],
    confirmed: &str,
    backup: &[u8],
    progress: &mut dyn FnMut(Progress),
) -> Result<Flashed, FlashError> {
    let sha = sha256_hex(image);
    if !confirmed.eq_ignore_ascii_case(&sha) {
        return Err(FlashError::Untouched(format!("the image's SHA-256 is {sha}, not the {confirmed} that was confirmed: nothing sent")));
    }
    let problems = image_problems(flash, image);
    if !problems.is_empty() {
        return Err(FlashError::Untouched(format!("refused, nothing sent: {}", problems.join("; "))));
    }
    if backup.len() as u64 != flash.size {
        return Err(FlashError::Untouched(format!("refused, nothing sent: the backup is {} bytes, the controller {}", backup.len(), flash.size)));
    }
    if let Some((at, b)) = flash.matches.iter().find(|(at, b)| backup.get(*at as usize..*at as usize + b.len()) != Some(b.as_slice())) {
        return Err(FlashError::Untouched(format!(
            "refused, nothing sent: the backup is not this software (at {at:#x} it lacks {:?})",
            String::from_utf8_lossy(b)
        )));
    }
    let t = Target { flash, backup: None };
    if method.block(&t) == 0 || !(flash.writes.1 - flash.writes.0).is_multiple_of(method.block(&t) as u64) {
        return Err(FlashError::Untouched(format!("the method's block size {} does not divide the write span", method.block(&t))));
    }
    // A controller that still answers reads is not left in its loader: write it normally,
    // which reads a fresh backup.
    if let Some((at, b)) = flash.matches.first()
        && method.read(ch, &t, *at, b.len() as u64, &mut |_| {}).is_ok()
    {
        return Err(FlashError::Untouched(
            "refused, nothing written: the controller answers reads, so it is not left in its loader; write it normally (a fresh backup is read)".into(),
        ));
    }
    let differ =
        (0..flash.size).filter(|&a| !(flash.writes.0..flash.writes.1).contains(&a) && !flash.is_kept(a) && backup[a as usize] != image[a as usize]).count();
    if differ > 0 {
        return Err(FlashError::Untouched(format!(
            "refused, nothing written: the image differs from the backup outside the span the method writes ({differ} bytes); it was built for another controller"
        )));
    }
    let t = Target { flash, backup: Some(backup) };
    method.check(&t, backup, image).map_err(|e| FlashError::Untouched(format!("refused, nothing written: {e}")))?;
    progress(Progress::Step(format!("recovering: the controller is not read; the backup {} stands for what it held", sha256_hex(backup))));
    program(method, flash, ch, image, backup, progress).map_err(FlashError::Changed)
}

/// From the unlock on: erase, write, have it verify, start the new software, read back and
/// compare (the written span the image, the rest `backup` but for the kept spans).
fn program(
    method: &dyn Method,
    flash: &FlashDef,
    ch: &mut dyn CanChannel,
    image: &[u8],
    backup: &[u8],
    progress: &mut dyn FnMut(Progress),
) -> Result<Flashed, String> {
    let sha = sha256_hex(image);
    let backup_sha256 = sha256_hex(backup);
    let t = Target { flash, backup: Some(backup) };
    // From here the controller is changed.
    progress(Progress::Step("entering reprogramming".into()));
    method.unlock(ch, &t, backup)?;
    progress(Progress::Step("erasing".into()));
    method.erase(ch, &t)?;
    progress(Progress::Step("erased; writing".into()));
    let (lo, hi) = flash.writes;
    let block = method.block(&t) as u64;
    let mut a = lo;
    while a < hi {
        method.write(ch, &t, a, &image[a as usize..(a + block) as usize]).map_err(|e| format!("writing {a:#x}: {e}"))?;
        a += block;
        progress(Progress::Writing { done: a - lo, total: hi - lo });
    }
    progress(Progress::Step("the controller checks what was written".into()));
    method.verify(ch, &t)?;
    progress(Progress::Step("starting the new software".into()));
    method.finish(ch, &t, backup)?;
    listen(ch, method.restart_time());

    // Read back: the written span is the image, the rest as it was but for the kept spans.
    let total = flash.size;
    let after = method.read(ch, &t, 0, total, &mut |done| progress(Progress::Checking { done, total }))?;
    if after.len() != image.len() {
        return Err(format!("reading back gave {} bytes", after.len()));
    }
    let mut kept_differences = 0;
    for i in 0..image.len() {
        if after[i] == image[i] {
            continue;
        }
        let a = i as u64;
        if flash.is_kept(a) {
            kept_differences += 1;
        } else {
            let other = if (lo..hi).contains(&a) { "written" } else { "left alone" };
            return Err(format!("read back, {a:#x} ({other}) holds {:02x}, the image {:02x}: the controller does not hold the image", after[i], image[i]));
        }
    }
    Ok(Flashed { sha256: sha, backup_sha256, written: hi - lo, after_sha256: sha256_hex(&after), after, kept_differences })
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use patina_defs::{Kind, Library};
    use patina_transport::{CanConfig, loopback::LoopbackBus};

    use super::*;

    /// A controller in memory: a 4 KB flash whose first 0x400 bytes (its loader) the method
    /// cannot write, a sum16 at 0x400 over the rest, a record the loader keeps at 0x100.
    const DEF: &str = r#"
name = "Test controller"
kind = "ecm"
[flash]
method = "fake"
size = 0x1000
match = [{ at = 0x10, text = "SOFT" }]
writes = [0x400, 0x1000]
kept = [[0x100, 0x140]]
evidence = "I"
[[flash.checksum]]
algorithm = "sum16"
range = [0x400, 0x1000]
at = 0x400
"#;

    fn flash_def() -> FlashDef {
        let mut lib = Library::default();
        lib.add(Kind::Controller, "test", DEF).unwrap();
        lib.controller("test").unwrap().flash.clone().unwrap()
    }

    fn image(fill: u8) -> Vec<u8> {
        let mut v = vec![fill; 0x1000];
        v[..0x400].fill(0x11);
        v[0x10..0x14].copy_from_slice(b"SOFT");
        let reg = patina_cal::Registry::default();
        reg.fix_checksums(&sums_map(&flash_def()), &mut v).unwrap();
        v
    }

    /// The fake method: what it holds, what it was asked to do, and faults to show.
    struct Fake {
        flash: Mutex<Vec<u8>>,
        log: Mutex<Vec<String>>,
        /// A byte it writes wrong (address), to show the read-back catching it.
        corrupt: Option<u64>,
        /// Reads it answers before it stops answering.
        answers: Mutex<u32>,
        /// Long reads it answers one byte late, as a shifted answer would be.
        shifted: Mutex<u32>,
    }

    impl Fake {
        fn new(holds: Vec<u8>) -> Fake {
            Fake { flash: Mutex::new(holds), log: Mutex::new(Vec::new()), corrupt: None, answers: Mutex::new(u32::MAX), shifted: Mutex::new(0) }
        }
        fn log(&self) -> Vec<String> {
            self.log.lock().unwrap().clone()
        }
    }

    impl Method for Fake {
        fn id(&self) -> &'static str {
            "fake"
        }
        fn read(&self, _: &mut dyn CanChannel, t: &Target, addr: u64, len: u64, progress: &mut dyn FnMut(u64)) -> Result<Vec<u8>, String> {
            let f = self.flash.lock().unwrap();
            // With its program erased it runs only its loader, which does not read memory.
            if f[t.flash.writes.0 as usize..].iter().all(|&b| b == 0xff) {
                return Err("23 refused: service 23, code 11".into());
            }
            let mut left = self.answers.lock().unwrap();
            *left = left.checked_sub(1).ok_or("no answer")?;
            progress(len);
            let mut shifted = self.shifted.lock().unwrap();
            if *shifted > 0 && len > CHECKED {
                *shifted -= 1;
                return Ok(f[addr as usize + 1..(addr + len) as usize + 1].to_vec());
            }
            Ok(f[addr as usize..(addr + len) as usize].to_vec())
        }
        fn check(&self, _: &Target, _: &[u8], _: &[u8]) -> Result<(), String> {
            Ok(())
        }
        fn unlock(&self, _: &mut dyn CanChannel, _: &Target, _: &[u8]) -> Result<(), String> {
            self.log.lock().unwrap().push("unlock".into());
            Ok(())
        }
        fn erase(&self, _: &mut dyn CanChannel, t: &Target) -> Result<(), String> {
            self.log.lock().unwrap().push("erase".into());
            self.flash.lock().unwrap()[t.flash.writes.0 as usize..].fill(0xff);
            Ok(())
        }
        fn write(&self, _: &mut dyn CanChannel, _: &Target, addr: u64, data: &[u8]) -> Result<(), String> {
            let mut f = self.flash.lock().unwrap();
            f[addr as usize..addr as usize + data.len()].copy_from_slice(data);
            if let Some(c) = self.corrupt.filter(|c| (addr..addr + data.len() as u64).contains(c)) {
                f[c as usize] ^= 1;
            }
            Ok(())
        }
        fn block(&self, _: &Target) -> usize {
            0x100
        }
        fn verify(&self, _: &mut dyn CanChannel, _: &Target) -> Result<(), String> {
            Ok(())
        }
        fn finish(&self, _: &mut dyn CanChannel, _: &Target, _: &[u8]) -> Result<(), String> {
            // The loader logs a record in its kept span.
            self.flash.lock().unwrap()[0x120] = 0x42;
            self.log.lock().unwrap().push("finish".into());
            Ok(())
        }
        fn restart_time(&self) -> Duration {
            Duration::ZERO
        }
    }

    fn run(fake: &Fake, img: &[u8], confirmed: &str) -> (Result<Flashed, String>, Option<Vec<u8>>) {
        let bus = LoopbackBus::new();
        let mut ch = bus.channel(CanConfig::normal(500_000));
        let mut kept = None;
        let r = flash_controller(
            fake,
            &flash_def(),
            &mut ch,
            img,
            confirmed,
            &mut |b| {
                kept = Some(b.to_vec());
                Ok("in memory".into())
            },
            &mut |_| {},
        );
        (r.map_err(String::from), kept)
    }

    #[test]
    fn a_flash_keeps_the_backup_first_and_reads_back_the_image() {
        let stock = image(0x22);
        let fake = Fake::new(stock.clone());
        let new = image(0x33);
        let (r, kept) = run(&fake, &new, &sha256_hex(&new));
        let f = r.unwrap();
        assert_eq!(kept.as_deref(), Some(stock.as_slice()), "the backup is what it held");
        assert_eq!(f.backup_sha256, sha256_hex(&stock));
        assert_eq!(fake.log(), ["unlock", "erase", "finish"]);
        assert_eq!(f.kept_differences, 1, "the record the loader logged");
        assert_eq!(&f.after[0x400..], &new[0x400..]);
    }

    #[test]
    fn nothing_is_sent_for_an_image_not_confirmed_or_not_whole() {
        let fake = Fake::new(image(0x22));
        let new = image(0x33);
        let (r, kept) = run(&fake, &new, &sha256_hex(&image(0x44)));
        assert!(r.unwrap_err().contains("not the"), "a hash other than the one confirmed");
        assert!(kept.is_none() && fake.log().is_empty());

        let mut bad = new.clone();
        bad[0x800] ^= 0xff;
        let (r, _) = run(&fake, &bad, &sha256_hex(&bad));
        assert!(r.unwrap_err().contains("checksum"), "a sum that does not hold");
        let mut other = new.clone();
        other[0x10] = b'X';
        let (r, _) = run(&fake, &other, &sha256_hex(&other));
        assert!(r.unwrap_err().contains("software"));
        assert!(fake.log().is_empty());
    }

    #[test]
    fn an_image_for_another_loader_is_refused_after_the_backup() {
        let fake = Fake::new(image(0x22));
        let mut new = image(0x33);
        new[0x200] = 0x99; // the loader area, which the method cannot write
        let (r, kept) = run(&fake, &new, &sha256_hex(&new));
        let e = r.unwrap_err();
        assert!(e.contains("outside the span") && e.contains("0x200"), "{e}");
        assert!(kept.is_none() && fake.log().is_empty(), "nothing kept, nothing changed");
    }

    #[test]
    fn a_wrong_byte_written_is_caught_reading_back() {
        let mut fake = Fake::new(image(0x22));
        fake.corrupt = Some(0x777);
        let new = image(0x33);
        let e = run(&fake, &new, &sha256_hex(&new)).0.unwrap_err();
        assert!(e.contains("0x777") && e.contains("written"), "{e}");
    }

    #[test]
    fn an_error_says_whether_the_controller_was_changed() {
        let mut fake = Fake::new(image(0x22));
        fake.corrupt = Some(0x777);
        let new = image(0x33);
        let bus = LoopbackBus::new();
        let mut ch = bus.channel(CanConfig::normal(500_000));
        let mut flash = |confirmed: &str| flash_controller(&fake, &flash_def(), &mut ch, &new, confirmed, &mut |_| Ok("kept".into()), &mut |_| {});
        assert!(!flash("0000").unwrap_err().changed(), "refused before anything was sent");
        assert!(flash(&sha256_hex(&new)).unwrap_err().changed(), "stopped reading back, after the erase");
    }

    /// A controller left in its loader by a write that stopped after the erase.
    fn erased(holds: &[u8]) -> Fake {
        let mut v = holds.to_vec();
        v[0x400..].fill(0xff);
        Fake::new(v)
    }

    fn recover(fake: &Fake, img: &[u8], backup: &[u8]) -> Result<Flashed, String> {
        let bus = LoopbackBus::new();
        let mut ch = bus.channel(CanConfig::normal(500_000));
        recover_controller(fake, &flash_def(), &mut ch, img, &sha256_hex(img), backup, &mut |_| {}).map_err(String::from)
    }

    #[test]
    fn a_controller_left_in_its_loader_is_recovered_with_the_kept_backup() {
        let stock = image(0x22);
        let fake = erased(&stock);
        let new = image(0x33);
        let f = recover(&fake, &new, &stock).unwrap();
        assert_eq!(fake.log(), ["unlock", "erase", "finish"]);
        assert_eq!(&f.after[0x400..], &new[0x400..]);
        assert_eq!(f.backup_sha256, sha256_hex(&stock));
        assert_eq!(f.kept_differences, 1);
    }

    #[test]
    fn recovery_is_refused_while_the_controller_answers_reads() {
        let stock = image(0x22);
        let fake = Fake::new(stock.clone());
        let new = image(0x33);
        let e = recover(&fake, &new, &stock).unwrap_err();
        assert!(e.contains("answers reads"), "{e}");
        assert!(fake.log().is_empty(), "nothing changed");
        // A backup of other software, or an image for another loader, before anything is sent.
        let fake = erased(&stock);
        let mut other = stock.clone();
        other[0x10] = b'X';
        assert!(recover(&fake, &new, &other).unwrap_err().contains("not this software"));
        let mut loader = stock.clone();
        loader[0x200] = 0x99;
        assert!(recover(&fake, &new, &loader).unwrap_err().contains("differs from the backup"));
        assert!(fake.log().is_empty());
    }

    #[test]
    fn a_backup_from_another_controller_is_caught_reading_back() {
        // The controller's loader area is not the backup's: only the read-back can tell.
        let stock = image(0x22);
        let mut held = stock.clone();
        held[0x200] = 0x99;
        let fake = erased(&held);
        let e = recover(&fake, &image(0x33), &stock).unwrap_err();
        assert!(e.contains("0x200") && e.contains("left alone"), "{e}");
    }

    #[test]
    fn memory_is_read_without_knowing_the_software() {
        // Another software: not identified, yet its memory can be looked at.
        let mut held = image(0x22);
        held[0x10..0x14].copy_from_slice(b"ELSE");
        let fake = Fake::new(held);
        let f = flash_def();
        let bus = LoopbackBus::new();
        let mut ch = bus.channel(CanConfig::normal(500_000));
        assert_eq!(read_memory(&fake, &f, &mut ch, 0x10, 4).unwrap(), b"ELSE");
        assert!(read_memory(&fake, &f, &mut ch, 0, 0).is_err());
        assert!(read_memory(&fake, &f, &mut ch, 0, READ_MEMORY_MAX + 1).is_err());
        assert!(read_memory(&fake, &f, &mut ch, 0xffff_fffc, 8).unwrap_err().contains("past the end"));
        assert!(fake.log().is_empty(), "nothing erased or written");
    }

    /// Three pieces' worth of memory, no two places alike.
    fn memory() -> Vec<u8> {
        (0..0x2802u32).map(|i| (i * 7 + i / 251) as u8).collect()
    }

    fn range(fake: &Fake, len: u64, have: &mut Vec<u8>) -> Result<(), String> {
        let bus = LoopbackBus::new();
        let mut ch = bus.channel(CanConfig::normal(500_000));
        let before = have.clone();
        read_range(
            fake,
            &flash_def(),
            &mut ch,
            0,
            len,
            &before,
            &mut |b| {
                have.extend_from_slice(b);
                Ok(())
            },
            &mut |_| {},
        )
    }

    #[test]
    fn a_long_read_goes_on_where_it_stopped() {
        let held = memory();
        let fake = Fake::new(held.clone());
        // The first piece and its check, then silence: three tries, what was kept stays kept.
        *fake.answers.lock().unwrap() = 2;
        let mut have = Vec::new();
        let e = range(&fake, 0x2800, &mut have).unwrap_err();
        assert!(e.contains("stopped at 0x1000, 4096 of 10240") && e.contains("no answer"), "{e}");
        assert_eq!(have, held[..0x1000]);
        *fake.answers.lock().unwrap() = u32::MAX;
        range(&fake, 0x2800, &mut have).unwrap();
        assert_eq!(have, held[..0x2800]);

        // Another controller's bytes are not added to.
        have.truncate(0x1000);
        have[0xfff] ^= 1;
        assert!(range(&fake, 0x2800, &mut have).unwrap_err().contains("another controller"));
        assert_eq!(have.len(), 0x1000);
    }

    #[test]
    fn a_shifted_piece_is_read_again_not_kept() {
        let held = memory();
        let fake = Fake::new(held.clone());
        *fake.shifted.lock().unwrap() = 1;
        let mut have = Vec::new();
        range(&fake, 0x2800, &mut have).unwrap();
        assert_eq!(have, held[..0x2800]);
        *fake.shifted.lock().unwrap() = 3;
        have.clear();
        assert!(range(&fake, 0x2800, &mut have).unwrap_err().contains("differently"));
        assert!(have.is_empty());
    }

    #[test]
    fn no_flash_without_a_stored_backup() {
        let fake = Fake::new(image(0x22));
        let new = image(0x33);
        let bus = LoopbackBus::new();
        let mut ch = bus.channel(CanConfig::normal(500_000));
        let e = flash_controller(&fake, &flash_def(), &mut ch, &new, &sha256_hex(&new), &mut |_| Err("disk full".into()), &mut |_| {}).unwrap_err();
        assert!(!e.changed() && e.message().contains("backup could not be stored"), "{e}");
        assert!(fake.log().is_empty());
    }
}
