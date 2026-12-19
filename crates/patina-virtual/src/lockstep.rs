//! The controller alone on its diagnostic wire, in lockstep with the tester: emulated time
//! passes only while the tester waits for an answer, and a timeout is emulated time. What a
//! long, exact exchange needs (reading or reprogramming a whole image): it is deterministic,
//! never late because the computer was busy, and as fast as the emulator runs. The channel's
//! clock ([`CanChannel::now`]) is the board's, so a wait made of several receives covers the
//! same emulated time however fast the computer is. The board has
//! its key on and its engine stopped, as a controller is reprogrammed; no other controller is
//! on its bus. A watchdog reset (a loader starting new software) restarts it from reset with
//! its RAM and flash as they are, as the chip does.
//!
//! The emulator is not `Send`: it lives on a thread of its own, which runs only when asked.

use std::any::Any;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use patina_core::CanFrame;
use patina_re::{
    Image,
    rig::{EcuState, Rig},
    sh::emu::Access,
    sh::sh7058::board::{CPU_HZ, Sim, cycles},
    sh::sh7058::chip::CanFrame as ChipFrame,
};
use patina_transport::{CanChannel, CanConfig, ChannelInfo, Network, Received, Result, TransportError};

type Inspect = Box<dyn FnOnce(&mut Sim) -> String + Send>;
type With = Box<dyn FnOnce(&mut Sim) -> Box<dyn Any + Send> + Send>;
/// Frames sent: (the cycle, on the board's clock; identifier; data).
type Sent = Vec<(u64, u16, Vec<u8>)>;

enum Req {
    Frame(u16, Vec<u8>),
    /// Run this many cycles, or (true) until the controller sends on its diagnostic wire.
    Run(u64, bool),
    Inspect(Inspect),
    With(With),
    TakeWatched,
}

enum Rep {
    /// Frames with the emulated cycle they were sent at, and the board's clock after the run
    /// (cycles since it was first started).
    Frames(Sent, u64),
    Text(String),
    Value(Box<dyn Any + Send>),
    Watched(Vec<Access>, Vec<Access>),
    Failed(String),
}

/// A controller in lockstep with the tester, seen as a CAN channel.
pub struct Lockstep {
    info: ChannelInfo,
    config: CanConfig,
    tx: Sender<Req>,
    rx: Receiver<Rep>,
    inbox: std::collections::VecDeque<(u64, u16, Vec<u8>)>,
    /// The host's time when the board started: its cycle 0 on the channel's clock.
    epoch: Instant,
    /// The board's clock, cycles since it was first started.
    clock: u64,
}

/// `n` cycles as a duration.
fn duration(n: u64) -> Duration {
    Duration::from_nanos((u128::from(n) * 1_000_000_000 / u128::from(CPU_HZ)) as u64)
}

/// A duration in whole cycles, rounded up: a wait shorter than a cycle still runs one.
fn cycles_in(d: Duration) -> u64 {
    (d.as_nanos() * u128::from(CPU_HZ)).div_ceil(1_000_000_000) as u64
}

struct Board {
    rig: Rig,
    sim: Sim,
    k: usize,
    resets: usize,
    /// Cycles run before the last reset.
    before: u64,
    /// Watched writes and reads from before the last reset, their cycles on the board's clock.
    kept: (Vec<Access>, Vec<Access>),
}

impl Board {
    fn clock(&self) -> u64 {
        self.before + self.sim.machine.cycle
    }

    /// The watched writes and reads so far, taken out, their cycles on the board's clock.
    fn take_watched(&mut self) -> (Vec<Access>, Vec<Access>) {
        let m = &mut self.sim.machine;
        let shift = |v: Vec<Access>, before: u64| v.into_iter().map(move |a| Access { cycle: a.cycle + before, ..a });
        let (mut w, mut r) = std::mem::take(&mut self.kept);
        w.extend(shift(std::mem::take(&mut m.watched), self.before));
        r.extend(shift(std::mem::take(&mut m.watched_reads), self.before));
        (w, r)
    }

