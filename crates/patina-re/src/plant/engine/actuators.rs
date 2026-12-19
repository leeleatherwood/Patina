//! The loads a controller drives: its outputs read as drive levels, the cam phasers, the
//! intake valve lift, the electronic throttle.

use serde::{Deserialize, Serialize};

use super::ChipView;

/// How a controller drives a load: a PWM output's duty (duty and cycle registers, 16-bit), a
/// timer output pin (the share of the time it is high, or low with `active_low`, from the
/// chip's pin log), or a port output bit (driven while high, or while low with
/// `active_low`). Its level is 0–1.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OutputDrive {
    Pwm {
        duty: u32,
        cycle: u32,
    },
    Pin {
        pin: String,
        #[serde(default)]
        active_low: bool,
    },
    Bit {
        register: u32,
        mask: u16,
        #[serde(default)]
        active_low: bool,
    },
}

impl OutputDrive {
    /// The drive now, 0–1 (a bit: 0 or 1; a software PWM on a bit averages out in the load's
    /// response). A pin's is its share of the time since `track` was last read
    /// ([`PinShare`]), which the caller keeps.
    pub fn level(&self, chip: &(impl ChipView + ?Sized), track: &mut PinShare, until: u64) -> f64 {
        match *self {
            OutputDrive::Pin { ref pin, active_low } => {
                let high = track.read(chip, pin, until);
                if active_low { 1.0 - high } else { high }
            }
            OutputDrive::Pwm { duty, cycle } => {
                let c = chip.word(cycle);
                if c == 0 { 0.0 } else { (f64::from(chip.word(duty)) / f64::from(c)).min(1.0) }
            }
            OutputDrive::Bit { register, mask, active_low } => {
                let high = chip.word(register) & mask != 0;
                if high != active_low { 1.0 } else { 0.0 }
            }
        }
    }
}

/// A timer output pin's share of time high between readings, from the chip's pin log.
#[derive(Debug, Clone, Default)]
pub struct PinShare {
    /// Pin events read so far ([`ChipView::pin_changes`]), the level and since when (cycle), the
    /// cycles high counted since the last reading and when that was.
    read: u64,
    level: bool,
    since: u64,
    high: u64,
    from: u64,
}

impl PinShare {
    /// The share of the time from the last reading to `until` that `pin` was high.
    pub fn read(&mut self, chip: &(impl ChipView + ?Sized), pin: &str, until: u64) -> f64 {
        let seen = chip.pin_changes(self.read, &mut |cycle, p, high| {
            if p != pin {
                return;
            }
            if self.level {
                self.high += cycle.saturating_sub(self.since.max(self.from));
            }
            self.level = high;
            self.since = cycle;
        });
        self.read = seen;
        if self.level {
            self.high += until.saturating_sub(self.since.max(self.from));
        }
        let span = until.saturating_sub(self.from);
        let share = if span == 0 { if self.level { 1.0 } else { 0.0 } } else { (self.high as f64 / span as f64).min(1.0) };
        self.high = 0;
        self.from = until;
        share
    }
}

/// A cam phaser (variable valve timing): oil pressure through a solenoid's spool valve turns
/// the cam against its sprocket. The spool holds the cam where it is at `hold_duty`; above it
/// the cam advances, below it retards, at `rate` degrees a second per unit of duty from the
/// hold, between rest (0) and `max_deg`. A controller has to find the hold duty (an integral
/// term), as on the engine.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CamPhaser {
    /// The wheel it turns, by the timer input it is wired to ("TI4D").
    pub input: String,
    /// The solenoid's PWM registers: duty and cycle.
    pub duty: (u32, u32),
    /// Most advance, crank degrees.
    pub max_deg: f64,
    /// The duty that holds the cam where it is.
    pub hold_duty: f64,
    /// Crank degrees a second per unit of duty away from the hold.
    pub rate: f64,
    /// Below this engine speed the oil pressure cannot hold it advanced (it returns to rest),
    /// rpm.
    #[serde(default)]
    pub min_rpm: f64,
    /// The wheel's teeth move by this many of its degrees per crank degree of advance:
    /// ±0.5 for a cam (half the crank's speed), the sign by where the controller measures.
    pub direction: f64,
}

impl CamPhaser {
    /// The solenoid's duty, 0–1.
    pub fn duty(&self, chip: &(impl ChipView + ?Sized)) -> f64 {
        let c = chip.word(self.duty.1);
        if c == 0 { 0.0 } else { (f64::from(chip.word(self.duty.0)) / f64::from(c)).min(1.0) }
    }

