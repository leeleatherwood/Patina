//! The air side: the throttle plate, the manifold, the cylinders' charge and the air flow meter.

use super::Engine;

/// The volumetric efficiency the throttle's flow is scaled against (so a plate opening
/// passes the same air whatever the engine's own efficiency).
const REFERENCE_VE: f64 = 0.9;
/// How fast the intake ports' walls follow the coolant's temperature, s [I].
const PORT_TAU_S: f64 = 20.0;
const AIR_DENSITY_MG_PER_L: f64 = 1184.0;

impl Engine {
    /// Air drawn into one cylinder per intake stroke, mg: a throttle-limited manifold.
    pub(super) fn air_per_cylinder(&self) -> f64 {
        if self.rpm < 50.0 {
            return 0.0;
        }
        let n = self.spec.firing_order.len().max(1) as f64;
        let swept = self.spec.displacement_l / n * AIR_DENSITY_MG_PER_L;
        let m = self.manifold_ratio();
        swept * self.ve(m) * m
    }

    /// The volumetric efficiency now, with the manifold at `m` (and the intake valves at
    /// their lift).
    fn ve(&self, m: f64) -> f64 {
        let ve = match &self.spec.volumetric_map {
            Some(map) => map.at(self.rpm, m),
            None => self.spec.volumetric_efficiency,
        };
        match &self.spec.valve_lift {
            Some(v) if !v.breathing.is_empty() => ve * super::by_first(&v.breathing, self.lift, 1),
            _ => ve,
        }
    }

    /// Manifold pressure over the outside air's, 0–1 (1 with the engine stopped): the
    /// manifold's own with a volume, else where the throttle's flow meets the engine's.
    pub(super) fn manifold_ratio(&self) -> f64 {
        if self.spec.manifold_l > 0.0 {
            return self.manifold;
        }
        if self.rpm < 50.0 {
            return 1.0;
        }
        // Bisection: the throttle passes `through(m)`, the engine draws m × demand.
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..30 {
            let m = 0.5 * (lo + hi);
            if self.through(m) > m * self.demand(m) { lo = m } else { hi = m }
        }
        lo
    }

    /// The engine's demand with the manifold at `m`: what it would draw at atmospheric
    /// pressure with its efficiency there, as a fraction of the reference flow
    /// ([`Engine::full_flow_gps`]: 6000 rpm at [`REFERENCE_VE`]).
    fn demand(&self, m: f64) -> f64 {
        let ve = self.ve(m) / REFERENCE_VE;
        if self.spec.manifold_l > 0.0 && self.rpm < 50.0 { 0.0 } else { (self.rpm / 6000.0).max(0.02) * ve }
    }

    /// The throttle's flow with the manifold at `m`, as a fraction of the engine's at 6000 rpm
    /// with the manifold at atmospheric pressure.
    fn through(&self, m: f64) -> f64 {
        // Capacity against opening, fitted to what the VK56DE ECM itself expects (its air flow
        // plausibility check, P0101: measured over expected air, 0xFFFF2C4A) from 650 to
        // 4000 rpm and 5 to 35 % open: within 0.8–1.1 of it (its window is 0.6–1.4 at idle,
        // 0.8–1.2 above). Choked up to m = 0.528, less as m nears 1.
        let p = self.plate.clamp(0.0, 1.0);
        let capacity = (0.005 + p * (0.45 + 2.0 * p)).min(1.0);
        if m <= 0.528 { capacity } else { capacity * (1.0 - ((m - 0.528) / 0.472).powi(2)).max(0.0).sqrt() }
    }

    /// The air flow the throttle's capacity is a share of: the engine's at 6000 rpm with the
    /// manifold at atmospheric pressure and a volumetric efficiency of [`REFERENCE_VE`], g/s.
    fn full_flow_gps(&self) -> f64 {
        self.spec.displacement_l * AIR_DENSITY_MG_PER_L * REFERENCE_VE * 6000.0 / 120.0 / 1000.0
    }

    /// Fill or empty the manifold for `dt` seconds: what the throttle passes less what the
    /// cylinders draw.
    fn fill_manifold(&mut self, dt: f64) {
        if self.spec.manifold_l <= 0.0 {
            return;
        }
        let mass_g = self.spec.manifold_l * AIR_DENSITY_MG_PER_L / 1000.0;
        let k = self.full_flow_gps() / mass_g;
        let n = (dt / 0.000_25).ceil().max(1.0);
        let h = dt / n;
        for _ in 0..n as usize {
            let m = self.manifold;
            self.manifold = (m + (self.through(m) - m * self.demand(m)) * k * h).clamp(0.0, 1.0);
        }
    }

    /// The torque the pistons lose drawing air through the throttle, N·m: the manifold's
    /// depression over the swept volume, every two turns (pumping mean effective pressure
    /// taken as outside air − manifold pressure).
    pub fn pumping_nm(&self) -> f64 {
        if self.rpm <= 0.0 {
            return 0.0;
        }
        let depression_pa = self.controls.baro_kpa * 1000.0 * (1.0 - self.manifold_ratio());
        depression_pa * self.spec.displacement_l / 1000.0 / (4.0 * std::f64::consts::PI)
    }

    /// Air mass flow, g/s.
    pub fn maf_gps(&self) -> f64 {
        if self.spec.manifold_l > 0.0 {
            // The meter sits ahead of the throttle: it reads what the plate passes.
            return if self.rpm < 50.0 && self.manifold >= 1.0 { 0.0 } else { self.through(self.manifold) * self.full_flow_gps() };
        }
        let n = self.spec.firing_order.len() as f64;
        self.air_per_cylinder() * n * self.rpm / 120.0 / 1000.0
    }

    /// The air side over the step to `until`: the plate (where the motor's `duty` puts it,
    /// or the driver's throttle), the manifold, the ports' temperature.
    pub(super) fn breathe(&mut self, until: u64, duty: Option<f64>) {
        let dt = (until - self.at) as f64 / self.cpu_hz;
        (self.plate, self.plate_rate) = match (&self.spec.throttle_motor, duty) {
            (Some(m), Some(d)) => m.advance(self.plate, self.plate_rate, d, dt * 1000.0),
            _ => match self.driven_plate {
                Some(p) => (p.clamp(0.0, 1.0), 0.0),
                None => {
                    let b = self.spec.idle_bypass.clamp(0.0, 1.0);
                    (b + (1.0 - b) * self.controls.throttle.clamp(0.0, 1.0), 0.0)
                }
            },
        };
        self.fill_manifold(dt);
        let c = self.controls.coolant_c;
        // A stopped engine's ports sit at the coolant's temperature; a turning one's follow it.
        self.port_c = Some(match self.port_c {
            Some(p) if self.rpm > 0.0 => p + (c - p) * (1.0 - (-dt / PORT_TAU_S).exp()),
            _ => c,
        });
    }
}