    fn run(&mut self, n: u64, until_frame: bool) -> std::result::Result<Sent, String> {
        let end = self.clock() + n;
        let step = cycles(0.02);
        let mut out = Vec::new();
        while self.clock() < end && (!until_frame || out.is_empty()) {
            if let Some(s) = self.sim.run(step.min(end - self.clock())) {
                return Err(format!("the CPU stopped: {s:?} at {:#x}", self.sim.machine.pc));
            }
            let n = self.sim.chip.borrow().can.len();
            for j in 0..n {
                let sent = self.sim.take_sent(j);
                if j == self.k {
                    out.extend(sent.into_iter().map(|f| (self.before + f.cycle, f.id, f.data)));
                }
            }
            if self.sim.reset_due() {
                // The chip resets: from the vector table, RAM and flash as they are.
                let image = self.sim.machine.image().clone();
                let state = EcuState { flash: None, ..EcuState::of(&self.sim) };
                // What the user watches stays watched, and what was seen is kept.
                let watch = std::mem::take(&mut self.sim.machine.watch);
                let watch_reads = self.sim.machine.watch_reads;
                let (w, r) = self.take_watched();
                self.kept = (w, r);
                self.before += self.sim.machine.cycle;
                self.sim = self.rig.start(&image, &state)?;
                self.sim.machine.watch = watch;
                self.sim.machine.watch_reads = watch_reads;
                self.resets += 1;
            }
        }
        Ok(out)
    }
}

impl Lockstep {
    /// Boot `image` on the rig its software signature names (`defs/`).
    pub fn start(image: Vec<u8>, label: impl Into<String>, config: CanConfig) -> std::result::Result<Lockstep, String> {
        let lib = patina_defs::Library::load_default().map_err(|e| e.to_string())?;
        let rig = patina_re::rig::for_image(&lib, &image)?;
        Self::on_rig(image, rig, label, config)
    }

