//! The sensors: the quantities the engine shows, through the vehicle's curves onto the chip's analog inputs.

use serde::{Deserialize, Serialize};

use super::{Engine, EngineIo};

/// A sensor the engine drives: an analog input whose voltage follows a quantity, through
/// a piecewise-linear curve (quantity, volts), as on the vehicle.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sensor {
    /// A/D channel.
    #[serde(default)]
    pub channel: usize,
    /// Or the board's frequency input of this name (a CPU32 board's air flow meter): the
    /// curve then gives hertz, not volts.
    #[serde(default)]
    pub frequency: Option<String>,
    /// The position of the board's analog multiplexer it is wired to, if it is behind it.
    #[serde(default)]
    pub position: Option<u32>,
    /// "rpm", "maf_gps" (air mass flow, g/s), "throttle" (plate opening 0–1), "pedal"
    /// (accelerator 0–1), "map_kpa", "baro_kpa", "coolant_c", "intake_c", "fuel_c", "steering_mpa", "battery_v", "battery_a",
    /// "lambda" (exhaust air/fuel ratio over stoichiometric), "lambda_post" (the same after
    /// the catalyst whose cylinders are this sensor's), "evap_kpa" (the EVAP vapour space's
    /// absolute pressure), "rail_mpa" (a direct injector's rail pressure, gauge).
    pub quantity: String,
    /// (quantity, volts) points, in increasing quantity.
    pub curve: Vec<(f64, f64)>,
    /// For "lambda": the cylinders whose exhaust it is in (a bank's sensor reads their last
    /// firings' exhaust mixed). Empty: the last firing of any cylinder. For "lambda_post":
    /// the catalyst it is after (one with these cylinders).
    #[serde(default)]
    pub cylinders: Vec<u8>,
}

impl Sensor {
    /// The voltage reading `q`: the curve interpolated, held flat past its ends.
    pub fn volts(&self, q: f64) -> f64 {
        let c = &self.curve;
        match c.len() {
            0 => 0.0,
            1 => c[0].1,
            _ => {
                let i = c.windows(2).position(|w| q <= w[1].0).unwrap_or(c.len() - 2);
                let (a, b) = (c[i], c[i + 1]);
                let t = if b.0 == a.0 { 0.0 } else { ((q - a.0) / (b.0 - a.0)).clamp(0.0, 1.0) };
                a.1 + t * (b.1 - a.1)
            }
        }
    }
}

impl Engine {
    /// The quantities a sensor can read: every name [`Engine::value`] knows, and
    /// "lambda_post" (the gas after a catalyst).
    pub const QUANTITIES: [&'static str; 24] = [
        "rpm",
        "maf_gps",
        "throttle",
        "pedal",
        "coolant_c",
        "intake_c",
        "battery_v",
        "baro_kpa",
        "evap_kpa",
        "evap_purge",
        "evap_vent",
        "fuel_c",
        "steering_mpa",
        "battery_a",
        "map_kpa",
        "lambda",
        "air_mg",
        "film_mg",
        "load_nm",
        "port_c",
        "injector_dead_ms",
        "rail_mpa",
        "pump_share",
        "lambda_post",
    ];

    /// A quantity of the whole engine by name, now: what its sensors can read ("rpm",
    /// "maf_gps", "throttle", "pedal", "coolant_c", "intake_c", "battery_v", "baro_kpa",
    /// "fuel_c", "steering_mpa", "battery_a", "map_kpa", "lambda", "evap_kpa") and more of its
    /// state ("air_mg": a cylinder's air at the manifold's pressure now, "film_mg": the port
    /// films together, "load_nm", "port_c", "injector_dead_ms", "evap_purge" / "evap_vent":
    /// the EVAP valves' openings 0–1, "rail_mpa": a direct injector's rail pressure,
    /// "pump_share": the share of its last stroke the rail's high-pressure pump delivered).
    /// None: a name it does not know, or "rail_mpa" / "pump_share" on an engine without a rail.
    pub fn value(&self, name: &str) -> Option<f64> {
        Some(match name {
            "rpm" => self.rpm,
            "maf_gps" => self.maf_gps(),
            "throttle" => self.plate,
            "pedal" => self.controls.pedal,
            "coolant_c" => self.controls.coolant_c,
            "intake_c" => self.controls.intake_c,
            "battery_v" => self.supply_v(),
            "baro_kpa" => self.controls.baro_kpa,
            // The EVAP vapour space's pressure (absolute); the outside air's without one.
            "evap_kpa" => self.tank_kpa.unwrap_or(self.controls.baro_kpa),
            "evap_purge" => self.purge_open,
            "evap_vent" => self.vent_open,
            "fuel_c" => self.controls.fuel_c,
            "steering_mpa" => self.controls.steering_mpa,
            "battery_a" => self.battery_current(),
            "map_kpa" => self.controls.baro_kpa * self.manifold_ratio(),
            "lambda" => self.lambda,
            "air_mg" => self.air_per_cylinder(),
            "film_mg" => self.film.iter().map(|f| f.0).sum(),
            "load_nm" => self.controls.load_nm + self.peer_load_nm,
            "port_c" => self.port_c(),
            "injector_dead_ms" => self.injector_dead_ms(),
            "rail_mpa" => self.spec.rail.as_ref().map(|_| self.rail_mpa)?,
            "pump_share" => self.spec.rail.as_ref().map(|_| self.pump_share)?,
            _ => return None,
        })
    }

    /// The quantity sensor `s` reads, now (None: one the engine does not model).
    pub fn quantity(&self, s: &Sensor) -> Option<f64> {
        Some(match s.quantity.as_str() {
            "lambda" if !s.cylinders.is_empty() => {
                // The cylinders' exhaust mixed: fuel over air averaged (air alone counts 0).
                let seen: Vec<f64> = s.cylinders.iter().filter_map(|&c| self.cylinder_lambda.get(usize::from(c).wrapping_sub(1))).copied().collect();
                if seen.is_empty() {
                    self.lambda
                } else {
                    let rich = seen.iter().map(|l| 1.0 / l).sum::<f64>() / seen.len() as f64;
                    if rich > 0.0 { 1.0 / rich } else { f64::INFINITY }
                }
            }
            "lambda_post" => match self.spec.catalysts.iter().position(|c| c.cylinders == s.cylinders) {
                Some(i) => self.post_lambda[i],
                None => self.lambda,
            },
            q => return self.value(q),
        })
    }

    /// The sensors' readings into the chip's analog inputs.
    pub(super) fn drive_sensors(&self, chip: &mut (impl EngineIo + ?Sized)) {
        for s in &self.spec.sensors {
            let Some(q) = self.quantity(s) else { continue };
            let v = (s.volts(q) / 5.0 * 1023.0).round().clamp(0.0, 1023.0) as u16;
            chip.set_analog(s.channel, s.position, v);
        }
    }
}
