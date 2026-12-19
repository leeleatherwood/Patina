//! The fuel side: the injectors, the intake ports' wall films, the share of the fuel that vaporizes.

use super::{Engine, by_first};

impl Engine {
    /// An injector pulse of `ms` into cylinder index `k` (cylinder `k + 1`)'s port, ended at
    /// `cycle`: the share the wall takes goes to its film, the rest waits for the intake.
    pub fn inject(&mut self, k: usize, ms: f64, cycle: u64) {
        if k >= self.fuel.len() {
            return;
        }
        let mg = (ms - self.injector_dead_ms()).max(0.0) * self.spec.injector_gps;
        let (x, _) = self.film_x_tau();
        // What the wall gave off since the last burn is vapour in the port: it goes in with
        // the next charge.
        let off = self.evaporate(k, cycle);
        self.film_vapor[k] += off;
        self.film[k].0 += mg * x;
        self.fuel[k] += mg * (1.0 - x);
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

    /// The time the injectors take to open now, ms ([`EngineSpec::injector_dead`](super::EngineSpec::injector_dead) at the
    /// supply voltage).
    pub fn injector_dead_ms(&self) -> f64 {
        if self.spec.injector_dead.is_empty() { self.spec.injector_dead_ms } else { by_first(&self.spec.injector_dead, self.supply_v(), 1) }
    }
}
