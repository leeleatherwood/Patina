//! Physical quantities and units for calibration values and axes.
//!
//! Every quantity has one canonical unit, and Patina stores values only in it, whatever the
//! controller uses. Other units are for reading definitions (a controller that stores °F)
//! and, later, for display preferences. Conversions are linear:
//! `canonical = value × scale + offset`.

use std::{fmt, str::FromStr};

/// A unit of a quantity and how to convert it to the quantity's canonical unit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Unit {
    /// The id used in files (`degF`).
    pub id: &'static str,
    /// How it is shown (`°F`).
    pub symbol: &'static str,
    pub scale: f64,
    pub offset: f64,
}

impl Unit {
    const fn canonical(id: &'static str, symbol: &'static str) -> Self {
        Self::linear(id, symbol, 1.0, 0.0)
    }

    const fn linear(id: &'static str, symbol: &'static str, scale: f64, offset: f64) -> Self {
        Self { id, symbol, scale, offset }
    }

    pub fn to_canonical(&self, v: f64) -> f64 {
        v * self.scale + self.offset
    }

    pub fn from_canonical(&self, v: f64) -> f64 {
        (v - self.offset) / self.scale
    }
}

const STOICH_GASOLINE: f64 = 14.7;

macro_rules! quantities {
    ($( $(#[$doc:meta])* $variant:ident = $name:literal [ $($unit:expr),+ $(,)? ] ),* $(,)?) => {
        /// What a calibration value or axis measures.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum Quantity {
            $( $(#[$doc])* $variant, )*
        }

        impl Quantity {
            pub const ALL: &'static [Quantity] = &[$(Quantity::$variant),*];

            /// The snake_case name used in files.
            pub const fn name(self) -> &'static str {
                match self {
                    $( Quantity::$variant => $name, )*
                }
            }

            /// The units this quantity can be given in; the first is canonical.
            pub fn units(self) -> &'static [Unit] {
                match self {
                    $( Quantity::$variant => { const U: &[Unit] = &[$($unit),+]; U } )*
                }
            }
        }
    };
}

quantities! {
    /// Engine crankshaft speed.
    EngineSpeed = "engine_speed" [Unit::canonical("rpm", "rpm")],
    /// A transmission shaft's speed (output, turbine).
    ShaftSpeed = "shaft_speed" [Unit::canonical("rpm", "rpm")],
    /// Vehicle road speed.
    VehicleSpeed = "vehicle_speed" [
        Unit::canonical("km/h", "km/h"),
        Unit::linear("mph", "mph", 1.609_344, 0.0),
    ],
    /// Intake manifold pressure, absolute.
    ManifoldPressure = "manifold_pressure" [
        Unit::canonical("kPa", "kPa"),
        Unit::linear("bar", "bar", 100.0, 0.0),
        Unit::linear("psi", "psi", 6.894_757, 0.0),
    ],
    /// Air mass per cylinder per intake stroke.
    AirMass = "air_mass" [
        Unit::canonical("mg", "mg/cyl"),
        Unit::linear("g", "g/cyl", 1000.0, 0.0),
    ],
    /// Engine load as the controller calculates it. Controller-specific: prefer manifold
    /// pressure or air mass where the controller uses those.
    EngineLoad = "engine_load" [Unit::canonical("%", "%")],
    /// Throttle plate opening.
    ThrottleAngle = "throttle_angle" [Unit::canonical("%", "%")],
    /// Accelerator pedal position.
    PedalPosition = "pedal_position" [Unit::canonical("%", "%")],
    /// Spark advance before top dead centre.
    SparkAdvance = "spark_advance" [Unit::canonical("deg", "° BTDC")],
    /// Spark retard (positive values retard).
    SparkRetard = "spark_retard" [Unit::canonical("deg", "°")],
    /// Air-fuel equivalence ratio. AFR here assumes gasoline (stoichiometric 14.7).
    Lambda = "lambda" [
        Unit::canonical("lambda", "λ"),
        Unit::linear("AFR", "AFR", 1.0 / STOICH_GASOLINE, 0.0),
    ],
    /// Mass air flow into the engine.
    AirFlow = "air_flow" [
        Unit::canonical("g/s", "g/s"),
        Unit::linear("kg/h", "kg/h", 1.0 / 3.6, 0.0),
        Unit::linear("lb/min", "lb/min", 7.559_873, 0.0),
    ],
    /// Volumetric efficiency as air mass × temperature per pressure, as GM stores it: the gas
    /// law without the cylinder's volume, so it does not convert to a percentage without the
    /// engine's displacement.
    VeMass = "ve_mass" [Unit::canonical("gK/kPa", "g·K/kPa")],
    /// Fuel mass per injection.
    FuelMass = "fuel_mass" [Unit::canonical("mg", "mg")],
    /// A duration.
    Time = "time" [
        Unit::canonical("ms", "ms"),
        Unit::linear("us", "µs", 0.001, 0.0),
        Unit::linear("s", "s", 1000.0, 0.0),
    ],
    /// Electrical potential (battery voltage).
    Voltage = "voltage" [Unit::canonical("V", "V"), Unit::linear("mV", "mV", 0.001, 0.0)],
    /// A temperature (coolant, intake air, fluid).
    Temperature = "temperature" [
        Unit::canonical("degC", "°C"),
        Unit::linear("degF", "°F", 5.0 / 9.0, -160.0 / 9.0),
    ],
    /// Torque.
    Torque = "torque" [
        Unit::canonical("Nm", "N·m"),
        Unit::linear("lbft", "lb·ft", 1.355_818, 0.0),
    ],
    /// A pressure other than manifold pressure (line pressure, fuel pressure), gauge.
    Pressure = "pressure" [
        Unit::canonical("kPa", "kPa"),
        Unit::linear("bar", "bar", 100.0, 0.0),
        Unit::linear("psi", "psi", 6.894_757, 0.0),
    ],
    /// A percentage of something the table names.
    Percent = "percent" [Unit::canonical("%", "%")],
    /// A dimensionless ratio or factor.
    Ratio = "ratio" [Unit::canonical("ratio", "")],
    /// A count (cycles, events) or a selector value.
    Count = "count" [Unit::canonical("count", "")],
    /// A mechanical angle: cam phase, throttle plate in degrees. Not spark timing, which has
    /// its own quantities.
    Angle = "angle" [Unit::canonical("deg", "°")],
    /// A value in a unit Patina does not model (a flame speed, a controller's own internal
    /// unit); the table's name or note says which.
    Number = "number" [Unit::canonical("number", "")],
}

impl Quantity {
    /// The canonical unit, the one Patina stores.
    pub fn canonical(self) -> Unit {
        self.units()[0]
    }

    /// One of this quantity's units by id (case-sensitive: `mg` is not `Mg`).
    pub fn unit(self, id: &str) -> Option<Unit> {
        self.units().iter().copied().find(|u| u.id == id)
    }
}

impl fmt::Display for Quantity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for Quantity {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Quantity::ALL.iter().copied().find(|q| q.name() == s).ok_or_else(|| format!("unknown quantity '{s}'"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip() {
        for q in Quantity::ALL {
            assert_eq!(q.name().parse::<Quantity>().unwrap(), *q);
            assert_eq!(q.canonical().scale, 1.0, "{q}: the first unit is canonical");
        }
        assert!("rpm".parse::<Quantity>().is_err());
    }

    #[test]
    fn conversions() {
        let f = Quantity::Temperature.unit("degF").unwrap();
        assert!((f.to_canonical(212.0) - 100.0).abs() < 1e-9);
        assert!((f.from_canonical(0.0) - 32.0).abs() < 1e-9);
        let afr = Quantity::Lambda.unit("AFR").unwrap();
        assert!((afr.to_canonical(14.7) - 1.0).abs() < 1e-12);
        assert!(Quantity::Lambda.unit("afr").is_none());
    }
}
