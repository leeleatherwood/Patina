//! The engine's build: what the definitions say of it, and its defaults.

use serde::{Deserialize, Serialize};

use super::{CamPhaser, Catalyst, Evap, Rail, Sensor, ThrottleMotor, ValveLift, Wheel};

/// The engine's build, wired to its controller: built from definitions by [`crate::rig`]
/// (the engine's `[sim]` and the controller's `[sim.wiring]`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EngineSpec {
    pub wheels: Vec<Wheel>,
    /// Cylinders in firing order, numbered from 1; even firing (720° / n apart).
    #[serde(default)]
    pub firing_order: Vec<u8>,
    /// Crank angle (in the wheels' frame) of cylinder `firing_order[0]`'s compression TDC.
    #[serde(default)]
    pub tdc: f64,
    /// Injector output pins, by cylinder number (index 0 = cylinder 1).
    #[serde(default)]
    pub injectors: Vec<String>,
    /// Spark output pins: a coil charges while its pin is driven (high, or low with
    /// `coil_active_low`) and fires as it lets go, into its own cylinder when there is a pin
    /// a cylinder, else the cylinder whose compression TDC is next. A coil not charged makes
    /// no spark.
    #[serde(default)]
    pub spark: Vec<String>,
    /// The coils charge while their pins are low and fire as they rise.
    #[serde(default)]
    pub coil_active_low: bool,
    /// Injector flow, g/s, and the time an injector takes to open, ms.
    #[serde(default = "d_flow")]
    pub injector_gps: f64,
    #[serde(default = "d_dead")]
    pub injector_dead_ms: f64,
    /// The time an injector takes to open by its supply, [volts, ms] rising in volts (a lower
    /// supply opens it slower). Empty: `injector_dead_ms` at any supply.
    #[serde(default)]
    pub injector_dead: Vec<[f64; 2]>,
    /// Direct injection: the rail the injectors spray from, whose pressure sets their flow.
    /// Absent: port injectors at a constant pressure (`injector_gps` always).
    #[serde(default)]
    pub rail: Option<Rail>,
    #[serde(default = "d_displacement")]
    pub displacement_l: f64,
    /// The share of its swept volume a cylinder fills at the manifold's pressure (the
    /// residual gas and the valves' timing taking the rest).
    #[serde(default = "d_volumetric")]
    pub volumetric_efficiency: f64,
    /// The volumetric efficiency by speed and manifold pressure, in place of
    /// `volumetric_efficiency` (an engine breathes worse at idle, with exhaust flowing back
    /// through the valve overlap, than at full load). Absent: the one figure everywhere.
    #[serde(default)]
    pub volumetric_map: Option<VolumetricMap>,
    /// Rotating inertia, kg·m².
    #[serde(default = "d_inertia")]
    pub inertia: f64,
    /// Friction torque, N·m: a + b·rpm.
    #[serde(default = "d_friction")]
    pub friction: (f64, f64),
    /// The pistons also lose the manifold's depression ([`Engine::pumping_nm`](super::Engine::pumping_nm)); without it,
    /// `friction` stands for every loss.
    #[serde(default)]
    pub pumping: bool,
    /// Starter torque, N·m, and the speed it can turn the engine to.
    #[serde(default = "d_starter")]
    pub starter: (f64, f64),
    /// The starter's current, A: drawn from the battery while it turns the engine, pulling the
    /// supply down through the battery's resistance (`Controls::battery_ohm`). 0: not modelled.
    #[serde(default)]
    pub starter_a: f64,
    /// Spark advance (° before TDC) for best torque.
    #[serde(default = "d_mbt")]
    pub mbt_advance: f64,
    /// Or by the cylinder's air, [mg, °] rising in mg (a fuller charge burns faster, so its
    /// best advance is less). Empty: `mbt_advance` at any charge.
    #[serde(default)]
    pub mbt_by_air: Vec<[f64; 2]>,
    /// Where the intake valve closes, ° before compression TDC: a cylinder's air is what the
    /// manifold gave it then. 0: the air at the spark.
    #[serde(default)]
    pub ivc_btdc: f64,
    /// The share of the fuel reaching the cylinder that vaporizes and burns, by the ports'
    /// temperature (the coolant's, followed with a lag): `[coolant °C, cranking, running]` rows, ascending. Cold walls and the slow
    /// air of cranking leave much of it liquid (past the rings, out unburned), which a
    /// controller's cranking fuel makes up for. Between the starter's speed and 1.5 times it
    /// the share moves from cranking to running. Empty: all of it burns.
    #[serde(default)]
    pub fuel_vapor: Vec<[f64; 3]>,
    /// The intake port's wall film (the X–τ model): `[port °C, X, τ s]` rows, ascending —
    /// a share X of each injection wets the port wall and evaporates from it into the
    /// cylinder with time constant τ. A cold engine's walls take fuel for seconds after a
    /// start, which a controller's after-start enrichment makes up for. Empty: no film.
    #[serde(default)]
    pub fuel_film: Vec<[f64; 3]>,
    /// The film by load: `[manifold pressure over the outside air's, X factor, τ factor]`
    /// rows, ascending, multiplying `fuel_film`'s X and τ — at a high manifold pressure less
    /// evaporates, more of each injection stays on the wall and it lingers longer. Empty: the
    /// film does not depend on load.
    #[serde(default)]
    pub fuel_film_map: Vec<[f64; 3]>,
    /// Intake manifold volume behind the throttle, litres: it fills and empties through the
    /// plate, so the cylinders' air lags the plate and the air flow meter reads the throttle's
    /// flow, filling included. 0: no volume (the cylinders' air follows the plate at once).
    #[serde(default)]
    pub manifold_l: f64,
    #[serde(default)]
    pub sensors: Vec<Sensor>,
    /// Air past the closed plate (an idle bypass held at one opening), as a plate opening
    /// 0–1: the plate passes this plus `controls.throttle` of the rest. For a controller whose
    /// own idle air control is not modelled. 0: none.
    #[serde(default)]
    pub idle_bypass: f64,
    /// An electronic throttle: the plate follows the firmware's motor drive instead of
    /// `Controls::throttle`.
    #[serde(default)]
    pub throttle_motor: Option<ThrottleMotor>,
    /// Cam phasers: a cam wheel turned against the crank by a solenoid's duty.
    #[serde(default)]
    pub phasers: Vec<CamPhaser>,
    /// Variable intake valve lift, commanded by a module on a bus. Absent: full lift always.
    #[serde(default)]
    pub valve_lift: Option<ValveLift>,
    /// Catalytic converters, one a bank: oxygen storage between the exhaust and the sensors
    /// after them.
    #[serde(default)]
    pub catalysts: Vec<Catalyst>,
    /// The evaporative emission system the controller tests: the fuel tank's vapour space,
    /// its purge and vent valves.
    #[serde(default)]
    pub evap: Option<Evap>,
}

