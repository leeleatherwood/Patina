//! A virtual car: a controller image running on its rig (board + engine, from definitions)
//! in real time, on a thread of its own. The outside world reaches it as a car's would: the
//! driver's controls, the key, and the diagnostic connector's CAN wire. The inside view
//! ([`Snapshot`]) is the simulator's own: what the firmware drives and reads, which a real
//! car never shows.
//!
//! The rig's `cpu` picks the emulator: the SH7058's ([`Sim`]: CAN on the wire, an after-run,
//! the state kept between runs) or the CPU32 family's ([`Rig32`]: its J1850 data link on the
//! wire; with an ignition input on its board, key off is its after-run until the firmware
//! powers down, and its kept RAM is the state kept; without one, key off powers it down at
//! once and it keeps nothing). Neither is `Send` (they hold
//! `Rc`s), so the emulator lives entirely inside the car's thread, which paces the emulated
//! clock to wall-clock time.

mod report;
mod runner;
mod view;

use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, Sender, channel},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use patina_re::board::Board;
use patina_re::{
    plant::engine::{Controls, Engine, Sensor},
    rig::Rig,
};
use patina_transport::Network;

use patina_sim::Range;

use crate::vehicle::{Bus, Drive};

pub use report::{Record, recording_csv, snapshot_json};
pub use view::{CanStat, CylinderState, Evap, GearboxView, PinState, Power, RamValue, Shift, Snapshot, Solenoid};

use runner::{Cmd, Runner, SLICE_MS};

/// How to build a car.
#[derive(Debug)]
pub struct CarSpec {
    pub image: Vec<u8>,
    pub rig: Rig,
    /// Where the controller keeps its EEPROM and RAM between runs (None: kept in memory only,
    /// lost when the car is dropped).
    pub state_dir: Option<PathBuf>,
    /// Crank the engine at power-up until it runs.
    pub auto_start: bool,
    pub controls: Controls,
    /// The vehicle around the controller: its name and buses (`vehicle::build`). Without, the
    /// controller alone, its diagnostic CAN controller on the wire.
    pub vehicle: Option<String>,
    pub buses: Vec<Bus>,
}

/// A running car. Shareable: the driver's controls on one thread, the wire on another.
pub struct Car {
    tx: Mutex<Sender<Cmd>>,
    wire: Mutex<Receiver<(u16, Vec<u8>)>>,
    wire_j1850: Mutex<Receiver<Vec<u8>>>,
    snap: Arc<Mutex<Snapshot>>,
    handle: Mutex<Option<JoinHandle<()>>>,
    rig: Rig,
    /// The driver's controls and drive as last set (by any of the car's holders).
    controls: Mutex<Controls>,
    drive: Mutex<Drive>,
    recorder: Arc<Mutex<VecDeque<Record>>>,
}

impl Car {
    /// Power the car up (key on) and run it, paced to wall-clock time.
    pub fn start(spec: CarSpec) -> Car {
        Self::launch(spec, true)
    }

    /// The same, running as fast as the emulator can (for checks and scripts: everything that
    /// reads the car's time reads its emulated time).
    pub fn start_unpaced(spec: CarSpec) -> Car {
        Self::launch(spec, false)
    }

    fn launch(spec: CarSpec, paced: bool) -> Car {
        let (tx, rx) = channel();
        let (wire_tx, wire) = channel();
        let (j1850_tx, wire_j1850) = channel();
        let snap = Arc::new(Mutex::new(Snapshot { controls: spec.controls, ..Snapshot::default() }));
        let rig = spec.rig.clone();
        let controls = Mutex::new(spec.controls);
        let recorder = Arc::new(Mutex::new(VecDeque::new()));
        let handle = {
            let (snap, recorder) = (snap.clone(), recorder.clone());
            thread::Builder::new()
                .name("patina-car".into())
                .spawn(move || Runner::new(spec, snap, wire_tx, j1850_tx, paced, recorder).run(rx))
                .expect("spawn the car's thread")
        };
        Car {
            tx: Mutex::new(tx),
            wire: Mutex::new(wire),
            wire_j1850: Mutex::new(wire_j1850),
            snap,
            handle: Mutex::new(Some(handle)),
            rig,
            controls,
            drive: Mutex::new(Drive::default()),
            recorder,
        }
    }

    fn send(&self, c: Cmd) {
        if let Ok(tx) = self.tx.lock() {
            let _ = tx.send(c);
        }
    }

    pub fn rig(&self) -> &Rig {
        &self.rig
    }

