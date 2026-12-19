//! Gearbox model and generic shift logic, from a transmission definition.
//!
//! Upshift when turbine speed passes a pedal-dependent point; downshift with hysteresis;
//! ratio blends linearly through a shift; a torque reduction is requested through the middle
//! half of each upshift. All of it is driven by the definition's `[shift]` calibration.

use patina_core::{GearReport, GearState, Millis};
use patina_defs::{ShiftCalibration, TransmissionDef};

use crate::GearboxSnapshot;

/// The range the selector chooses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Range {
    /// Park: no drive to the wheels.
    Park,
    /// Reverse.
    Reverse,
    /// Neutral: no drive to the wheels.
    Neutral,
    /// A forward range; the gearbox chooses the gear.
    Drive,
}

impl Range {
    /// The range a selector position stands for: P, R, N; anything else (D, 3, 2, 1, L) is a
    /// drive range.
    pub fn from_lever(lever: &str) -> Range {
        match lever {
            "P" => Range::Park,
            "R" => Range::Reverse,
            "N" => Range::Neutral,
            _ => Range::Drive,
        }
    }

    /// The selector letter it stands for.
    pub fn letter(self) -> &'static str {
        match self {
            Range::Park => "P",
            Range::Reverse => "R",
            Range::Neutral => "N",
            Range::Drive => "D",
        }
    }
}

/// A shift the gearbox started.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShiftEvent {
    /// When the shift started, ms of simulation time.
    pub start_ms: Millis,
    /// The gear it left.
    pub from: u8,
    /// The gear it went to.
    pub to: u8,
    /// Gears as reported on the bus at the start of the shift.
    pub reported_from: GearState,
    /// The target gear as reported on the bus at the start of the shift.
    pub reported_to: GearState,
    /// Torque reduction requested during the shift (0 for downshifts).
    pub cut_requested: f64,
}

impl ShiftEvent {
    /// It went to a higher gear.
    pub fn is_upshift(&self) -> bool {
        self.to > self.from
    }
}

#[derive(Debug, Clone, Copy)]
struct Shift {
    from: u8,
    to: u8,
    start: Millis,
}

/// An automatic gearbox built from a transmission definition, with the generic shift logic
/// its `[shift]` calibration drives [I].
#[derive(Clone)]
pub struct Gearbox {
    /// The transmission definition: ratios, converter, shift calibration.
    pub def: TransmissionDef,
    /// The definition's behaviour calibration.
    cal: ShiftCalibration,
    /// How gears are reported on the bus: true gears, or virtual gears up to a cap.
    pub report: GearReport,
    range: Range,
    gear: u8,
    shift: Option<Shift>,
    ratio_now: f64,
    output_rpm: f64,
    pedal_seen: f64,
    limp: bool,
    torque_request: f64,
    /// Every shift started so far, oldest first.
    pub shifts: Vec<ShiftEvent>,
}

impl Gearbox {
    /// The gearbox of `def`, which must have a behaviour calibration (`[shift]`).
    pub fn new(def: TransmissionDef, report: GearReport) -> Result<Self, String> {
        let ratio_now = def.ratio(1);
        let cal = def.shift.clone().ok_or_else(|| format!("transmission '{}' has no [shift]: no behaviour calibration to simulate it with", def.id))?;
        Ok(Self {
            def,
            cal,
            report,
            range: Range::Drive,
            gear: 1,
            shift: None,
            ratio_now,
            output_rpm: 0.0,
            pedal_seen: 0.0,
            limp: false,
            torque_request: 0.0,
            shifts: Vec::new(),
        })
    }

    /// The current gear (during a shift, the one it is leaving).
    pub fn gear(&self) -> u8 {
        self.gear
    }

    /// The selected range.
    pub fn range(&self) -> Range {
        self.range
    }

    /// Select `range`; a shift under way is abandoned.
    pub fn set_range(&mut self, range: Range) {
        self.range = range;
        self.shift = None;
    }

    /// A shift is under way.
    pub fn is_shifting(&self) -> bool {
        self.shift.is_some()
    }

    /// Limp mode has latched: fixed gear, no shifting, no lock-up.
    pub fn in_limp(&self) -> bool {
        self.limp
    }

    /// Current input/output ratio (0 when not in Drive). Blends during a shift.
    pub fn ratio(&self) -> f64 {
        if self.range == Range::Drive { self.ratio_now } else { 0.0 }
    }

