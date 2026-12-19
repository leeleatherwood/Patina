//! The catalytic converters: oxygen stores between the exhaust and the sensors after them.

use serde::{Deserialize, Serialize};

use super::Engine;

/// A catalytic converter as an oxygen store: lean exhaust fills it, rich exhaust empties it,
/// and the gas after it stays near stoichiometric while it can do either. Full, lean exhaust
/// passes through; empty, rich exhaust does.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalyst {
    /// The cylinders whose exhaust goes through it.
    pub cylinders: Vec<u8>,
    /// Oxygen it can store, mg.
    pub osc_mg: f64,
    /// The lambda after it while it is buffering: (empty, full), in between by its fill.
    pub buffered: (f64, f64),
}

/// Mass share of oxygen in air.
const AIR_O2: f64 = 0.231;

impl Catalyst {
    /// One firing's exhaust (`air_mg`, `fuel_mg`, its `lambda`) through the catalyst holding
    /// `stored` mg of oxygen: the oxygen it brings over stoichiometric (or takes, rich) stored
    /// up to the capacity. Gives the oxygen stored after it and the lambda after the catalyst:
    /// buffered while it could take it all, the exhaust's own once it cannot.
    pub fn pass(&self, stored: f64, air_mg: f64, fuel_mg: f64, lambda: f64) -> (f64, f64) {
        let s = stored + AIR_O2 * (air_mg - 14.7 * fuel_mg);
        let kept = s.clamp(0.0, self.osc_mg);
        let after = if s >= self.osc_mg && lambda > 1.0 || s <= 0.0 && lambda < 1.0 {
            lambda
        } else {
            let fill = kept / self.osc_mg.max(1e-9);
            self.buffered.0 + fill * (self.buffered.1 - self.buffered.0)
        };
        (kept, after)
    }
}

impl Engine {
    /// A firing's exhaust through the catalysts its cylinder feeds: the oxygen it brings over
    /// (or takes, rich) stored up to the catalyst's capacity; what the store cannot take passes.
    pub(super) fn store_oxygen(&mut self, cylinder: u8, air: f64, fuel: f64, lambda: f64) {
        for (i, cat) in self.spec.catalysts.iter().enumerate() {
            if !cat.cylinders.contains(&cylinder) {
                continue;
            }
            (self.stored[i], self.post_lambda[i]) = cat.pass(self.stored[i], air, fuel, lambda);
        }
    }

    /// Oxygen stored in each catalyst, mg.
    pub fn stored_oxygen(&self) -> &[f64] {
        &self.stored
    }
}