    pub fn on_rig(image: Vec<u8>, rig: Rig, label: impl Into<String>, config: CanConfig) -> std::result::Result<Lockstep, String> {
        if rig.cpu != patina_re::rig::Chip::Sh7058 {
            return Err(format!("{} runs on an {}: lockstep runs SH7058 boards", rig.controller_name, rig.cpu));
        }
        let (tx, req_rx) = channel::<Req>();
        let (rep_tx, rx) = channel::<Rep>();
        let (ready_tx, ready_rx) = channel::<std::result::Result<(), String>>();
        std::thread::Builder::new()
            .name("lockstep".into())
            .spawn(move || {
                let sim = match rig.start(&Image::new(image), &EcuState::default()) {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                let k = rig.diagnostic_can;
                let mut b = Board { rig, sim, k, resets: 0, before: 0, kept: Default::default() };
                let _ = ready_tx.send(Ok(()));
                while let Ok(r) = req_rx.recv() {
                    let rep = match r {
                        Req::Frame(id, data) => {
                            let now = b.sim.machine.cycle;
                            b.sim.chip.borrow_mut().receive(b.k, ChipFrame { cycle: now, id, data });
                            continue;
                        }
                        Req::Run(n, until) => {
                            match b.run(n, until) {
                                Ok(f) => Rep::Frames(f, b.clock()),
                                Err(e) => Rep::Failed(e),
                            }
                        }
                        Req::Inspect(f) => Rep::Text(format!("{} (resets {})", f(&mut b.sim), b.resets)),
                        Req::With(f) => Rep::Value(f(&mut b.sim)),
                        Req::TakeWatched => {
                            let (w, r) = b.take_watched();
                            Rep::Watched(w, r)
                        }
                    };
                    if rep_tx.send(rep).is_err() {
                        return;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        ready_rx.recv().map_err(|e| e.to_string())??;
        Ok(Lockstep {
            info: ChannelInfo {
                adapter: "lockstep",
                port: label.into(),
                network: Network::HsCan,
                settings: patina_transport::can::describe(&config),
                firmware: Some("Patina virtual controller, in lockstep".into()),
            },
            config,
            tx,
            rx,
            inbox: Default::default(),
            epoch: Instant::now(),
            clock: 0,
        })
    }

    /// Let `ms` of emulated time pass (the controller boots, say), keeping what it sends.
    pub fn idle(&mut self, ms: f64) -> Result<()> {
        self.run_for(ms, false).map(|_| ())
    }

    /// Run `ms` of emulated time, or with `until_frame` until the controller sends on its
    /// diagnostic wire; what it sends is kept for [`Lockstep::take_frames`] / `recv`. The
    /// emulated time that passed, ms.
    pub fn run_for(&mut self, ms: f64, until_frame: bool) -> Result<f64> {
        let ran = self.run(cycles(ms), until_frame)?;
        Ok(ran as f64 * 1000.0 / CPU_HZ as f64)
    }

    /// The frames sent and not yet received, taken out: (emulated ms since the board was
    /// first started, identifier, data).
    pub fn take_frames(&mut self) -> Vec<(f64, u16, Vec<u8>)> {
        self.inbox.drain(..).map(|(c, id, d)| (c as f64 * 1000.0 / CPU_HZ as f64, id, d)).collect()
    }

    /// Run `n` cycles (or until a frame), keeping what is sent; the cycles that ran.
    fn run(&mut self, n: u64, until_frame: bool) -> Result<u64> {
        self.tx.send(Req::Run(n, until_frame)).map_err(|_| TransportError::Closed)?;
        match self.rx.recv().map_err(|_| TransportError::Closed)? {
            Rep::Frames(f, clock) => {
                self.inbox.extend(f);
                let ran = clock - self.clock;
                self.clock = clock;
                Ok(ran)
            }
            Rep::Failed(e) => Err(TransportError::Protocol(e)),
            _ => Err(TransportError::Protocol("out of step".into())),
        }
    }

    /// Run `f` on the emulator's thread and return what it gives: read or set anything in the
    /// board (memory, watches, holds, pins) between exchanges. Emulated time does not pass.
    pub fn with<R: Send + 'static>(&mut self, f: impl FnOnce(&mut Sim) -> R + Send + 'static) -> Result<R> {
        self.tx.send(Req::With(Box::new(move |s| Box::new(f(s)) as Box<dyn Any + Send>))).map_err(|_| TransportError::Closed)?;
        match self.rx.recv().map_err(|_| TransportError::Closed)? {
            Rep::Value(v) => v.downcast::<R>().map(|v| *v).map_err(|_| TransportError::Protocol("out of step".into())),
            _ => Err(TransportError::Protocol("out of step".into())),
        }
    }

    /// The writes (and reads) of watched addresses (`Machine::watch`, set through
    /// [`Lockstep::with`]) since last taken, across resets: their `cycle` on the board's clock
    /// (since it was first started).
    pub fn take_watched(&mut self) -> Result<(Vec<Access>, Vec<Access>)> {
        self.tx.send(Req::TakeWatched).map_err(|_| TransportError::Closed)?;
        match self.rx.recv().map_err(|_| TransportError::Closed)? {
            Rep::Watched(w, r) => Ok((w, r)),
            _ => Err(TransportError::Protocol("out of step".into())),
        }
    }

    /// Look inside the emulator (for tests and debugging): `f` runs on its thread.
    pub fn inspect(&mut self, f: impl FnOnce(&mut Sim) -> String + Send + 'static) -> String {
        if self.tx.send(Req::Inspect(Box::new(f))).is_err() {
            return "closed".into();
        }
        match self.rx.recv() {
            Ok(Rep::Text(t)) => t,
            _ => "out of step".into(),
        }
    }
}

impl CanChannel for Lockstep {
    fn info(&self) -> &ChannelInfo {
        &self.info
    }

    fn config(&self) -> CanConfig {
        self.config
    }

    fn send(&mut self, frame: &CanFrame) -> Result<()> {
        let id = u16::try_from(frame.id)
            .ok()
            .filter(|_| !frame.extended)
            .ok_or_else(|| TransportError::Unsupported("the virtual controller takes standard 11-bit ids".into()))?;
        self.tx.send(Req::Frame(id, frame.payload().to_vec())).map_err(|_| TransportError::Closed)
    }

    /// The next frame the controller sends, waiting up to `timeout` of emulated time.
    fn recv(&mut self, timeout: Duration) -> Result<Option<Received>> {
        let mut left = cycles_in(timeout);
        loop {
            if let Some((c, id, data)) = self.inbox.pop_front() {
                return Ok(Some(Received { frame: CanFrame::new(u32::from(id), &data), at: self.epoch + duration(c), device_timestamp_ms: None }));
            }
            if left == 0 {
                return Ok(None);
            }
            let ran = self.run(left.min(cycles(5.0)), true)?;
            left = if ran > 0 { left.saturating_sub(ran) } else { 0 };
        }
    }

    /// The board's clock: emulated time, which passes only while the tester waits.
    fn now(&self) -> Instant {
        self.epoch + duration(self.clock)
    }

    fn close(&mut self) -> Result<()> {
        Ok(())
    }
}

/// Open a controller in lockstep from a URI, `lockstep:/path/to/rom.bin?mode=normal`: the image
/// boots on its rig (key on, engine stopped) and is given 3 s of emulated time to start before
/// the channel is handed over. Through the transport registry, the engine's diagnostic
/// connection and the flash engine reach it exactly as they would a CANable on a real bus.
pub fn open(uri: &patina_transport::ChannelUri) -> Result<Box<dyn CanChannel>> {
    if uri.target.is_empty() {
        return Err(TransportError::InvalidUri("lockstep needs an image path, e.g. lockstep:/path/to/rom.bin?mode=normal".into()));
    }
    let image = std::fs::read(&uri.target)?;
    let label = std::path::Path::new(&uri.target).file_name().and_then(|s| s.to_str()).unwrap_or("virtual").to_string();
    let mut ch = Lockstep::start(image, label, uri.can_config()?).map_err(TransportError::Protocol)?;
    ch.idle(3000.0)?;
    Ok(Box::new(ch))
}

/// The adapter entry for [`open`], to register beside the real adapters.
pub fn adapter_kind() -> patina_transport::AdapterKind {
    patina_transport::AdapterKind {
        scheme: "lockstep",
        name: "Virtual controller in lockstep (emulated image, for reading and reprogramming)",
        networks: &[Network::HsCan],
        status: patina_transport::AdapterStatus::Available,
        example: "lockstep:/path/to/rom.bin?mode=normal",
        notes: "Runs the controller image on its board alone on the diagnostic wire, key on and engine stopped; its time passes only while Patina waits for it, so a whole read or reflash runs as fast as the emulator and never late. What it is written to stays in memory: the file is never changed.",
        open_can: Some(open),
        open_kline: None,
        open_j1850: None,
        network_of: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A reset vector into an endless `bra .`: the board runs, and says nothing.
    fn idle_image() -> Vec<u8> {
        let mut rom = vec![0u8; 0x80000];
        rom[0..4].copy_from_slice(&0x0000_0100u32.to_be_bytes());
        rom[4..8].copy_from_slice(&0xffff_bffcu32.to_be_bytes());
        rom[0x100..0x104].copy_from_slice(&[0xaf, 0xfe, 0x00, 0x09]);
        rom
    }

    fn quiet() -> Lockstep {
        let lib = patina_defs::Library::load_default().unwrap();
        let rig = Rig::load(&lib, "nissan-ecm-vk56de-armada-2011", None).unwrap();
        Lockstep::on_rig(idle_image(), rig, "test", CanConfig::normal(500_000)).unwrap()
    }

    #[test]
    fn the_channels_clock_is_emulated_time_and_a_wait_covers_exactly_its_timeout() {
        let mut ch = quiet();
        let t0 = ch.now();
        // The computer's time does not count.
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(ch.now(), t0);
        // A wait made of short receives, as the flash method listens, ends on its deadline:
        // no later, however long each receive took on the computer.
        let end = t0 + Duration::from_millis(100);
        while let Some(left) = end.checked_duration_since(ch.now()).filter(|d| !d.is_zero()) {
            assert!(ch.recv(left.min(Duration::from_micros(333))).unwrap().is_none());
        }
        let over = ch.now() - end;
        assert!(over < duration(cycles(0.02)), "the wait ran {over:?} past its deadline");
        // Less than a cycle still lets one pass, so such a loop always ends.
        let t = ch.now();
        ch.recv(Duration::from_nanos(1)).unwrap();
        assert!(ch.now() > t);
    }
}
