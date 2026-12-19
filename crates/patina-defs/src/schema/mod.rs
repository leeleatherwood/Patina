//! The file formats: serde shapes for the TOML files and their conversion into checked types.

use patina_core::{BitField, Evidence};
use serde::Deserialize;

use crate::Provenance;

// ---- Shared pieces -------------------------------------------------------------------------

fn evidence(s: &str) -> Result<Evidence, String> {
    s.parse()
}

fn provenance(evidence_text: &str, note: &str) -> Result<Provenance, String> {
    Ok(Provenance { evidence: evidence(evidence_text)?, note: note.to_string() })
}

/// A definition file's TOML, as `T`; the error as one line.
pub(crate) fn parse<'de, T: Deserialize<'de>>(text: &'de str) -> Result<T, String> {
    toml::from_str(text).map_err(|e| e.to_string().trim_end().to_string())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawField {
    byte: u8,
    msb: u8,
    len: u8,
}

impl RawField {
    fn field(&self) -> BitField {
        BitField::new(self.byte, self.msb, self.len)
    }
}

mod controller;
mod engine;
mod messages;
mod transmission;
mod vehicle;

pub use controller::{ControllerDef, CutGate, Identity, Monitor, MonitorAction, Plausibility, Profile};
pub use engine::EngineDef;
pub use transmission::{Converter, ShiftCalibration, ShiftElements, ShiftSolenoids, TransmissionDef};
pub use vehicle::{Chassis, ObdAddress, SimBus, SimNode, VehicleDef, VehicleSim};

pub(crate) use controller::parse_controller;
pub(crate) use engine::parse_engine;
pub(crate) use messages::parse_message_set;
pub(crate) use transmission::parse_transmission;
pub(crate) use vehicle::parse_vehicle;
