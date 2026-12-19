//! Engine model: torque from pedal and the definition's full-load curve.

use patina_defs::EngineDef;

/// An engine built from its definition: crank speed, pedal, and the torque it makes [I].
pub struct EngineModel {
    /// The engine definition: idle and redline speeds, full-load curve, idle and overrun torque.
    pub(crate) def: EngineDef,
    /// Crankshaft speed, rpm. Set by the simulation's mechanical coupling.
    pub(crate) rpm: f64,
    pedal_pct: f64,
    /// Torque actually produced (after any ECM intervention), N·m.
    pub(crate) torque_actual: f64,
}

impl EngineModel {
    /// The engine of `def`, at idle speed, pedal up, making no torque.
    pub fn new(def: EngineDef) -> Self {
        Self { rpm: def.idle_rpm, def, pedal_pct: 0.0, torque_actual: 0.0 }
    }

    /// Set the pedal, %, clamped to 0–100.
    pub fn set_pedal(&mut self, pct: f64) {
        self.pedal_pct = pct.clamp(0.0, 100.0);
    }

    /// The pedal, %.
    pub fn pedal(&self) -> f64 {
        self.pedal_pct
    }

    /// Driver-demand torque: zero at the rev limiter, a share of full load with the pedal
    /// down, idle torque near idle, engine braking above it.
    pub fn demand(&self) -> f64 {
        let d = &self.def;
        if self.rpm >= d.redline_rpm {
            0.0
        } else if self.pedal_pct > 0.5 {
            d.full_load_torque(self.rpm) * self.pedal_pct / 100.0
        } else if self.rpm < d.idle_rpm + 300.0 {
            d.idle_torque_nm
        } else {
            d.overrun_torque_nm
        }
    }
}