    /// The advance after `dt_ms` from `phase` at `duty`, crank degrees.
    pub fn step(&self, phase: f64, duty: f64, rpm: f64, dt_ms: f64) -> f64 {
        let push = if rpm < self.min_rpm { -1.0 } else { duty - self.hold_duty };
        (phase + self.rate * push * dt_ms / 1000.0).clamp(0.0, self.max_deg)
    }
}

/// Variable intake valve lift (Nissan's VVEL, BMW's Valvetronic): a motor turns a control
/// shaft that sets how far and how long the intake valves open, so at a small lift the
/// cylinders breathe less whatever the manifold's pressure, and the engine's air is set by
/// the lift as well as by the throttle. A module on a bus commands it
/// ([`Engine::lift_command`](super::Engine::lift_command)); the shaft moves toward the command at `rate`, from full
/// lift, and holds where it is while nothing commands it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValveLift {
    /// Travel a second, as a share of full lift (0 to 1 in `1 / rate` seconds).
    pub rate: f64,
    /// The volumetric efficiency's factor by lift: `[lift 0–1, factor]` rows, ascending in
    /// lift.
    pub breathing: Vec<[f64; 2]>,
}

impl ValveLift {
    /// The lift after `dt_ms` from `lift` toward `command`.
    pub fn step(&self, lift: f64, command: f64, dt_ms: f64) -> f64 {
        let most = self.rate * dt_ms / 1000.0;
        lift + (command.clamp(0.0, 1.0) - lift).clamp(-most, most)
    }
}

/// A throttle body driven by an H-bridge on two PWM outputs: springs hold the plate at its
/// rest ("limp home") opening — the return spring above it, a stiffer default spring below
/// it — and the motor pushes it open or closed in proportion to the net duty.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThrottleMotor {
    /// The duty and cycle registers (16-bit) of the output driving the plate open, and of
    /// the one driving it closed.
    pub open: (u32, u32),
    pub close: (u32, u32),
    /// Opening with the motor off (the spring's rest, the "limp home" position), 0–1.
    pub rest: f64,
    /// Opening per unit of net duty when settled, above the rest opening (against the return
    /// spring) and below it (against the default spring), and how fast it settles, ms.
    pub gain: f64,
    #[serde(default)]
    pub close_gain: f64,
    pub tau_ms: f64,
    /// With a damping ratio, the plate has inertia (the motor's and the gears'): it is
    /// accelerated towards where the duty would settle it, with natural frequency
    /// 1 / `tau_ms` and this damping, so a drive that changes from one control period to the
    /// next barely moves it. 0: it follows a first-order lag of `tau_ms`.
    #[serde(default)]
    pub damping: f64,
}

impl ThrottleMotor {
    /// Net duty (open − close), −1..1, from the chip's registers.
    pub fn duty(&self, chip: &(impl ChipView + ?Sized)) -> f64 {
        let d = |(dtr, cylr): (u32, u32)| {
            let c = chip.word(cylr);
            if c == 0 { 0.0 } else { (f64::from(chip.word(dtr)) / f64::from(c)).min(1.0) }
        };
        d(self.open) - d(self.close)
    }

    /// Where net duty `duty` would settle the plate.
    fn target(&self, duty: f64) -> f64 {
        let gain = if duty >= 0.0 { self.gain } else { self.close_gain };
        (self.rest + gain * duty).clamp(0.0, 1.0)
    }

    /// The opening after `dt_ms` from `plate` under net duty `duty` (first order).
    pub fn step(&self, plate: f64, duty: f64, dt_ms: f64) -> f64 {
        let target = self.target(duty);
        let k = if self.tau_ms > 0.0 { 1.0 - (-dt_ms / self.tau_ms).exp() } else { 1.0 };
        (plate + (target - plate) * k).clamp(0.0, 1.0)
    }

    /// The opening and its rate (per ms) after `dt_ms` from (`plate`, `rate`) under net duty
    /// `duty`: second order with [`ThrottleMotor::damping`], else as [`ThrottleMotor::step`].
    pub fn advance(&self, plate: f64, rate: f64, duty: f64, dt_ms: f64) -> (f64, f64) {
        if self.damping <= 0.0 || self.tau_ms <= 0.0 {
            return (self.step(plate, duty, dt_ms), 0.0);
        }
        let target = self.target(duty);
        let w = 1.0 / self.tau_ms;
        let (mut p, mut v) = (plate, rate);
        let n = (dt_ms / 0.1).ceil().max(1.0);
        let h = dt_ms / n;
        for _ in 0..n as usize {
            v += (w * w * (target - p) - 2.0 * self.damping * w * v) * h;
            p += v * h;
            if !(0.0..=1.0).contains(&p) {
                p = p.clamp(0.0, 1.0);
                v = 0.0;
            }
        }
        (p, v)
    }
}