    /// The network on the diagnostic connector: the controller's diagnostic CAN controller,
    /// or a CPU32 board's J1850 VPW data link.
    pub fn network(&self) -> Network {
        network(&self.rig)
    }

    /// A J1850 frame (header and data, no CRC) from the wire, for the controller's data link.
    pub fn to_ecm_j1850(&self, frame: Vec<u8>) {
        self.send(Cmd::J1850(frame));
    }

    /// The next J1850 frame the controller put on the wire.
    pub fn from_ecm_j1850(&self, timeout: Duration) -> Option<Vec<u8>> {
        self.wire_j1850.lock().ok()?.recv_timeout(timeout).ok()
    }

    /// A frame from the diagnostic connector's wire, for the controller.
    pub fn to_ecm(&self, id: u16, data: Vec<u8>) {
        self.send(Cmd::Frame(id, data));
    }

    /// The next frame the controller put on the diagnostic connector's wire.
    pub fn from_ecm(&self, timeout: Duration) -> Option<(u16, Vec<u8>)> {
        self.wire.lock().ok()?.recv_timeout(timeout).ok()
    }

    /// Whether the car's thread has ended (its wire closed).
    pub fn ended(&self) -> bool {
        self.handle.lock().map_or(true, |h| h.as_ref().is_none_or(JoinHandle::is_finished))
    }

    /// The driver's controls (the starter is the car's: see [`Car::start_engine`]).
    pub fn set_controls(&self, c: Controls) {
        if let Ok(mut x) = self.controls.lock() {
            *x = c;
        }
        self.send(Cmd::Controls(c));
    }

    /// The driver's controls as last set, by whoever holds the car (the window, a script, an
    /// AI at the bench): the car's own copy, not the snapshot's, which lags.
    pub fn controls(&self) -> Controls {
        self.controls.lock().map(|c| *c).unwrap_or_default()
    }

    /// The selector and the brake.
    pub fn drive(&self, d: Drive) {
        if let Ok(mut x) = self.drive.lock() {
            *x = d;
        }
        self.send(Cmd::Drive(d));
    }

    /// The selector and brake as last set.
    pub fn drive_state(&self) -> Drive {
        self.drive.lock().map(|d| *d).unwrap_or_default()
    }

    /// The flight recorder: the last minutes of the car, a record every 100 ms of emulated
    /// time, oldest first.
    pub fn recording(&self) -> Vec<Record> {
        self.recorder.lock().map(|r| r.iter().cloned().collect()).unwrap_or_default()
    }

    /// The names (and units) of the recorder's RAM columns: the rig's named values.
    pub fn ram_names(&self) -> Vec<(String, String)> {
        self.rig.ram.iter().map(|r| (r.name.clone(), r.unit.clone())).collect()
    }

    /// Write what the car holds now to folder `dir`: the controller's EEPROM and RAM as it
    /// would keep them (`eeprom.bin`, `ram.bin`: the folder can be given back as a car's state
    /// to start from this moment), the CPU's registers, the inside view (`snapshot.json`), the
    /// flight recorder (`recording.csv`) and a summary with `note`. The car runs on; its own
    /// state folder is not touched. Returns the files written.
    pub fn capture(&self, dir: &Path, note: &str) -> Result<Vec<PathBuf>, String> {
        let (tx, rx) = channel();
        self.send(Cmd::Capture(dir.to_path_buf(), note.to_string(), tx));
        rx.recv_timeout(Duration::from_secs(30)).map_err(|_| "the car did not answer (stopped?)".to_string())?
    }

    /// Start writing a log to `path` (MDF 4): the car's values every `RECORD_MS` of
    /// emulated time, its controller's named RAM, and every frame on its buses, until
    /// `log_to(None)`, which finishes the file. A log already being written is finished first.
    pub fn log_to(&self, path: Option<&Path>) -> Result<(), String> {
        let (tx, rx) = channel();
        self.send(Cmd::Log(path.map(Path::to_path_buf), tx));
        rx.recv_timeout(Duration::from_secs(30)).map_err(|_| "the car did not answer (stopped?)".to_string())?
    }

    /// Move the selector to one of the positions of a transmission the controller shifts
    /// itself (`Snapshot::gearbox`'s `levers`, such as a manual 3, 2 or 1).
    pub fn lever(&self, lever: &str) {
        if let Ok(mut d) = self.drive.lock() {
            d.range = Range::from_lever(lever);
        }
        self.send(Cmd::Lever(lever.to_string()));
    }

    /// Plug a node's CAN into its bus or pull it (`vehicle::Bus::connect`).
    pub fn connect(&self, node: &str, on: bool) {
        self.send(Cmd::Connect(node.to_string(), on));
    }

