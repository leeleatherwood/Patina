//! The drivetrain behind an engine whose controller shifts the transmission itself: the
//! torque converter and its lock-up clutch, a gearbox whose gear follows the shift solenoids
//! the controller switches (the transmission definition's table), and the vehicle's road load.
//! What selects the gear is the controller's code; this is the hardware it drives.
//!
//! The converter is the transmission definition's (`patina_defs::Converter`: its
//! `[converter]`, or the simulator's generic one), and it and the road load are the
//! simulator's (`patina_sim::converter`, `patina_sim::Vehicle`).

use patina_defs::{Chassis, Converter, TransmissionDef};
use patina_sim::{
    Vehicle, converter,
    vehicle::{FULL_BRAKE_MPS2, PARK_HOLD_MPS2},
};

/// What the manual valve does in a selector position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Valve {
    /// The output locked, the turbine free.
    Park,
    Reverse,
    /// The turbine free.
    Neutral,
    /// Any forward position: the gear is the solenoids' (a manual low position limits it
    /// hydraulically in a real gearbox; here the controller's choice is taken as is).
    Forward,
}

impl Valve {
    /// By the selector position's name: P, R, N, anything else forward (D, 3, 2, 1, L…).
    pub fn of(lever: &str) -> Valve {
        match patina_sim::Range::from_lever(lever) {
            patina_sim::Range::Park => Valve::Park,
            patina_sim::Range::Reverse => Valve::Reverse,
            patina_sim::Range::Neutral => Valve::Neutral,
            patina_sim::Range::Drive => Valve::Forward,
        }
    }
}

/// The drivetrain: transmission (with shift solenoids) and chassis.
#[derive(Debug, Clone)]
pub struct DrivetrainSpec {
    pub transmission: TransmissionDef,
    pub chassis: Chassis,
}

/// A shift in progress: from one ratio to another over the definition's shift time.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Shift {
    from: f64,
    left_s: f64,
}

/// The drivetrain running.
#[derive(Debug, Clone)]
pub struct Drivetrain {
    pub spec: DrivetrainSpec,
    pub converter: Converter,
    /// The selector position and the service brake (0–1).
    pub lever: String,
    pub brake: f64,
    /// The forward gear engaged (or being shifted into), 1-based.
    pub gear: u8,
    shift: Option<Shift>,
    /// Shifts made in a forward range (the solenoids also switch in P, N and R, to no
    /// effect): (seconds, from, to).
    pub shifts: Vec<(f64, u8, u8)>,
    /// The vehicle and its road speed.
    pub vehicle: Vehicle,
    pub output_rpm: f64,
    pub turbine_rpm: f64,
    /// The lock-up clutch's apply (0–1) and the torque it carries.
    pub lockup: f64,
    pub lockup_nm: f64,
    /// Torque on the engine's crank, N·m.
    pub load_nm: f64,
    /// Seconds run.
    pub seconds: f64,
}

impl Drivetrain {
    /// At a standstill in Park, in 1st.
    pub fn new(spec: DrivetrainSpec) -> Result<Drivetrain, String> {
        if spec.transmission.solenoids.is_none() {
            return Err(format!("transmission '{}' has no shift solenoids table: no controller can shift it", spec.transmission.id));
        }
        Ok(Drivetrain {
            converter: spec.transmission.converter.clone(),
            vehicle: Vehicle::new(spec.chassis.clone()),
            spec,
            lever: "P".into(),
            brake: 0.0,
            gear: 1,
            shift: None,
            shifts: Vec::new(),
            output_rpm: 0.0,
            turbine_rpm: 0.0,
            lockup: 0.0,
            lockup_nm: 0.0,
            load_nm: 0.0,
            seconds: 0.0,
        })
    }

    pub fn valve(&self) -> Valve {
        Valve::of(&self.lever)
    }

    /// The ratio from turbine to output now (negative in reverse; 0 when nothing drives).
    pub fn ratio(&self) -> f64 {
        let t = &self.spec.transmission;
        match self.valve() {
            Valve::Forward => {
                let to = t.ratio(self.gear);
                match self.shift {
                    Some(s) => {
                        let total = t.solenoids.as_ref().map_or(1.0, |x| x.shift_time_ms / 1000.0);
                        let done = 1.0 - (s.left_s / total).clamp(0.0, 1.0);
                        s.from + (to - s.from) * done
                    }
                    None => to,
                }
            }
            Valve::Reverse => -t.reverse_ratio.unwrap_or(t.ratio(1)),
            Valve::Park | Valve::Neutral => 0.0,
        }
    }

    /// Whether a shift is in progress.
    pub fn shifting(&self) -> bool {
        self.shift.is_some()
    }

    /// Road speed, m/s (negative backwards).
    pub fn speed_mps(&self) -> f64 {
        self.vehicle.speed_mps
    }

    /// Road speed, km/h.
    pub fn speed_kmh(&self) -> f64 {
        self.vehicle.speed_mps * 3.6
    }