/// Volumetric efficiency over speed and manifold pressure, linear between the points and held
/// beyond the ends.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VolumetricMap {
    /// Engine speeds, rpm, ascending: the columns.
    pub rpm: Vec<f64>,
    /// Manifold pressures over the outside air's, ascending: the rows.
    pub manifold: Vec<f64>,
    /// One row per `manifold` point, one value per `rpm` point.
    pub ve: Vec<Vec<f64>>,
}

impl VolumetricMap {
    /// The efficiency at `rpm` with the manifold at `m`.
    pub fn at(&self, rpm: f64, m: f64) -> f64 {
        fn place(axis: &[f64], x: f64) -> (usize, f64) {
            let i = axis.partition_point(|&a| a < x);
            if i == 0 {
                (0, 0.0)
            } else if i >= axis.len() {
                (axis.len() - 1, 0.0)
            } else {
                (i - 1, (x - axis[i - 1]) / (axis[i] - axis[i - 1]))
            }
        }
        let (r, fr) = place(&self.manifold, m);
        let (c, fc) = place(&self.rpm, rpm);
        let get = |r: usize, c: usize| {
            let row = &self.ve[r.min(self.ve.len() - 1)];
            row[c.min(row.len() - 1)]
        };
        let row = |r: usize| get(r, c) + (get(r, c + 1) - get(r, c)) * fc;
        row(r) + (row(r + 1) - row(r)) * fr
    }

    /// The axes ascend and the values fill them.
    pub fn check(&self) -> Result<(), String> {
        let ascending = |a: &[f64]| !a.is_empty() && a.windows(2).all(|w| w[0] < w[1]);
        if !ascending(&self.rpm) || !ascending(&self.manifold) {
            return Err("volumetric_map: rpm and manifold must ascend".into());
        }
        if self.ve.len() != self.manifold.len() || self.ve.iter().any(|r| r.len() != self.rpm.len()) {
            return Err(format!("volumetric_map: ve must be {} rows of {}", self.manifold.len(), self.rpm.len()));
        }
        Ok(())
    }
}

fn d_flow() -> f64 {
    4.0
}
fn d_dead() -> f64 {
    0.6
}
fn d_displacement() -> f64 {
    5.6
}
fn d_volumetric() -> f64 {
    0.9
}
fn d_inertia() -> f64 {
    0.25
}
fn d_friction() -> (f64, f64) {
    (20.0, 0.012)
}
fn d_starter() -> (f64, f64) {
    (150.0, 220.0)
}
fn d_mbt() -> f64 {
    28.0
}
