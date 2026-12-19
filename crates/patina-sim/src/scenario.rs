//! Canned drive scenarios and their summaries.

use patina_core::Millis;

use crate::{EcmStats, ShiftEvent, Simulation};

/// What a run produced, for assertions and reports.
#[derive(Debug, Clone)]
pub struct RunSummary {
    /// How long the run lasted, ms.
    pub duration_ms: Millis,
    /// The highest road speed reached, mph.
    pub top_speed_mph: f64,
    /// The gear at the end.
    pub final_gear: u8,
    /// The highest gear a shift went to (1 when it never shifted).
    pub highest_gear: u8,
    /// Every shift, oldest first.
    pub shifts: Vec<ShiftEvent>,
    /// How many of the shifts were upshifts.
    pub upshifts: usize,
    /// Trouble codes the ECM set.
    pub ecm_dtcs: Vec<String>,
    /// Faults the TCU set.
    pub tcu_faults: Vec<String>,
    /// The gearbox ended in limp mode.
    pub tcu_limp: bool,
    /// What the ECM saw and did.
    pub ecm: EcmStats,
}

/// What `sim` has produced so far.
pub fn summarize(sim: &Simulation) -> RunSummary {
    let shifts = sim.gearbox.shifts.clone();
    RunSummary {
        duration_ms: sim.now,
        top_speed_mph: sim.top_speed_mps * 2.236_936,
        final_gear: sim.gearbox.gear(),
        highest_gear: shifts.iter().map(|s| s.to).max().unwrap_or(1),
        upshifts: shifts.iter().filter(|s| s.is_upshift()).count(),
        shifts,
        ecm_dtcs: sim.ecm.dtcs().iter().cloned().collect(),
        tcu_faults: sim.tcu.faults().iter().cloned().collect(),
        tcu_limp: sim.gearbox.in_limp(),
        ecm: sim.ecm.stats().clone(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Launch,
    Cruise,
    Brake,
    Settle,
    Done,
}

/// Full-throttle launch to 75 mph (30 s limit), light-throttle cruise for 15 s (the box
/// climbs to top gear), a firm 3 m/s² stop, then 2 s stationary.
///
/// A step-by-step driver, so the drive can be run to completion ([`launch_and_cruise`]) or
/// streamed one millisecond at a time (e.g. as a simulated CAN channel).
#[derive(Debug, Clone)]
pub struct LaunchAndCruise {
    phase: Phase,
    since: Millis,
}

impl Default for LaunchAndCruise {
    fn default() -> Self {
        Self::new()
    }
}

impl LaunchAndCruise {
    /// The drive, at its start (the launch).
    pub fn new() -> Self {
        Self { phase: Phase::Launch, since: 0 }
    }

    /// Set the controls for the next step. Returns `false` once the drive is over.
    pub fn update(&mut self, sim: &mut Simulation) -> bool {
        loop {
            let elapsed = sim.now - self.since;
            let next = match self.phase {
                Phase::Launch => {
                    sim.set_pedal(100.0);
                    (sim.vehicle.speed_mph() >= 75.0 || elapsed >= 30_000).then_some(Phase::Cruise)
                }
                Phase::Cruise => {
                    sim.set_pedal(3.0);
                    (elapsed >= 15_000).then_some(Phase::Brake)
                }
                Phase::Brake => {
                    sim.set_pedal(0.0);
                    sim.set_brake(3.0);
                    (sim.vehicle.speed_mps < 0.05 || elapsed >= 60_000).then_some(Phase::Settle)
                }
                Phase::Settle => {
                    sim.set_brake(0.0);
                    (elapsed >= 2_000).then_some(Phase::Done)
                }
                Phase::Done => return false,
            };
            match next {
                Some(p) => {
                    self.phase = p;
                    self.since = sim.now;
                }
                None => return true,
            }
        }
    }
}

/// Run [`LaunchAndCruise`] to completion.
pub fn launch_and_cruise(sim: &mut Simulation) -> RunSummary {
    let mut driver = LaunchAndCruise::new();
    while driver.update(sim) {
        sim.step();
    }
    summarize(sim)
}