    /// Set by the simulation's mechanical coupling.
    pub fn set_output_rpm(&mut self, rpm: f64) {
        self.output_rpm = rpm.max(0.0);
    }

    /// Output-shaft speed, rpm.
    pub fn output_rpm(&self) -> f64 {
        self.output_rpm
    }

    /// Turbine speed, rpm: output speed times the current ratio (0 out of Drive).
    pub fn turbine_rpm(&self) -> f64 {
        self.output_rpm * self.ratio()
    }

    /// The converter is locked up: in Drive, not limping or shifting, in a lock-up gear and above
    /// the calibration's turbine speed.
    pub fn converter_locked(&self) -> bool {
        self.range == Range::Drive
            && !self.limp
            && self.shift.is_none()
            && self.gear >= self.cal.lockup_from_gear
            && self.turbine_rpm() > self.cal.lockup_min_turbine_rpm
    }

    /// (target, engaged) as reported on the bus.
    pub fn reported(&self) -> (GearState, GearState) {
        match self.range {
            Range::Park | Range::Neutral => (GearState::ParkNeutral, GearState::ParkNeutral),
            Range::Reverse => (GearState::Reverse, GearState::Reverse),
            Range::Drive => {
                let target = self.shift.map_or(self.gear, |s| s.to);
                let (t, e) = self.report.report(target, self.gear);
                (GearState::Forward(t), GearState::Forward(e))
            }
        }
    }

    /// The state a TCU puts on the bus.
    pub fn snapshot(&self) -> GearboxSnapshot {
        let (reported_target, reported_engaged) = self.reported();
        GearboxSnapshot {
            range: self.range,
            reported_target,
            reported_engaged,
            output_rpm: self.output_rpm,
            turbine_rpm: self.turbine_rpm(),
            torque_request: self.torque_request,
        }
    }

    fn upshift_rpm(&self) -> f64 {
        let (lo, hi) = self.cal.upshift_rpm;
        lo + (hi - lo) * (self.pedal_seen / 100.0).clamp(0.0, 1.0)
    }

    fn cut_fraction(&self) -> f64 {
        self.cal.torque_cut * (0.5 + self.pedal_seen.clamp(0.0, 100.0) / 200.0)
    }

    fn start_shift(&mut self, now: Millis, to: u8) {
        let from = self.gear;
        self.shift = Some(Shift { from, to, start: now });
        let (rt, re) = self.reported();
        let cut = if to > from { self.cut_fraction() } else { 0.0 };
        self.shifts.push(ShiftEvent { start_ms: now, from, to, reported_from: re, reported_to: rt, cut_requested: cut });
    }

    /// Advance one step. `pedal_pct` is the pedal as the TCU last heard it; `ecm_ok` false
    /// latches limp mode (fixed gear, no shifting, no lockup).
    pub fn tick(&mut self, now: Millis, pedal_pct: f64, ecm_ok: bool) {
        self.pedal_seen = pedal_pct;
        if !ecm_ok {
            self.limp = true;
        }
        self.torque_request = 0.0;
        if self.range != Range::Drive {
            return;
        }
        let cal = &self.cal;
        if self.limp {
            self.shift = None;
            self.gear = cal.limp_gear.min(self.def.gears());
            self.ratio_now = self.def.ratio(self.gear);
        } else if let Some(s) = self.shift {
            let elapsed = now.saturating_sub(s.start);
            let p = (elapsed as f64 / cal.shift_time_ms as f64).min(1.0);
            let (r0, r1) = (self.def.ratio(s.from), self.def.ratio(s.to));
            self.ratio_now = r0 + (r1 - r0) * p;
            if s.to > s.from && (0.25..0.75).contains(&p) {
                self.torque_request = self.cut_fraction();
            }
            if elapsed >= cal.shift_time_ms {
                self.gear = s.to;
                self.shift = None;
                self.ratio_now = self.def.ratio(self.gear);
            }
        } else {
            self.ratio_now = self.def.ratio(self.gear);
            let turbine = self.output_rpm * self.ratio_now;
            let up = self.upshift_rpm();
            if self.gear < self.def.gears() && turbine > up {
                self.start_shift(now, self.gear + 1);
            } else if self.gear > 1 {
                let down = up * (self.def.ratio(self.gear) / self.def.ratio(self.gear - 1)) * self.cal.downshift_margin;
                if turbine < down {
                    self.start_shift(now, self.gear - 1);
                }
            }
        }
    }
}
