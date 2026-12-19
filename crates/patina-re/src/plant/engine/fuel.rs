//! The fuel side: the injectors, a direct injector's rail, the intake ports' wall films, the
//! share of the fuel that vaporizes.

use serde::{Deserialize, Serialize};

use super::{Engine, by_first};

/// A direct-injection fuel rail: the injectors spray into the cylinders at its pressure, so
/// their flow goes with the square root of it (`injector_gps` at `rated_mpa`). The pressure
/// is the one the high-pressure pump holds at the engine's speed, followed with a lag; with
/// the engine stopped, the feed pump's.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rail {
    /// The pressure at which the injectors flow `injector_gps`, MPa.
    pub rated_mpa: f64,
    /// The pressure the pumps hold, [rpm, MPa] rising in rpm (the first row: the engine
    /// stopped, the feed pump alone).
    pub by_rpm: Vec<[f64; 2]>,
    /// How fast the rail's pressure follows, s (a time constant).
    pub tau_s: f64,
}

impl Rail {
    /// The pressure the pumps hold at `rpm`, MPa.
    pub fn held_mpa(&self, rpm: f64) -> f64 {
        if self.by_rpm.is_empty() { self.rated_mpa } else { by_first(&self.by_rpm, rpm, 1) }
    }
}

impl Engine {
    /// An injector pulse of `ms` into cylinder index `k` (cylinder `k + 1`)'s port, ended at
    /// `cycle`: the share the wall takes goes to its film, the rest waits for the intake.
    pub fn inject(&mut self, k: usize, ms: f64, cycle: u64) {
        if k >= self.fuel.len() {
            return;
        }
        let mg = (ms - self.injector_dead_ms()).max(0.0) * self.spec.injector_gps * self.rail_flow();
        let (x, _) = self.film_x_tau();
        // What the wall gave off since the last burn is vapour in the port: it goes in with
        // the next charge.
        let off = self.evaporate(k, cycle);
        self.film_vapor[k] += off;
        self.film[k].0 += mg * x;
        self.fuel[k] += mg * (1.0 - x);
        self.pulses[k].push(ms);
        self.log.injections[k] += 1;
        self.log.injected_mg += mg;
    }

    /// The share of the fuel reaching the cylinder that burns now ([`EngineSpec::fuel_vapor`](super::EngineSpec::fuel_vapor)).
    pub fn vapor_share(&self) -> f64 {
        let rows = &self.spec.fuel_vapor;
        if rows.is_empty() {
            return 1.0;
        }
        let t = self.port_c();
        let crank = self.spec.starter.1.max(1.0);
        let run = ((self.rpm - crank) / (0.5 * crank)).clamp(0.0, 1.0);
        (by_first(rows, t, 1) * (1.0 - run) + by_first(rows, t, 2) * run).clamp(0.0, 1.0)
    }

    /// The wall film's X (share of an injection it takes) and τ (s) now.
    fn film_x_tau(&self) -> (f64, f64) {
        let rows = &self.spec.fuel_film;
        if rows.is_empty() {
            return (0.0, 0.0);
        }
        let t = self.port_c();
        let (x, tau) = (by_first(rows, t, 1), by_first(rows, t, 2));
        let (fx, ft) = match self.spec.fuel_film_map.as_slice() {
            [] => (1.0, 1.0),
            m => {
                let r = self.manifold_ratio();
                (by_first(m, r, 1), by_first(m, r, 2))
            }
        };
        ((x * fx).clamp(0.0, 1.0), (tau * ft).max(0.0))
    }

    /// The intake ports' wall temperature, °C: the coolant's, followed with a lag of
    /// `PORT_TAU_S` (a slider moved from cold to hot does not flash a cold engine's film off).
    pub fn port_c(&self) -> f64 {
        self.port_c.unwrap_or(self.controls.coolant_c)
    }

    /// Cylinder `k`'s film evaporates up to `cycle`; what came off goes into its charge.
    /// Returns it (mg).
    pub(super) fn evaporate(&mut self, k: usize, cycle: u64) -> f64 {
        let (_, tau) = self.film_x_tau();
        let (mass, since) = self.film[k];
        let dt = cycle.saturating_sub(since) as f64 / self.cpu_hz;
        let off = if tau > 0.0 { mass * (1.0 - (-dt / tau).exp()) } else { mass };
        self.film[k] = (mass - off, cycle.max(since));
        off
    }

    /// The port wall films, mg per cylinder.
    pub fn film_mg(&self) -> Vec<f64> {
        self.film.iter().map(|f| f.0).collect()
    }

    /// The injectors' flow now over `injector_gps`: 1 without a rail, else the square root of
    /// the rail's pressure over the rated one.
    fn rail_flow(&self) -> f64 {
        match &self.spec.rail {
            Some(r) if r.rated_mpa > 0.0 => (self.rail_mpa.max(0.0) / r.rated_mpa).sqrt(),
            _ => 1.0,
        }
    }

    /// The rail's pressure follows what the pumps hold over `dt_s`.
    pub(super) fn pressurize(&mut self, dt_s: f64) {
        let Some(r) = &self.spec.rail else { return };
        let held = r.held_mpa(self.rpm);
        let k = if r.tau_s > 0.0 { 1.0 - (-dt_s / r.tau_s).exp() } else { 1.0 };
        self.rail_mpa += (held - self.rail_mpa) * k;
    }

    /// The time the injectors take to open now, ms ([`EngineSpec::injector_dead`](super::EngineSpec::injector_dead) at the
    /// supply voltage).
    pub fn injector_dead_ms(&self) -> f64 {
        if self.spec.injector_dead.is_empty() { self.spec.injector_dead_ms } else { by_first(&self.spec.injector_dead, self.supply_v(), 1) }
    }
}
