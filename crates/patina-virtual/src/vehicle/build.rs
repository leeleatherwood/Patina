//! A vehicle from its definition: the buses around its firmware and the nodes on them.

use patina_core::GearReport;
use patina_defs::{Library, SimNode, VehicleSim};
use patina_re::rig::Rig;
use patina_sim::{Behaviors, Range, default_gear_report};

use super::{Bus, ReplayNode, TransmissionNode};

fn vehicle_sim(v: &patina_defs::VehicleDef) -> Result<&VehicleSim, String> {
    v.sim.as_ref().ok_or_else(|| format!("vehicle '{}' has no [sim]: it says nothing of its buses", v.id))
}

/// The firmware node's controller definition id.
fn firmware_controller(lib: &Library, v: &patina_defs::VehicleDef, s: &VehicleSim) -> Option<String> {
    s.nodes
        .iter()
        .find_map(|n| match n {
            SimNode::Firmware { controller, .. } => Some(controller.clone().unwrap_or_else(|| v.ecm.clone())),
            _ => None,
        })
        .and_then(|c| lib.controller(&c).map(|d| d.id.clone()))
}

/// Vehicles whose definition runs controller `controller`'s firmware: (id, name). Variants
/// (`variant_of`) are left out: they are chosen by id. When the project has such vehicles of
/// its own, only those: the project's build is the vehicle meant.
pub fn vehicles_for(lib: &Library, controller: &str) -> Vec<(String, String)> {
    let all: Vec<&patina_defs::VehicleDef> = lib
        .vehicles()
        .values()
        .filter(|v| vehicle_sim(v).ok().is_some_and(|s| s.variant_of.is_none() && firmware_controller(lib, v, s).as_deref() == Some(controller)))
        .collect();
    let own = all.iter().any(|v| lib.in_project("vehicles", &v.id));
    all.into_iter().filter(|v| !own || lib.in_project("vehicles", &v.id)).map(|v| (v.id.clone(), v.name.clone())).collect()
}

/// The controller whose firmware vehicle `key` runs: its `[sim]`'s firmware node, when that
/// names a controller the library knows.
pub fn firmware(lib: &Library, key: &str) -> Option<String> {
    let v = lib.vehicle(key)?;
    firmware_controller(lib, v, vehicle_sim(v).ok()?)
}

/// Whether vehicle `key`'s `[sim]` builds: its nodes, buses, controllers, transmissions and
/// message sets, around its firmware controller's rig (loaded, not run). A vehicle with no
/// `[sim]` has nothing to check.
pub fn check(lib: &Library, behaviors: &Behaviors, key: &str) -> Result<(), String> {
    let v = lib.vehicle(key).ok_or_else(|| format!("no vehicle '{key}'"))?;
    if v.sim.is_none() {
        return Ok(());
    }
    let s = vehicle_sim(v)?;
    let fw = firmware_controller(lib, v, s).ok_or_else(|| format!("vehicle '{}': [sim] has no firmware node naming a known controller", v.id))?;
    let rig = Rig::load(lib, &fw, None).map_err(|e| format!("vehicle '{}': {e}", v.id))?;
    build(lib, behaviors, &v.id, &rig).map(|_| ())
}

/// A vehicle's buses, ready for its firmware.
#[derive(Debug)]
pub struct VehicleBuild {
    /// The vehicle definition's id.
    pub id: String,
    /// The vehicle's name.
    pub name: String,
    /// The note of the vehicle definition's `[sim]`.
    pub note: String,
    /// Its CAN buses, the other controllers on them.
    pub buses: Vec<Bus>,
}

/// The buses of vehicle `key` around the firmware that runs on `rig`, its other controllers
/// on them, the drivetrain behind its transmission.
pub fn build(lib: &Library, behaviors: &Behaviors, key: &str, rig: &Rig) -> Result<VehicleBuild, String> {
    build_with(lib, behaviors, key, rig, None)
}

