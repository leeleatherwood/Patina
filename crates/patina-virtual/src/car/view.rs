//! The inside view: what the firmware drives and reads, as the car's thread last saw it.

use std::collections::BTreeMap;

use patina_re::plant::engine::Controls;

use crate::vehicle::{BusView, Drive};

/// Whether the controller has power.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Power {
    /// Key on.
    #[default]
    On,
    /// Key off, the firmware still holding its power relay (its after-run).
    AfterRun,
    /// Powered down; the state it kept is saved.
    Off,
    /// The CPU stopped on an error (an illegal instruction, an address error...).
    Stopped(String),
}

/// One output pin as last seen.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PinState {
    pub high: bool,
    pub changes: u64,
    /// How long it last stayed high, and low, ms.
    pub last_high_ms: Option<f64>,
    pub last_low_ms: Option<f64>,
}

impl PinState {
    /// The last pulse: the shorter of the two levels' last times (an injector's opening, a
    /// coil's dwell), ms.
    pub fn pulse_ms(&self) -> Option<f64> {
        match (self.last_high_ms, self.last_low_ms) {
            (Some(h), Some(l)) => Some(h.min(l)),
            (h, l) => h.or(l),
        }
    }
}

/// A CAN identifier as seen on one of the controller's CAN controllers.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CanStat {
    pub count: u64,
    pub last: Vec<u8>,
    /// Mean time between frames, ms.
    pub period_ms: f64,
    last_ms: f64,
}

/// A cylinder's last firing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CylinderState {
    pub injection_ms: Option<f64>,
    pub advance_deg: Option<f64>,
    pub dwell_ms: Option<f64>,
    pub lambda: Option<f64>,
}

/// A transmission the controller shifts itself (a CPU32 board's drivetrain): what its
/// outputs do to the gearbox.
#[derive(Debug, Clone, Default)]
pub struct GearboxView {
    pub transmission: String,
    /// The selector's position and the positions it has.
    pub lever: String,
    pub levers: Vec<String>,
    /// The forward gear engaged (1-based) and whether a shift is under way.
    pub gear: u8,
    pub shifting: bool,
    /// Each shift solenoid by name: switched on or not.
    pub solenoids: Vec<Solenoid>,
    /// The converter clutch's PWM duty (0–1) and the torque it carries, N·m.
    pub converter_duty: f64,
    pub lockup_nm: f64,
    pub speed_kmh: f64,
    pub output_rpm: f64,
    pub turbine_rpm: f64,
    pub brake: f64,
    /// Shifts so far.
    pub shifts: Vec<Shift>,
}

/// A shift solenoid as the controller drives it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Solenoid {
    /// The solenoid's name in the transmission's definition.
    pub name: String,
    /// Switched on.
    pub on: bool,
}

/// One shift the gearbox made.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Shift {
    /// When it was commanded, seconds since boot.
    pub t_s: f64,
    /// The gear it left and the gear it went to (1-based).
    pub from: u8,
    pub to: u8,
}

/// The EVAP system as last seen.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Evap {
    /// The vapour space's pressure, kPa absolute (the barometric pressure before the model's
    /// first step).
    pub tank_kpa: f64,
    /// The purge valve's opening, 0–1.
    pub purge: f64,
    /// The vent valve's opening, 0–1.
    pub vent: f64,
}

/// A RAM value named by the rig's definition, as last read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RamValue {
    pub name: String,
    /// None when it could not be read.
    pub value: Option<f64>,
    pub unit: String,
}

/// The inside view.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub power: Power,
    /// Boots so far (each key-on after a power-down is one).
    pub boots: u32,
    /// Times a watchdog reset the controller with the key on (not counted in `boots`).
    pub resets: u32,
    /// Emulated time since this boot, ms.
    pub ms: f64,
    /// Emulated time over wall-clock time, over the last second (1.0: real time).
    pub speed: f64,
    /// Emulated time over the time spent emulating it: how many times real time the emulator
    /// could run (above 1: headroom).
    pub capacity: f64,
    /// Emulated time dropped because the emulator fell behind, ms.
    pub lag_ms: f64,
    pub rpm: f64,
    /// Throttle plate opening 0–1.
    pub plate: f64,
    /// The ECM's net throttle motor duty (open − close), −1..1, with an electronic throttle.
    pub throttle_duty: Option<f64>,
    /// The EVAP system, with one: its vapour space's pressure and its purge and vent valves'
    /// openings.
    pub evap: Option<Evap>,
    pub controls: Controls,
    /// The selector and brake (with a vehicle).
    pub drive: Drive,
    /// A transmission the controller shifts by its own outputs.
    pub gearbox: Option<GearboxView>,
    /// The vehicle's name, and its buses: members and traffic.
    pub vehicle: Option<String>,
    pub buses: Vec<BusView>,
    pub cranking: bool,
    pub combustions: u64,
    pub misfires: u64,
    /// Per cylinder (index 0 = cylinder 1).
    pub cylinders: Vec<CylinderState>,
    pub pins: BTreeMap<String, PinState>,
    /// By (CAN controller, identifier): frames the firmware sent, and frames it was given.
    pub can_sent: BTreeMap<(usize, u16), CanStat>,
    pub can_received: BTreeMap<(usize, u16), CanStat>,
    /// Named RAM values.
    pub ram: Vec<RamValue>,
    /// J1850 frames on the wire (a CPU32 board's data link): sent by the controller, and
    /// given to it.
    pub j1850_sent: u64,
    pub j1850_received: u64,
    /// The last J1850 frame the controller sent.
    pub j1850_last: Vec<u8>,
    /// What happened last (state saved, key cycles, errors).
    pub events: Vec<String>,
}

pub(super) fn stat(map: &mut BTreeMap<(usize, u16), CanStat>, key: (usize, u16), data: &[u8], ms: f64) {
    let s = map.entry(key).or_default();
    if s.count > 0 {
        let gap = ms - s.last_ms;
        s.period_ms = if s.count == 1 { gap } else { s.period_ms * 0.9 + gap * 0.1 };
    }
    s.count += 1;
    s.last = data.to_vec();
    s.last_ms = ms;
}