    pub fn key(&self, on: bool) {
        self.send(Cmd::Key(on));
    }

    /// Crank until the engine runs (or gives up).
    pub fn start_engine(&self) {
        self.send(Cmd::Start);
    }

    /// Hold the starter on or let it go.
    pub fn starter(&self, on: bool) {
        self.send(Cmd::Starter(on));
    }

    pub fn snapshot(&self) -> Snapshot {
        self.snap.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Stop the car, saving the state the controller holds (as it stands, if still powered).
    pub fn stop(&self) {
        self.send(Cmd::Quit);
        let h = self.handle.lock().ok().and_then(|mut h| h.take());
        if let Some(h) = h {
            let _ = h.join();
        }
    }
}

impl Drop for Car {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The network a rig's controller has on the diagnostic connector.
pub fn network(rig: &Rig) -> Network {
    if rig.board32.is_some() { Network::J1850Vpw } else { Network::HsCan }
}

/// A car run without a clock, by a script on the caller's thread: set the controls, run it for
/// so long, look. The same car as [`Car`] (its buses, starter, key and after-run, selector),
/// as fast as the host goes — for scenarios and tests.
pub struct UnpacedCar {
    runner: Runner,
    /// Emulated time the script has run, ms (it goes on while the board is powered down).
    ms: f64,
    wire: Receiver<(u16, Vec<u8>)>,
    wire_j1850: Receiver<Vec<u8>>,
    /// Analog inputs set by hand: (channel, position) → the reading that was set there before
    /// and the engine's sensors taken off it.
    analog_set: BTreeMap<(usize, Option<u32>), AnalogSet>,
}

/// An analog input set by hand: the reading set there before, and the engine's sensors taken
/// off it.
type AnalogSet = (Option<u16>, Vec<Sensor>);

impl UnpacedCar {
    /// Power the car up (key on).
    pub fn start(spec: CarSpec) -> UnpacedCar {
        let (wire_tx, wire) = channel();
        let (j1850_tx, wire_j1850) = channel();
        let snap = Arc::new(Mutex::new(Snapshot { controls: spec.controls, ..Snapshot::default() }));
        let mut runner = Runner::new(spec, snap, wire_tx, j1850_tx, false, Arc::default());
        runner.boot();
        UnpacedCar { runner, ms: 0.0, wire, wire_j1850, analog_set: BTreeMap::new() }
    }

    pub fn set_controls(&mut self, c: Controls) {
        self.runner.handle(Cmd::Controls(c));
    }

    /// The driver's controls as last set.
    pub fn controls(&self) -> Controls {
        self.runner.view.controls
    }

    pub fn drive(&mut self, d: Drive) {
        self.runner.handle(Cmd::Drive(d));
    }

    /// The selector of a transmission the controller shifts itself (one of the board's
    /// positions).
    pub fn lever(&mut self, lever: &str) {
        self.runner.handle(Cmd::Lever(lever.into()));
    }

    /// Plug a node into its bus or unplug it.
    pub fn connect(&mut self, node: &str, on: bool) {
        self.runner.handle(Cmd::Connect(node.into(), on));
    }

    pub fn key(&mut self, on: bool) {
        self.runner.handle(Cmd::Key(on));
    }

    /// Crank until the engine catches (at most 4 s), as a driver turning the key to start.
    pub fn start_engine(&mut self) {
        self.runner.handle(Cmd::Start);
    }

    /// Hold the starter, or let it go.
    pub fn starter(&mut self, on: bool) {
        self.runner.handle(Cmd::Starter(on));
    }

    /// Run `ms` of emulated time.
    pub fn run_for(&mut self, ms: f64) {
        let end = self.ms + ms;
        while self.ms < end - 1e-9 {
            let chunk = (end - self.ms).min(SLICE_MS);
            if matches!(self.runner.view.power, Power::On | Power::AfterRun) {
                self.runner.starter();
                let c = self.runner.cycles(chunk).max(1);
                self.runner.step(c);
                self.runner.collect();
            }
            self.ms += chunk;
        }
    }

    /// Emulated time since the start, ms.
    pub fn ms(&self) -> f64 {
        self.ms
    }

    /// The car as it stands.
    pub fn snapshot(&mut self) -> Snapshot {
        self.runner.publish();
        self.runner.view.clone()
    }

    /// The engine the board turns.
    pub fn engine(&self) -> Option<&Engine> {
        self.runner.sim.as_ref().and_then(Board::engine)
    }

