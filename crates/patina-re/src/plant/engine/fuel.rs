//! The fuel side: the injectors, a direct injector's rail, the intake ports' wall films, the
//! share of the fuel that vaporizes.

use serde::{Deserialize, Serialize};

use super::{Engine, by_first};

/// Gasoline's density, mg per mm³.
const FUEL_MG_PER_MM3: f64 = 0.74;

/// A direct-injection fuel rail: the injectors spray into the cylinders at its pressure, so
/// their flow goes with the square root of it (`injector_gps` at `rated_mpa`). Its pressure is
/// the fuel in it against its stiffness: each injection takes fuel out, each stroke of the
/// high-pressure pump puts some in, a cm³ moving it by `bulk_mpa / volume_cc`. It never falls
/// below the feed pump's pressure (the pump's inlet lets the feed in) nor rises above the
/// relief valve's.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rail {
    /// The pressure at which the injectors flow `injector_gps`, MPa.
    pub rated_mpa: f64,
    /// The feed pump's pressure, MPa: the rail's with the engine stopped.
    pub feed_mpa: f64,
    /// Where the relief valve opens, MPa.
    pub relief_mpa: f64,
    /// The fuel under pressure, cm³ (rails, lines and the pump's chamber), and the fuel's
    /// bulk modulus, MPa.
    pub volume_cc: f64,
    pub bulk_mpa: f64,
    pub pump: Pump,
    /// The controller's output driving the pump's solenoid (from its wiring): high while
    /// energized.
    #[serde(default)]
    pub pump_pin: String,
}

/// A cam-driven high-pressure pump with a spill valve (a gasoline direct-injection pump): its
/// plunger rides lobes on a cam turning at half the crank's speed. Left alone, the valve closes
/// as the plunger starts up and the whole stroke goes into the rail. The controller's solenoid,
/// energized, holds the valve open: while it does, the rising plunger pushes fuel back to the
/// feed, and only the travel left after it lets go reaches the rail. Held through the whole
/// rise, the stroke delivers nothing. Once closed under pressure the valve stays closed to the
/// top of the stroke, energized or not. Before any of it reaches the rail, the fuel shut in the
/// chamber (its dead volume and the travel left) is squeezed from the feed's pressure to the
/// rail's: so much less is delivered, more at a higher rail pressure.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pump {
    /// Lobes on its cam: strokes in a 720° cycle.
    pub lobes: u32,
    /// Crank angle (the wheels' frame) at which a plunger is at the bottom of a stroke and
    /// starts to rise; the others follow every 720° / `lobes`.
    pub bdc: f64,
    /// A whole stroke's fuel, mm³.
    pub stroke_mm3: f64,
    /// The chamber's volume with the plunger at the top, cm³.
    pub dead_cc: f64,
}

impl Pump {
    /// Crank degrees from one stroke to the next.
    fn period(&self) -> f64 {
        720.0 / f64::from(self.lobes.max(1))
    }

    /// The plunger's travel left at crank angle `a` on its way up, 0–1 (a cosine lift over
    /// the rising half of each lobe); None on its way down.
    pub fn left(&self, a: f64) -> Option<f64> {
        let rise = self.period() / 2.0;
        let into = (a - self.bdc).rem_euclid(self.period());
        (into < rise).then(|| (1.0 + (std::f64::consts::PI * into / rise).cos()) / 2.0)
    }

    /// The tops of the strokes in crank angles (`from`, `to`], `to` unwrapped past `from`.
    fn tops(&self, from: f64, to: f64) -> impl Iterator<Item = f64> {
        let p = self.period();
        let first = ((from - self.bdc - p / 2.0) / p).floor() + 1.0;
        let bdc = self.bdc;
        (0..).map(move |k| bdc + p / 2.0 + (first + f64::from(k)) * p).take_while(move |&a| a <= to)
    }
}

impl Rail {
    /// The fuel a stroke delivers at rail pressure `mpa` with `left` of its travel to go when
    /// the valve closed, mm³: what is shut in squeezed to the rail's pressure first.
    fn delivered(&self, left: f64, mpa: f64) -> f64 {
        let shut = self.pump.dead_cc * 1000.0 + left * self.pump.stroke_mm3;
        let squeeze = if self.bulk_mpa > 0.0 { (mpa - self.feed_mpa).max(0.0) / self.bulk_mpa } else { 0.0 };
        (left * self.pump.stroke_mm3 - shut * squeeze).max(0.0)
    }

    /// The pressure change of `mm3` more fuel in the rail, MPa.
    fn mpa_per(&self, mm3: f64) -> f64 {
        if self.volume_cc > 0.0 { mm3 / 1000.0 * self.bulk_mpa / self.volume_cc } else { 0.0 }
    }

    /// The pressure after `mm3` more fuel (negative: taken out) from `mpa`, MPa.
    fn after(&self, mpa: f64, mm3: f64) -> f64 {
        (mpa + self.mpa_per(mm3)).clamp(self.feed_mpa, self.relief_mpa.max(self.feed_mpa))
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
        if let Some(r) = &self.spec.rail {
            self.rail_mpa = r.after(self.rail_mpa, -mg / FUEL_MG_PER_MM3);
        }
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

    /// The pump's solenoid energized (`held`) or let go at crank angle `a`. Energized on the
    /// plunger's way down, it keeps the next stroke spilling; let go while a stroke spills,
    /// the travel left from there is delivered.
    pub(super) fn pump_solenoid(&mut self, a: f64, held: bool) {
        let Some(r) = &self.spec.rail else { return };
        let left = r.pump.left(a);
        if held {
            if left.is_none() {
                self.pump_closed = None;
            }
        } else if self.pump_closed.is_none() {
            self.pump_closed = Some(left.unwrap_or(1.0));
        }
        self.pump_held = held;
    }

    /// The pump's strokes topping out over crank angles (`from`, `to`]: each delivers what
    /// it had left when its valve closed, and the next begins closed unless the solenoid is
    /// holding it open.
    pub(super) fn pump_strokes(&mut self, from: f64, to: f64) {
        let Some(r) = &self.spec.rail else { return };
        let tops = r.pump.tops(from, to).count();
        for _ in 0..tops {
            let share = self.pump_closed.unwrap_or(0.0);
            self.pump_share = share;
            if let Some(r) = &self.spec.rail {
                self.rail_mpa = r.after(self.rail_mpa, r.delivered(share, self.rail_mpa));
            }
            self.pump_closed = (!self.pump_held).then_some(1.0);
        }
    }

    /// The time the injectors take to open now, ms ([`EngineSpec::injector_dead`](super::EngineSpec::injector_dead) at the
    /// supply voltage).
    pub fn injector_dead_ms(&self) -> f64 {
        if self.spec.injector_dead.is_empty() { self.spec.injector_dead_ms } else { by_first(&self.spec.injector_dead, self.supply_v(), 1) }
    }
}
