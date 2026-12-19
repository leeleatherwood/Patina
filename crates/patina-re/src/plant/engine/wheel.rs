//! The toothed wheels: their edges on the timer inputs, turned by the cam phasers.

use serde::{Deserialize, Serialize};

use super::{ChipView, Engine};

/// A toothed wheel: `positions` equally spaced tooth positions per turn, the listed ones
/// without a tooth, or teeth at the angles in `at`; each tooth a pulse `width` degrees wide
/// (of this wheel's turn; per tooth with `widths`), its rising edge at its position.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wheel {
    /// The timer input it is wired to ("TIA0", "TI4C", ...).
    pub input: String,
    pub positions: u32,
    #[serde(default)]
    pub missing: Vec<u32>,
    /// Or teeth at given angles (degrees of this wheel's turn), each `width` wide.
    #[serde(default)]
    pub at: Vec<f64>,
    pub width: f64,
    /// Per-tooth widths, in the order of the teeth (empty: all `width`).
    #[serde(default)]
    pub widths: Vec<f64>,
    /// Turns per crank turn: 1 for the crank, 0.5 for a cam.
    pub ratio: f64,
    /// Angle of the wheel's position 0 at crank angle 0 (degrees of the wheel).
    #[serde(default)]
    pub offset: f64,
}

impl Wheel {
    /// Edges as (crank angle in 0..720, rising).
    pub fn edges(&self) -> Vec<(f64, bool)> {
        self.edges_turned(0.0)
    }

    /// Edges with the wheel turned `extra` of its degrees from its `offset` (a cam phaser).
    fn edges_turned(&self, extra: f64) -> Vec<(f64, bool)> {
        let mut teeth: Vec<f64> = if self.at.is_empty() {
            (0..self.positions).filter(|p| !self.missing.contains(p)).map(|p| 360.0 * f64::from(p) / f64::from(self.positions)).collect()
        } else {
            self.at.clone()
        };
        let widths: Vec<f64> = (0..teeth.len()).map(|k| self.widths.get(k).copied().unwrap_or(self.width)).collect();
        teeth.iter_mut().for_each(|a| *a = (*a + self.offset + extra).rem_euclid(360.0));
        let turns = (2.0 * self.ratio).round().max(1.0) as u32; // wheel turns in 720° of crank
        let per = 360.0 / self.ratio;
        let mut out = Vec::new();
        for turn in 0..turns {
            for (&a, &w) in teeth.iter().zip(&widths) {
                for (d, rising) in [(0.0, true), (w, false)] {
                    out.push((((a + d) / self.ratio + f64::from(turn) * per).rem_euclid(720.0), rising));
                }
            }
        }
        out
    }
}

impl Engine {
    /// Move the cam phasers by their solenoids' duties; rebuild the edges when one has moved
    /// more than a tenth of a degree.
    pub(super) fn turn_phasers(&mut self, chip: &(impl ChipView + ?Sized), dt_ms: f64) {
        if self.phases.is_empty() {
            return;
        }
        for (k, p) in self.spec.phasers.iter().enumerate() {
            let d = p.duty(chip);
            self.phases[k].1 = p.step(self.phases[k].1, d, self.rpm, dt_ms);
        }
        if self.phases.iter().zip(&self.built_phases).all(|(a, b)| (a.1 - b).abs() < 0.1) {
            return;
        }
        let mut edges = Vec::new();
        for (i, w) in self.spec.wheels.iter().enumerate() {
            let extra: f64 = self.phases.iter().zip(&self.spec.phasers).filter(|(p, _)| p.0 == i).map(|(p, ph)| p.1 * ph.direction).sum();
            let input = self.wheel_inputs[i];
            edges.extend(w.edges_turned(extra).into_iter().map(|(a, r)| (a, input, r)));
        }
        edges.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.edges = edges;
        self.built_phases = self.phases.iter().map(|p| p.1).collect();
    }

    /// The cam phasers' advance now, crank degrees (in the order of `spec.phasers`).
    pub fn phases(&self) -> Vec<f64> {
        self.phases.iter().map(|p| p.1).collect()
    }
}
