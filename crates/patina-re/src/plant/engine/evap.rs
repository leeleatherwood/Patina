//! The evaporative emission system: the fuel's vapour space, its purge and vent valves.

use serde::{Deserialize, Serialize};

use super::{ChipView, Engine, OutputDrive, by_first};

/// An evaporative emission system: the vapour space above the fuel (the tank, the carbon
/// canister and their lines) as one volume of gas, which a purge valve opens to the intake
/// manifold and a vent valve to the outside air, with a leak to the outside air if there is
/// one, and the fuel's vapour raising its pressure while it is sealed. Flows through the
/// valves and the leak are orifice flows (choked below 0.528 of the pressure upstream).
/// A controller's leak test closes the vent, purges to draw a vacuum, then seals the system
/// and watches the vacuum hold. The purge's flow into the manifold is not added to the
/// engine's air.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evap {
    /// The vapour space, litres.
    pub volume_l: f64,
    /// Flow areas, mm²: the purge valve fully open, the vent valve open, the leak (0: none).
    pub purge_mm2: f64,
    pub vent_mm2: f64,
    #[serde(default)]
    pub leak_mm2: f64,
    /// The valves' response, ms: each follows its drive with this lag (a PWM-driven valve
    /// passes its duty's share of its flow).
    #[serde(default = "d_valve_ms")]
    pub valve_ms: f64,
    /// The pressure the fuel's vapour adds to the sealed space, by the fuel's temperature:
    /// `[fuel °C, kPa a minute]` rows, ascending; no more than `vapour_max_kpa` over the
    /// outside air's. Empty: none.
    #[serde(default)]
    pub vapour: Vec<[f64; 2]>,
    #[serde(default = "d_vapour_max")]
    pub vapour_max_kpa: f64,
    /// The controller's drives: the purge valve opens with its drive; the vent valve is
    /// open when undriven and closes with its drive (`vent_closes` false: the reverse).
    /// Without a drive the purge stays shut and the vent open.
    #[serde(default)]
    pub purge: Option<OutputDrive>,
    #[serde(default)]
    pub vent: Option<OutputDrive>,
    #[serde(default = "d_true")]
    pub vent_closes: bool,
}

fn d_valve_ms() -> f64 {
    20.0
}
fn d_vapour_max() -> f64 {
    5.0
}
fn d_true() -> bool {
    true
}
/// Gas constant of air, kPa·L / (g·K).
const R_AIR: f64 = 0.287;

/// Mass flow through an orifice of `area_mm2` from `up` to `down` kPa (absolute) at
/// `temp_k`, g/s, signed: positive from `up` to `down`. Discharge coefficient 0.6, choked
/// below a pressure ratio of 0.528 [I].
pub fn orifice_gps(area_mm2: f64, up: f64, down: f64, temp_k: f64) -> f64 {
    if area_mm2 <= 0.0 || up == down {
        return 0.0;
    }
    let (hi, lo, sign) = if up > down { (up, down, 1.0) } else { (down, up, -1.0) };
    let dp_kpa = (hi - lo).min(hi * (1.0 - 0.528));
    let rho = hi / (R_AIR * temp_k); // g/L = kg/m³
    // kg/s = Cd · A(m²) · √(2 ρ Δp(Pa)); in g/s.
    sign * 0.6 * area_mm2 * 1e-6 * (2.0 * rho * dp_kpa * 1000.0).sqrt() * 1000.0
}

impl Evap {
    /// The vapour space's pressure after `dt` seconds from `tank` kPa (absolute), with the
    /// valves open by `purge` and `vent` (0–1), the outside air at `baro` kPa and `outside_c`,
    /// the manifold at `manifold` kPa and the fuel at `fuel_c`.
    #[allow(clippy::too_many_arguments)]
    pub fn step(&self, tank: f64, purge: f64, vent: f64, baro: f64, manifold: f64, outside_c: f64, fuel_c: f64, dt: f64) -> f64 {
        let t = outside_c + 273.15;
        let k = R_AIR * t / self.volume_l.max(0.1); // kPa per gram
        let rise = if self.vapour.is_empty() { 0.0 } else { by_first(&self.vapour, fuel_c, 1).max(0.0) / 60.0 };
        let mut p = tank;
        let n = (dt / 0.001).ceil().max(1.0);
        let h = dt / n;
        for _ in 0..n as usize {
            let mut next = p;
            // Each path moves the pressure towards its other side, never past it.
            for (area, other) in [(self.purge_mm2 * purge, manifold), (self.vent_mm2 * vent, baro), (self.leak_mm2, baro)] {
                let dp = -orifice_gps(area, p, other, t) * k * h;
                next += if dp.abs() > (other - p).abs() { other - p } else { dp };
            }
            if next < baro + self.vapour_max_kpa {
                next = (next + rise * h).min(baro + self.vapour_max_kpa);
            }
            p = next;
        }
        p
    }
}

impl Engine {
    /// The EVAP system over `dt` seconds: its valves follow the controller's drives (on
    /// `chip`; without one, at rest: purge shut, vent open), and the vapour space's pressure
    /// moves with them.
    pub(super) fn vent_evap(&mut self, chip: Option<&(impl ChipView + ?Sized)>, until: u64) {
        if let (Some(ev), Some(leak)) = (self.spec.evap.as_mut(), self.controls.evap_leak_mm2) {
            ev.leak_mm2 = leak.max(0.0);
        }
        let Some(ev) = &self.spec.evap else { return };
        let dt = until.saturating_sub(self.at) as f64 / self.cpu_hz;
        let [purge_pin, vent_pin] = &mut self.evap_pins;
        let purge = match (chip, &ev.purge) {
            (Some(c), Some(d)) => d.level(c, purge_pin, until),
            _ => 0.0,
        };
        let driven = match (chip, &ev.vent) {
            (Some(c), Some(d)) => d.level(c, vent_pin, until),
            _ => 0.0,
        };
        let vent = if ev.vent_closes { 1.0 - driven } else { driven };
        let k = if ev.valve_ms > 0.0 { 1.0 - (-dt * 1000.0 / ev.valve_ms).exp() } else { 1.0 };
        self.purge_open += (purge - self.purge_open) * k;
        self.vent_open += (vent - self.vent_open) * k;
        let baro = self.controls.baro_kpa;
        let tank = self.tank_kpa.unwrap_or(baro);
        let manifold = baro * self.manifold_ratio();
        self.tank_kpa = Some(ev.step(tank, self.purge_open, self.vent_open, baro, manifold, self.controls.intake_c, self.controls.fuel_c, dt));
    }

    /// The EVAP system: the vapour space's pressure (kPa, absolute) and its purge and vent
    /// valves' openings (0–1). None without one.
    pub fn evap(&self) -> Option<(f64, f64, f64)> {
        self.spec.evap.as_ref()?;
        Some((self.tank_kpa.unwrap_or(self.controls.baro_kpa), self.purge_open, self.vent_open))
    }
}
