//! The canonical powertrain signal model.
//!
//! Every controller's message set maps its own frames to and from these signals, so N engines
//! and M transmissions need N + M descriptions rather than N × M pairings. Definition files
//! name signals by their snake_case name (`gear_engaged_code`).

use std::{collections::BTreeMap, fmt, str::FromStr};

use crate::Quantity;

macro_rules! signals {
    ($( $(#[$doc:meta])* $variant:ident = $name:literal ),* $(,)?) => {
        /// A canonical signal. Units are fixed per signal and noted on each variant.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum Sig {
            $( $(#[$doc])* $variant, )*
        }

        impl Sig {
            pub const ALL: &'static [Sig] = &[$(Sig::$variant),*];

            /// The snake_case name used in definition files.
            pub const fn name(self) -> &'static str {
                match self {
                    $( Sig::$variant => $name, )*
                }
            }
        }
    };
}

signals! {
    /// Engine speed, rpm.
    EngineSpeed = "engine_speed",
    /// Actual (post-intervention) engine torque, N·m.
    EngineTorqueActual = "engine_torque_actual",
    /// Driver-demand (pre-intervention) engine torque, N·m.
    EngineTorqueDemand = "engine_torque_demand",
    /// Accelerator pedal position, %.
    PedalPosition = "pedal_position",
    /// Integrity copy of the pedal position (protocol-defined complement), %.
    PedalPositionComplement = "pedal_position_complement",
    /// Engaged gear, as the protocol's gear code (decode with the controller's gear coding).
    GearEngagedCode = "gear_engaged_code",
    /// Target gear, as the protocol's gear code.
    GearTargetCode = "gear_target_code",
    /// Shift type, as the protocol's shift-type code.
    ShiftTypeCode = "shift_type_code",
    /// Transmission output-shaft speed, rpm.
    OutputShaftSpeed = "output_shaft_speed",
    /// Road speed, km/h.
    VehicleSpeed = "vehicle_speed",
    /// Torque-converter turbine (input-shaft) speed, rpm.
    TurbineSpeed = "turbine_speed",
    /// Requested torque reduction as a fraction of net torque, 0–1.
    TorqueReductionRequest = "torque_reduction_request",
    /// Transmission fluid temperature, °C.
    AtfTemperature = "atf_temperature",
    /// Identification page number (calibration ID / CVN paging).
    IdentPage = "ident_page",
    /// Identification data byte for the current page.
    IdentData = "ident_data",
    /// Brake pedal switch state, as the message codes it.
    BrakeSwitch = "brake_switch",
    /// Ignition (key / terminal 15) state, as the message codes it.
    IgnitionState = "ignition_state",
    /// Selector lever position, as the message codes it.
    SelectorLever = "selector_lever",
    /// Engine coolant temperature, °C.
    CoolantTemperature = "coolant_temperature",
    /// Engine operating state (stopped / cranking / running …), as the message codes it.
    EngineState = "engine_state",
    /// Intake valve lift asked for (variable valve lift), % of full lift.
    IntakeLiftTarget = "intake_lift_target",
    /// Intake valve lift, % of full lift.
    IntakeLift = "intake_lift",
}

impl fmt::Display for Sig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for Sig {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Sig::ALL.iter().copied().find(|g| g.name() == s).ok_or_else(|| format!("unknown canonical signal '{s}'"))
    }
}

impl Sig {
    /// The unit the signal is carried in, as shown; empty for codes and counts.
    pub fn unit(self) -> &'static str {
        match self {
            Sig::EngineSpeed | Sig::OutputShaftSpeed | Sig::TurbineSpeed => "rpm",
            Sig::EngineTorqueActual | Sig::EngineTorqueDemand => "N·m",
            Sig::PedalPosition | Sig::PedalPositionComplement | Sig::IntakeLiftTarget | Sig::IntakeLift => "%",
            Sig::VehicleSpeed => "km/h",
            Sig::AtfTemperature | Sig::CoolantTemperature => "°C",
            _ => "",
        }
    }

    /// The quantity the signal measures, where it is the only canonical signal that does (so
    /// a reading of that quantity is not ambiguous): the speeds of the engine and the vehicle,
    /// the pedal. Its unit is the quantity's canonical one.
    pub fn quantity(self) -> Option<Quantity> {
        match self {
            Sig::EngineSpeed => Some(Quantity::EngineSpeed),
            Sig::VehicleSpeed => Some(Quantity::VehicleSpeed),
            Sig::PedalPosition => Some(Quantity::PedalPosition),
            _ => None,
        }
    }
}

/// Physical signal values keyed by canonical signal.
pub type SignalValues = BTreeMap<Sig, f64>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip_and_are_unique() {
        for s in Sig::ALL {
            assert_eq!(s.name().parse::<Sig>().unwrap(), *s);
        }
        let mut names: Vec<_> = Sig::ALL.iter().map(|s| s.name()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), Sig::ALL.len());
        assert!("gear".parse::<Sig>().is_err());
    }

    #[test]
    fn a_signal_with_a_quantity_is_in_its_canonical_unit() {
        for s in Sig::ALL {
            if let Some(q) = s.quantity() {
                assert_eq!(s.unit(), q.canonical().symbol, "{s}");
                assert_eq!(s.name(), q.name(), "{s} names the quantity it measures");
            }
        }
    }
}