    /// One step of `dt` seconds with the engine at `engine_rpm`, the shift solenoids as the
    /// controller drives them (`solenoids`, in the definition's order) and the lock-up
    /// clutch applied by `apply` (0–1). Returns the torque on the engine's crank, N·m.
    pub fn step(&mut self, dt: f64, engine_rpm: f64, solenoids: &[bool], apply: f64) -> f64 {
        self.seconds += dt;
        let t = &self.spec.transmission;
        let sol = t.solenoids.as_ref().expect("checked in new");
        // The solenoids select a gear (a combination no gear has leaves the last one).
        if let Some(g) = sol.gear(solenoids) {
            if g != self.gear {
                let from = self.ratio();
                if self.valve() == Valve::Forward {
                    self.shifts.push((self.seconds, self.gear, g));
                }
                self.gear = g;
                self.shift = Some(Shift { from: if from > 0.0 { from } else { t.ratio(g) }, left_s: sol.shift_time_ms / 1000.0 });
            }
        }
        if let Some(s) = self.shift.as_mut() {
            s.left_s -= dt;
            if s.left_s <= 0.0 {
                self.shift = None;
            }
        }
        let c = self.spec.chassis.clone();
        self.output_rpm = self.vehicle.output_shaft_rpm();
        let ratio = self.ratio();
        let valve = self.valve();
        self.turbine_rpm = self.output_rpm * ratio;
        self.lockup = if valve == Valve::Forward { apply.clamp(0.0, 1.0) } else { 0.0 };
        let (pump, turbine_nm) = match valve {
            // The turbine is free: the converter spins it up at no load (drag neglected).
            Valve::Park | Valve::Neutral => {
                self.turbine_rpm = engine_rpm.max(0.0);
                (0.0, 0.0)
            }
            _ => converter::torque(&self.converter, engine_rpm, self.turbine_rpm),
        };
        self.lockup_nm = converter::lockup(&self.converter, engine_rpm, self.turbine_rpm, self.lockup);
        self.load_nm = pump + self.lockup_nm;
        let turbine_nm = turbine_nm + self.lockup_nm;
        // The wheels: the gearbox's torque against rolling, air and the brake.
        let wheel = turbine_nm * ratio * c.final_drive * c.driveline_efficiency;
        self.vehicle.brake_decel_mps2 = if valve == Valve::Park { PARK_HOLD_MPS2 } else { self.brake.clamp(0.0, 1.0) * FULL_BRAKE_MPS2 };
        self.vehicle.step(wheel, dt);
        self.load_nm
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use patina_defs::Library;

    fn spec() -> DrivetrainSpec {
        let lib = Library::load(concat!(env!("CARGO_MANIFEST_DIR"), "/../../defs")).unwrap();
        let v = lib.vehicle("gm-2500-2004-lq4").unwrap();
        DrivetrainSpec { transmission: lib.transmission(&v.transmission).unwrap().clone(), chassis: v.chassis.clone() }
    }

    #[test]
    fn the_solenoids_choose_the_gear_and_the_converter_drives_the_car() {
        let mut d = Drivetrain::new(spec()).unwrap();
        // Park: nothing loads the engine, the car stays.
        for _ in 0..100 {
            d.step(0.01, 700.0, &[true, false], 0.0);
        }
        assert_eq!((d.load_nm, d.speed_mps()), (0.0, 0.0));
        // Drive with the brake on: a stalled converter loads the idling engine.
        d.lever = "D".into();
        d.brake = 1.0;
        d.step(0.01, 700.0, &[true, false], 0.0);
        assert!(d.load_nm > 10.0 && d.speed_mps() == 0.0, "{}", d.load_nm);
        // Brake off, the engine at 2000 rpm: it moves off in 1st.
        d.brake = 0.0;
        for _ in 0..300 {
            d.step(0.01, 2000.0, &[true, false], 0.0);
        }
        assert!(d.speed_kmh() > 10.0 && d.gear == 1, "{}", d.speed_kmh());
        // The solenoids for 2nd: a shift, the ratio passing from 1st's to 2nd's.
        d.step(0.01, 2000.0, &[false, false], 0.0);
        assert!(d.shifting() && d.gear == 2 && d.ratio() < 2.482 && d.ratio() > 1.482);
        for _ in 0..50 {
            d.step(0.01, 2000.0, &[false, false], 0.0);
        }
        assert!(!d.shifting() && d.ratio() == 1.482);
        assert_eq!(d.shifts.iter().map(|s| (s.1, s.2)).collect::<Vec<_>>(), [(1, 2)]);
        // Locked up, the turbine turns with the engine.
        for _ in 0..500 {
            d.step(0.01, 2000.0, &[false, false], 1.0);
        }
        assert!((d.turbine_rpm - 2000.0).abs() < 20.0, "{}", d.turbine_rpm);
        // Reverse turns the wheels backwards.
        let mut d = Drivetrain::new(spec()).unwrap();
        d.lever = "R".into();
        for _ in 0..300 {
            d.step(0.01, 1500.0, &[true, false], 0.0);
        }
        assert!(d.speed_mps() < -0.5, "{}", d.speed_mps());
    }
}
