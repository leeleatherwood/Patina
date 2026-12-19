//! The controllers on a vehicle's buses that run no firmware here: what a node is, and the
//! kinds there are.

mod replay;
mod transmission;

use std::sync::{Arc, Mutex};

use patina_core::SignalValues;

pub use replay::ReplayNode;
pub use transmission::TransmissionNode;

use super::{Drive, Frame};

/// A controller on a bus that runs no firmware here: a behaviour model or a replay.
pub trait Node: Send {
    /// Its name on the bus.
    fn name(&self) -> String;
    /// "behavior" or "replay".
    fn kind(&self) -> &'static str;
    /// One emulated millisecond: the frames heard since the last (everyone's but its own) and
    /// the engine's speed; what it sends goes into `out`.
    fn tick(&mut self, ms: u64, heard: &[Frame], engine_rpm: Option<f64>, out: &mut Vec<Frame>);
    /// Torque it loads the engine's crank with, N·m (a transmission's converter).
    fn load_nm(&self) -> f64 {
        0.0
    }
    /// The driver's selector and brake.
    fn drive(&mut self, _d: &Drive) {}
    /// Whether the selector and brake act on it (a transmission with the drivetrain behind).
    fn takes_drive(&self) -> bool {
        false
    }
    /// What it knows of the vehicle, as canonical signals (a transmission: the road speed),
    /// for the others on the bus. Called each millisecond before `observe`.
    fn publish(&self, _vehicle: &mut SignalValues) {}
    /// The vehicle's state as the nodes on the bus published it (and the engine's speed).
    fn observe(&mut self, _vehicle: &SignalValues) {}
    /// Its state, a line or two.
    fn status(&self) -> Vec<String> {
        Vec::new()
    }
    /// A transmission's state as numbers (for checks and reports; `status` is for people).
    fn drivetrain(&self) -> Option<DrivetrainState> {
        None
    }
    /// A copy in its present state, for a checkpoint of the vehicle ([`Bus::fork`](super::Bus::fork)); None if
    /// it cannot be copied (one shared with someone else, as `Arc<Mutex<_>>`).
    fn fork(&self) -> Option<Box<dyn Node>> {
        None
    }
}

/// A transmission node's state: the gear engaged, the road speed, the converter.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DrivetrainState {
    /// The forward gear engaged (1-based; 0 outside drive).
    pub gear: u8,
    /// A shift is under way.
    pub shifting: bool,
    /// The converter is locked up.
    pub locked_up: bool,
    /// Its controller in a limp mode.
    pub limp: bool,
    /// Road speed, km/h (with a chassis).
    pub speed_kmh: Option<f64>,
    /// Turbine speed, rpm.
    pub turbine_rpm: f64,
}

/// A node shared with whoever wants its report afterwards.
impl<T: Node> Node for Arc<Mutex<T>> {
    fn name(&self) -> String {
        self.lock().map(|n| n.name()).unwrap_or_default()
    }
    fn kind(&self) -> &'static str {
        self.lock().map(|n| n.kind()).unwrap_or("")
    }
    fn tick(&mut self, ms: u64, heard: &[Frame], engine_rpm: Option<f64>, out: &mut Vec<Frame>) {
        if let Ok(mut n) = self.lock() {
            n.tick(ms, heard, engine_rpm, out);
        }
    }
    fn load_nm(&self) -> f64 {
        self.lock().map(|n| n.load_nm()).unwrap_or(0.0)
    }
    fn drive(&mut self, d: &Drive) {
        if let Ok(mut n) = self.lock() {
            n.drive(d);
        }
    }
    fn takes_drive(&self) -> bool {
        self.lock().map(|n| n.takes_drive()).unwrap_or(false)
    }
    fn publish(&self, vehicle: &mut SignalValues) {
        if let Ok(n) = self.lock() {
            n.publish(vehicle);
        }
    }
    fn observe(&mut self, vehicle: &SignalValues) {
        if let Ok(mut n) = self.lock() {
            n.observe(vehicle);
        }
    }
    fn status(&self) -> Vec<String> {
        self.lock().map(|n| n.status()).unwrap_or_default()
    }
    fn drivetrain(&self) -> Option<DrivetrainState> {
        self.lock().ok().and_then(|n| n.drivetrain())
    }
}
