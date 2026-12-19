//! Vehicles: chassis and the simulated vehicle (bus, nodes, OBD addresses).

use serde::Deserialize;

use std::collections::BTreeMap;

use crate::{Named, Provenance};

use super::{parse, provenance};

#[derive(Debug, Clone, PartialEq)]
pub struct Chassis {
    pub mass_kg: f64,
    pub tire_diameter_in: f64,
    pub final_drive: f64,
    pub driveline_efficiency: f64,
    pub rolling_resistance: f64,
    /// Drag coefficient × frontal area, m².
    pub cd_a: f64,
    pub provenance: Provenance,
}

#[derive(Debug, Clone)]
pub struct VehicleDef {
    pub id: String,
    pub name: String,
    pub engine: String,
    pub ecm: String,
    pub transmission: String,
    pub chassis: Chassis,
    pub note: String,
    /// How the simulator runs the vehicle: its controllers on its buses.
    pub sim: Option<VehicleSim>,
}

/// A vehicle's `[sim]`: its buses and the nodes on them, for the simulator to build.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VehicleSim {
    #[serde(default)]
    pub note: String,
    /// The bus the diagnostic connector is on (default: the one the firmware's diagnostic
    /// CAN controller is on).
    pub diagnostic_bus: Option<String>,
    /// This vehicle is a variant of another (a planned swap of it): chosen only by its id,
    /// never by default for its firmware.
    pub variant_of: Option<String>,
    #[serde(default)]
    pub buses: Vec<SimBus>,
    pub nodes: Vec<SimNode>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SimBus {
    pub name: String,
    #[serde(default)]
    pub note: String,
}

/// A node on a vehicle's buses.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum SimNode {
    /// The controller image being run.
    Firmware {
        name: String,
        /// The controller definition (default: the vehicle's `ecm`).
        controller: Option<String>,
        /// Its CAN controllers' buses: controller number → bus name.
        can: BTreeMap<String, String>,
        #[serde(default)]
        note: String,
    },
    /// A transmission's controller, simulated by its behaviour.
    Behavior {
        name: String,
        /// The transmission (default: the vehicle's).
        transmission: Option<String>,
        /// Its controller (default: the transmission's own).
        controller: Option<String>,
        bus: String,
        /// "true" or "virtual:N" (default: true gears if the firmware's controller
        /// understands them all, else virtual gears capped at its ratio table).
        gear_report: Option<String>,
        /// Where it answers OBD-II (none: it does not).
        obd: Option<ObdAddress>,
        #[serde(default)]
        note: String,
    },
    /// The other modules, replaying a message set's frames.
    Replay {
        name: String,
        message_set: String,
        bus: String,
        #[serde(default)]
        omit: Vec<u32>,
        #[serde(default)]
        note: String,
    },
}

/// Where a node answers OBD-II.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ObdAddress {
    /// Its physical request identifier (0x7E0–0x7E7).
    pub request: u16,
    /// Its response identifier (0x7E8–0x7EF).
    pub response: u16,
    /// What it reports as its name (mode 09 PID 0A), e.g. "TCM-TransmisCtrl".
    pub name: String,
}

impl Named for VehicleDef {
    fn id(&self) -> &str {
        &self.id
    }
    fn name(&self) -> &str {
        &self.name
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawVehicle {
    name: String,
    engine: String,
    ecm: String,
    transmission: String,
    #[serde(default)]
    note: String,
    chassis: RawChassis,
    sim: Option<VehicleSim>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawChassis {
    mass_kg: f64,
    tire_diameter_in: f64,
    final_drive: f64,
    driveline_efficiency: f64,
    rolling_resistance: f64,
    cd_a: f64,
    evidence: String,
    #[serde(default)]
    note: String,
}

pub(crate) fn parse_vehicle(id: &str, text: &str) -> Result<VehicleDef, String> {
    let raw: RawVehicle = parse(text)?;
    let c = raw.chassis;
    if c.mass_kg <= 0.0 || c.tire_diameter_in <= 0.0 || c.final_drive <= 0.0 {
        return Err("chassis mass, tire diameter and final drive must be positive".into());
    }
    Ok(VehicleDef {
        id: id.to_string(),
        name: raw.name,
        engine: raw.engine,
        ecm: raw.ecm,
        transmission: raw.transmission,
        chassis: Chassis {
            mass_kg: c.mass_kg,
            tire_diameter_in: c.tire_diameter_in,
            final_drive: c.final_drive,
            driveline_efficiency: c.driveline_efficiency,
            rolling_resistance: c.rolling_resistance,
            cd_a: c.cd_a,
            provenance: provenance(&c.evidence, &c.note)?,
        },
        note: raw.note,
        sim: raw.sim,
    })
}
