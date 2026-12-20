//! The firmware's injector, spark and fuel-pump outputs, and the burns they make.

use super::{ChipView, Engine, Firing, by_first};

/// Crank degrees a burn pushes its piston over (the expansion stroke) [I].
const BURN_DEG: f64 = 180.0;
const LHV_J_PER_MG: f64 = 44.0; // gasoline, 44 MJ/kg

impl Engine {
    /// The crank angle of `cylinder`'s compression TDC (0..720).
    fn tdc_of(&self, cylinder: u8) -> Option<f64> {
        let n = self.spec.firing_order.len();
        let k = self.spec.firing_order.iter().position(|&c| c == cylinder)?;
        Some((self.spec.tdc + 720.0 * k as f64 / n as f64).rem_euclid(720.0))
    }

    /// Read the firmware's injector, spark and high-pressure pump outputs since last time.
    pub(super) fn read_outputs(&mut self, chip: &(impl ChipView + ?Sized)) {
        let deg_per_cycle = self.rpm * 6.0 / self.cpu_hz;
        let seen = chip.pin_changes(self.pins_read, &mut |cycle, pin, high| {
            if let Some(k) = self.spec.injectors.iter().position(|p| p == pin) {
                if high {
                    self.open[k] = Some(cycle);
                } else if let Some(o) = self.open[k].take() {
                    let ms = (cycle - o) as f64 * 1000.0 / self.cpu_hz;
                    self.inject(k, ms, cycle);
                }
            } else if self.spec.rail.as_ref().is_some_and(|r| r.pump_pin == pin) {
                let a = (self.angle - (self.at.saturating_sub(cycle)) as f64 * deg_per_cycle).rem_euclid(720.0);
                self.pump_solenoid(a, high);
            } else if let Some(k) = self.spec.spark.iter().position(|p| p == pin) {
                if high != self.spec.coil_active_low {
                    self.charging[k] = Some(cycle);
                } else if let Some(from) = self.charging[k].take() {
                    // The angle the spark happened at: back from now. One coil a cylinder: its
                    // own; otherwise the cylinder coming up to TDC.
                    let a = (self.angle - (self.at.saturating_sub(cycle)) as f64 * deg_per_cycle).rem_euclid(720.0);
                    let own = (self.spec.spark.len() == self.spec.firing_order.len()).then_some(k as u8 + 1);
                    let dwell_ms = (cycle - from) as f64 * 1000.0 / self.cpu_hz;
                    self.fire(cycle, a, own, dwell_ms);
                }
            }
        });
        self.pins_read = seen;
    }

    /// A spark in `cylinder` at `advance` degrees before its compression TDC, at `cycle`: it
    /// burns what the cylinder holds.
    pub fn spark(&mut self, cycle: u64, cylinder: u8, advance: f64, dwell_ms: f64) {
        let Some(t) = self.tdc_of(cylinder) else {
            self.log.stray_sparks += 1;
            return;
        };
        self.fire(cycle, (t - advance).rem_euclid(720.0), Some(cylinder), dwell_ms);
    }

    /// A spark at crank angle `a` in cylinder `own` (a coil a cylinder), or else in the
    /// cylinder with compression TDC within the next 135° (1.5 × 720° / cylinders): it burns
    /// what it holds.
    fn fire(&mut self, cycle: u64, a: f64, own: Option<u8>, dwell_ms: f64) {
        let n = self.spec.firing_order.len();
        let window = 720.0 / n.max(1) as f64 * 1.5;
        let mut hit = None;
        if let Some(c) = own
            && let Some(t) = self.tdc_of(c)
        {
            let before = (t - a).rem_euclid(720.0);
            hit = Some((c, if before > 360.0 { before - 720.0 } else { before }));
        }
        for &c in self.spec.firing_order.iter().filter(|_| own.is_none()) {
            if let Some(t) = self.tdc_of(c) {
                let before = (t - a).rem_euclid(720.0);
                let before = if before > 360.0 { before - 720.0 } else { before };
                if before > -20.0 && before < window && hit.is_none_or(|(_, b): (u8, f64)| before.abs() < b.abs()) {
                    hit = Some((c, before));
                }
            }
        }
        let Some((c, advance)) = hit else {
            self.log.stray_sparks += 1;
            return;
        };
        let k = usize::from(c - 1);
        // What the wall gave off since, then the charge: the injected fuel that came straight
        // in (of which a share vaporizes) and the film's vapour.
        let from_film = self.evaporate(k, cycle) + std::mem::take(&mut self.film_vapor[k]);
        let direct = std::mem::take(&mut self.fuel[k]);
        let pulses_ms = std::mem::take(&mut self.pulses[k]);
        let fuel = direct + from_film;
        let air = self.trapped[k].take().unwrap_or_else(|| self.air_per_cylinder());
        // The exhaust's lambda (what an oxygen sensor reads: every bit of fuel, burnt or not)
        // and the burning mixture's (the vapour).
        let lambda = if fuel > 0.0 { air / fuel / 14.7 } else { f64::INFINITY };
        let vapor = direct * self.vapor_share() + from_film;
        let burning = if vapor > 0.0 { air / vapor / 14.7 } else { f64::INFINITY };
        let burns = vapor > 0.0 && (0.6..=1.6).contains(&burning) && self.rpm > 50.0;
        let work = if burns {
            let burnt = vapor.min(air / 14.7);
            let mbt = if self.spec.mbt_by_air.is_empty() { self.spec.mbt_advance } else { by_first(&self.spec.mbt_by_air, air, 1) };
            let off = (advance - mbt) / 45.0;
            let eff = (0.34 * (1.0 - off * off)).max(0.0);
            burnt * LHV_J_PER_MG * eff
        } else {
            0.0
        };
        if burns {
            self.log.combustions += 1;
        } else {
            self.log.misfires += u64::from(fuel > 0.0);
        }
        // The sensors see every firing's exhaust while the engine pumps: a burn's, a misfire's
        // unburnt charge, and in a fuel cut air with what the port film still gives off.
        if burns || self.rpm > 50.0 {
            self.lambda = lambda;
            self.cylinder_lambda[k] = lambda;
            self.store_oxygen(c, air, fuel, lambda);
        }
        if self.log.firings.len() == 2000 {
            self.log.firings.remove(0);
        }
        self.log.firings.push(Firing { cycle, cylinder: c, advance, dwell_ms, fuel_mg: fuel, pulses_ms, air_mg: air, lambda, work_j: work });
        // The work goes into the crank's rotation (unless held at a speed) as the piston goes
        // down: evenly over the next half turn, not at once — the crank's speed ripples as an
        // engine's does, and a speed measured over a firing interval sees no jump.
        if self.controls.hold_rpm.is_none() && work > 0.0 {
            self.burning.push((BURN_DEG, work / BURN_DEG));
        }
    }
}