/// [`build`], with every transmission reporting gears as `gear_report` instead of what the
/// vehicle definition says (true gears against virtual ones on the same car, say).
pub fn build_with(lib: &Library, behaviors: &Behaviors, key: &str, rig: &Rig, gear_report: Option<GearReport>) -> Result<VehicleBuild, String> {
    let forced = gear_report;
    let v = lib.vehicle(key).ok_or_else(|| format!("no vehicle '{key}'"))?;
    let s = vehicle_sim(v)?;
    if let Some(of) = &s.variant_of {
        if lib.vehicle(of).is_none() {
            return Err(format!("vehicle '{}': variant_of '{of}' is no vehicle", v.id));
        }
    }
    let firmware: Vec<_> = s.nodes.iter().filter(|n| matches!(n, SimNode::Firmware { .. })).collect();
    let [SimNode::Firmware { name: fw_name, can, .. }] = firmware.as_slice() else {
        return Err(format!("vehicle '{}': [sim] needs exactly one firmware node (one controller is emulated)", v.id));
    };
    let fw = firmware_controller(lib, v, s).ok_or_else(|| format!("vehicle '{}': its firmware node names no known controller", v.id))?;
    if fw != rig.controller {
        return Err(format!("vehicle '{}' runs {fw}'s firmware; this image runs on {}", v.id, rig.controller));
    }
    let ecm = lib.controller(&fw).ok_or_else(|| format!("no controller '{fw}'"))?;
    // The buses the firmware reaches, each on one of its CAN controllers.
    let mut buses: Vec<Bus> = Vec::new();
    for (k, bus) in can {
        let k: usize = k.parse().map_err(|_| format!("vehicle '{}': firmware can: '{k}' is not a CAN controller number", v.id))?;
        if !s.buses.is_empty() && !s.buses.iter().any(|b| &b.name == bus) {
            return Err(format!("vehicle '{}': firmware can {k} = '{bus}', a bus [[sim.buses]] does not list", v.id));
        }
        if buses.iter().any(|b| &b.name == bus) {
            return Err(format!("vehicle '{}': two of the firmware's CAN controllers on bus '{bus}'", v.id));
        }
        buses.push(Bus::new(bus.clone(), k, fw_name.clone()));
    }
    let wire_bus = match &s.diagnostic_bus {
        Some(b) => b.clone(),
        None => buses.iter().find(|b| b.controller == rig.diagnostic_can).map(|b| b.name.clone()).ok_or_else(|| {
            format!("vehicle '{}': name its diagnostic_bus (the firmware's diagnostic CAN controller {} is on none)", v.id, rig.diagnostic_can)
        })?,
    };
    let find = |buses: &mut Vec<Bus>, name: &str| -> Result<usize, String> {
        buses
            .iter()
            .position(|b| b.name == name)
            .ok_or_else(|| format!("vehicle '{}': bus '{name}': the firmware is not on it (only buses it reaches are run)", v.id))
    };
    let w = find(&mut buses, &wire_bus)?;
    buses[w].wire = true;
    for n in &s.nodes {
        match n {
            SimNode::Firmware { .. } => {}
            SimNode::Behavior { name, transmission, controller, bus, gear_report, obd, .. } => {
                let tid = transmission.as_deref().unwrap_or(&v.transmission);
                let trans = lib.transmission(tid).ok_or_else(|| format!("no transmission '{tid}'"))?;
                let tcu_id = controller.as_deref().or(trans.controller.as_deref());
                if let Some(c) = controller {
                    if lib.controller(c).is_none() {
                        return Err(format!("vehicle '{}': node '{name}': no controller '{c}'", v.id));
                    }
                }
                if let Some(tcu) = tcu_id.and_then(|t| lib.controller(t)) {
                    if tcu.message_set != ecm.message_set {
                        return Err(format!(
                            "{} speaks {} but {} speaks {}: no common protocol",
                            ecm.id,
                            ecm.message_set.as_deref().unwrap_or("nothing"),
                            tcu.id,
                            tcu.message_set.as_deref().unwrap_or("nothing")
                        ));
                    }
                }
                let report = match gear_report.as_deref() {
                    _ if forced.is_some() => forced.unwrap_or(GearReport::True),
                    None => default_gear_report(ecm, trans),
                    Some("true") => GearReport::True,
                    Some(r) => match r.strip_prefix("virtual:").and_then(|c| c.parse().ok()) {
                        Some(cap) => GearReport::Virtual { cap },
                        None => return Err(format!("node '{name}': gear_report '{r}': \"true\" or \"virtual:N\"")),
                    },
                };
                let mut t = TransmissionNode::with_controller(lib, behaviors, &trans.id, controller.as_deref(), report, Range::Park, 0.0)?
                    .with_chassis(v.chassis.clone())
                    .named(name.clone());
                if let Some(a) = obd {
                    t = t.with_obd(a.clone());
                }
                let i = find(&mut buses, bus)?;
                buses[i].add(Box::new(t));
            }
            SimNode::Replay { name, message_set, bus, omit, .. } => {
                let r = ReplayNode::new(lib, message_set, omit)?.named(name.clone());
                let i = find(&mut buses, bus)?;
                buses[i].add(Box::new(r));
            }
        }
    }
    Ok(VehicleBuild { id: v.id.clone(), name: v.name.clone(), note: s.note.clone(), buses })
}

#[cfg(test)]
mod tests {
    use patina_re::sh::sh7058::board::CanPeer;

    use super::*;

    fn lib() -> Library {
        Library::load(concat!(env!("CARGO_MANIFEST_DIR"), "/../../defs")).unwrap()
    }

    #[test]
    fn a_transmission_answers_obd_where_its_vehicle_says() {
        let lib = lib();
        let rig = patina_re::rig::Rig::load(&lib, "nissan-ecm-vk56de-armada-2011", None).unwrap();
        let v = build(&lib, &patina_vendor::behaviors(&[&patina_nissan::Nissan]), "nissan-armada-2011", &rig).unwrap();
        let mut bus = v.buses.into_iter().next().unwrap();
        bus.from_wire(0x7df, vec![0x02, 0x01, 0x00, 0, 0, 0, 0, 0]);
        let mut out = Vec::new();
        bus.tick(0, &[], None, &mut out);
        let answers: Vec<_> = bus.take_for_wire().into_iter().filter(|f| f.0 == 0x7E9).collect();
        assert_eq!(answers, vec![(0x7E9, vec![0x06, 0x41, 0x00, 0x80, 0, 0, 0, 0])]);
        let tcu = bus.view().nodes.into_iter().find(|n| n.name == "TCU").unwrap();
        assert!(tcu.drives && tcu.status.iter().any(|l| l.contains("TCM-TransmisCtrl")), "{tcu:?}");
    }
}
