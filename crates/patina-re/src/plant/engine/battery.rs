//! The battery and the supply the controller sees: the alternator, the starter's draw, the loads.

use super::Engine;

/// The loads the battery supplies with the engine stopped (the controllers, the fuel pump), A
/// [I].
const STOPPED_LOADS_A: f64 = 6.0;
/// Engine speed above which the alternator charges, rpm [I].
const ALTERNATOR_RPM: f64 = 400.0;

impl Engine {
    /// Battery current, A: the alternator's charge while the engine turns, the loads' draw
    /// when it does not, and a ripple from loads switching (injectors and coils at the
    /// firing rate, slower ones such as fans and lamps), as a current sensor sees it.
    pub(super) fn battery_current(&self) -> f64 {
        let t = self.at as f64 / self.cpu_hz;
        let base = if self.charging() { self.controls.battery_a } else { -STOPPED_LOADS_A - self.starter_draw() };
        let firing = self.rpm / 120.0 * self.spec.firing_order.len() as f64;
        let ripple = 0.6 * (std::f64::consts::TAU * firing * t).sin() + 0.4 * (std::f64::consts::TAU * 1.7 * t).sin();
        base + self.controls.battery_ripple_a * ripple
    }

    /// The alternator charges: the engine runs (above cranking speed).
    fn charging(&self) -> bool {
        self.rpm > ALTERNATOR_RPM
    }

    /// The starter's current, A, while it is engaged.
    fn starter_draw(&self) -> f64 {
        if self.controls.starter && self.controls.hold_rpm.is_none() { self.spec.starter_a } else { 0.0 }
    }

    /// The supply voltage the controller sees: the charging voltage with the engine running;
    /// else the battery's own, less what the starter and the loads pull through its resistance.
    pub fn supply_v(&self) -> f64 {
        if self.charging() {
            self.controls.battery_v
        } else {
            self.controls.battery_rest_v - (self.starter_draw() + STOPPED_LOADS_A) * self.controls.battery_ohm
        }
    }
}
