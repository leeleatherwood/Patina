//! Coarse longitudinal vehicle model, from a definition's chassis data: the one road load
//! every simulation uses (this crate's, the virtual car's transmission node, the emulated
//! controller's drivetrain).

use std::f64::consts::PI;

use patina_defs::Chassis;

const G: f64 = 9.81;
const AIR_DENSITY: f64 = 1.2;

/// Deceleration at full service brake, m/s² [I].
pub const FULL_BRAKE_MPS2: f64 = 8.0;
/// What holds the car in Park, as a deceleration, m/s² [I].
pub const PARK_HOLD_MPS2: f64 = 50.0;

/// A car on the road as one mass: road speed, brake and grade against its chassis data.
#[derive(Debug, Clone)]
pub struct Vehicle {
    /// The definition's chassis: mass, tyre size, final drive, rolling resistance, drag area.
    pub chassis: Chassis,
    /// Road speed, m/s; negative backwards.
    pub speed_mps: f64,
    /// What the brakes (or Park) hold against, as a deceleration, m/s².
    pub brake_decel_mps2: f64,
    /// Road grade, rise over run (0.05: 5 % uphill; negative downhill).
    pub grade: f64,
}

impl Vehicle {
    /// A car of `chassis` standing still on level ground, brakes off.
    pub fn new(chassis: Chassis) -> Self {
        Self { chassis, speed_mps: 0.0, brake_decel_mps2: 0.0, grade: 0.0 }
    }

    /// The tyre's rolling radius, m, from its diameter in inches.
    pub fn tire_radius_m(&self) -> f64 {
        self.chassis.tire_diameter_in * 0.0254 / 2.0
    }

    /// Road speed, mph.
    pub fn speed_mph(&self) -> f64 {
        self.speed_mps * 2.236_936
    }

    /// Wheel speed for the current road speed, rpm.
    pub fn wheel_rpm(&self) -> f64 {
        self.speed_mps / (2.0 * PI * self.tire_radius_m()) * 60.0
    }

    /// Transmission output-shaft speed for the current road speed.
    pub fn output_shaft_rpm(&self) -> f64 {
        self.wheel_rpm() * self.chassis.final_drive
    }

    /// Integrate one step given the torque at the wheels (negative drives backwards).
    /// Rolling resistance, air and the brake oppose motion and, at a standstill, hold
    /// against what they can; the grade pulls whether the car moves or not.
    pub fn step(&mut self, wheel_torque_nm: f64, dt_s: f64) {
        let m = self.chassis.mass_kg;
        let v = self.speed_mps;
        let drive = wheel_torque_nm / self.tire_radius_m() - m * G * self.grade.atan().sin();
        let holding = self.chassis.rolling_resistance * m * G + self.brake_decel_mps2.max(0.0) * m;
        if v.abs() < 0.05 && drive.abs() <= holding {
            self.speed_mps = 0.0;
            return;
        }
        let aero = 0.5 * AIR_DENSITY * self.chassis.cd_a * v * v;
        let direction = if v.abs() < 0.05 { drive.signum() } else { v.signum() };
        let next = v + (drive - direction * (holding + aero)) / m * dt_s;
        // Resistance and the brake stop the car; they do not drive it the other way.
        self.speed_mps = if v != 0.0 && next.signum() != v.signum() && drive.signum() != next.signum() { 0.0 } else { next };
    }
}