    /// The controller's board (None while it is powered down).
    pub fn board(&self) -> Option<&Board> {
        self.runner.sim.as_ref()
    }

    /// `size` bytes at `addr` as the CPU reads them, big-endian (on a CPU32 board an external
    /// chip's registers too). None: nothing there, or the board is powered down.
    pub fn peek(&self, addr: u32, size: u8) -> Option<u32> {
        let b = self.runner.sim.as_ref()?;
        (0..u32::from(size)).try_fold(0u32, |v, i| Some(v << 8 | u32::from(b.peek(addr.wrapping_add(i))?)))
    }

    pub fn rig(&self) -> &Rig {
        &self.runner.spec.rig
    }

    /// The network of the controller's diagnostic connection.
    pub fn network(&self) -> Network {
        network(&self.runner.spec.rig)
    }

    /// A CAN frame from the diagnostic wire (the controller and the others on its bus hear
    /// it at the next millisecond).
    pub fn send_can(&mut self, id: u16, data: Vec<u8>) {
        self.runner.handle(Cmd::Frame(id, data));
    }

    /// The CAN frames put on the diagnostic wire since last asked.
    pub fn take_can(&mut self) -> Vec<(u16, Vec<u8>)> {
        self.wire.try_iter().collect()
    }

    /// A J1850 frame (header and data, no CRC) from the wire, for the controller's data link.
    pub fn send_j1850(&mut self, frame: Vec<u8>) {
        self.runner.handle(Cmd::J1850(frame));
    }

    /// The J1850 frames the controller put on the wire since last asked.
    pub fn take_j1850(&mut self) -> Vec<Vec<u8>> {
        self.wire_j1850.try_iter().collect()
    }

    /// Hold RAM at `bytes` from `addr` through the firmware's own writes, until released
    /// (`pin_byte`: this run's RAM, never the image).
    pub fn hold(&mut self, addr: u32, bytes: &[u8]) {
        for (i, b) in bytes.iter().enumerate() {
            if let Some(board) = self.runner.sim.as_mut() {
                board.pin_byte(addr + i as u32, 0xff, *b);
            }
        }
    }

    /// Write RAM as the firmware would find it (once: the firmware may change it again).
    pub fn poke(&mut self, addr: u32, bytes: &[u8]) {
        if let Some(board) = self.runner.sim.as_mut() {
            board.set_memory(addr, bytes);
        }
    }

    /// Let go of the holds on `n` bytes from `addr`.
    pub fn release(&mut self, addr: u32, n: u32) {
        for a in addr..addr + n {
            if let Some(board) = self.runner.sim.as_mut() {
                board.unpin_byte(a);
            }
        }
    }

    /// Set analog input `channel` (at `position` of the board's multiplexer) to a 10-bit
    /// `reading` in place of the engine's sensor wired there; None gives it back: the
    /// sensor, or the reading it had.
    pub fn set_analog(&mut self, channel: usize, position: Option<u32>, reading: Option<u16>) {
        let Some(board) = self.runner.sim.as_mut() else { return };
        match reading {
            Some(v) => {
                if let std::collections::btree_map::Entry::Vacant(slot) = self.analog_set.entry((channel, position)) {
                    let before = board.analog(channel, position);
                    let taken = match board.engine_mut() {
                        Some(e) => {
                            let (take, keep) = std::mem::take(&mut e.spec.sensors)
                                .into_iter()
                                .partition(|x| x.frequency.is_none() && x.channel == channel && x.position == position);
                            e.spec.sensors = keep;
                            take
                        }
                        None => Vec::new(),
                    };
                    slot.insert((before, taken));
                }
                board.set_analog(channel, position, Some(v));
            }
            None => {
                if let Some((before, taken)) = self.analog_set.remove(&(channel, position)) {
                    board.set_analog(channel, position, before);
                    if let Some(e) = board.engine_mut() {
                        e.spec.sensors.extend(taken);
                    }
                }
            }
        }
    }

    /// Start logging every RAM read (instruction, address, bytes) and write (instruction,
    /// address), or stop and take the logs.
    #[allow(clippy::type_complexity)]
    pub fn log_access(&mut self, on: bool) -> (HashSet<(u32, u32, u8)>, HashSet<(u32, u32)>) {
        let Some((reads, writes)) = self.runner.sim.as_mut().map(Board::logs) else { return Default::default() };
        let taken = (reads.take().unwrap_or_default(), writes.take().unwrap_or_default());
        if on {
            *reads = Some(HashSet::new());
            *writes = Some(HashSet::new());
        }
        taken
    }
}
