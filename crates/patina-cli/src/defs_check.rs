//! Everything `patina defs` checks beyond loading: what each definition names must be in this
//! build (behaviours, codecs, checksum algorithms, flash methods) and take what the definition
//! gives it, and every simulator section must load. Nothing is run and no image is read.

use patina_defs::Library;

/// Problems (a definition this build cannot act on) and warnings (one it can, without a part
/// the definitions describe).
#[derive(Debug, Default)]
pub struct Findings {
    pub problems: Vec<String>,
    pub warnings: Vec<String>,
}

/// `msg` under `place` ("controllers/x"), without the id the message may already start with.
fn at(place: &str, id: &str, msg: &str) -> String {
    let msg = msg.strip_prefix(&format!("{id}: ")).unwrap_or(msg);
    format!("{place}: {msg}")
}

pub fn check(lib: &Library, vendors: &[&dyn patina_vendor::Vendor]) -> Findings {
    let mut f = Findings::default();
    let behaviors = patina_vendor::behaviors(vendors);
    let known: Vec<&str> = behaviors.names().collect();
    let cal = patina_cal::Registry::new();
    let methods = patina_vendor::flash_methods(vendors);
    // Controllers whose simulator section is already reported: a vehicle around one would
    // only repeat it.
    let mut unrunnable: Vec<&str> = Vec::new();

    for (id, c) in lib.controllers() {
        let place = format!("controllers/{id}");
        if let Some(b) = &c.behavior {
            if !known.contains(&b.as_str()) {
                f.problems.push(format!("{place}: behavior '{b}' is not part of this build (it has: {})", known.join(", ")));
            }
        }
        if let Some(map) = &c.calibration {
            f.problems.extend(cal.check_map(map).iter().map(|p| format!("{place}: [calibration] {p}")));
        }
        if let Some(flash) = &c.flash {
            match methods.get(&flash.method) {
                None => f.problems.push(format!(
                    "{place}: [flash] method '{}' is not part of this build (it has: {})",
                    flash.method,
                    methods.ids().collect::<Vec<_>>().join(", ")
                )),
                Some(m) => {
                    if let Err(e) = m.check_params(&flash.params) {
                        f.problems.push(format!("{place}: {e}"));
                    }
                }
            }
        }
        let (problems, warnings) = patina_re::rig::check(lib, id);
        f.problems.extend(problems.iter().map(|p| at(&place, id, p)));
        if !problems.is_empty() {
            unrunnable.push(id);
        }
        f.warnings.extend(warnings.iter().map(|w| at(&place, id, w)));
        if c.sim.is_some() && problems.is_empty() {
            match patina_re::rig::Rig::load(lib, id, None).and_then(|r| patina_virtual::check::Limits::of(&r)) {
                Ok(_) => {}
                Err(e) => f.problems.push(at(&place, id, &e)),
            }
        }
    }
    for (id, p) in lib.patches() {
        f.problems.extend(cal.check_patch(p).iter().map(|x| format!("patches/{id}: {x}")));
    }
    for id in lib.vehicles().keys() {
        if patina_virtual::vehicle::firmware(lib, id).is_some_and(|c| unrunnable.contains(&c.as_str())) {
            continue;
        }
        if let Err(e) = patina_virtual::vehicle::check(lib, &behaviors, id) {
            f.problems.push(format!("vehicles/{id}: {}", e.strip_prefix(&format!("vehicle '{id}': ")).unwrap_or(&e)));
        }
    }
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo_lib() -> Library {
        Library::load(concat!(env!("CARGO_MANIFEST_DIR"), "/../../defs")).unwrap()
    }

    #[test]
    fn the_repository_definitions_check_clean() {
        let f = check(&repo_lib(), crate::VENDORS);
        assert!(f.problems.is_empty() && f.warnings.is_empty(), "{f:?}");
    }

    #[test]
    fn names_this_build_lacks_are_problems() {
        let mut lib = repo_lib();
        let c = lib.controller_mut("nissan-tcu-re5r05a").unwrap();
        c.behavior = Some("nissan-legacy-tcuu".into());
        let ecm = lib.controller_mut("nissan-ecm-vk56de-armada-2011").unwrap();
        ecm.flash.as_mut().unwrap().method = "nissan-ncs".into();
        let p = check(&lib, crate::VENDORS).problems.join("\n");
        assert!(p.contains("controllers/nissan-tcu-re5r05a: behavior 'nissan-legacy-tcuu' is not part of this build"), "{p}");
        assert!(p.contains("controllers/nissan-ecm-vk56de-armada-2011: [flash] method 'nissan-ncs' is not part of this build"), "{p}");

        let mut lib = repo_lib();
        let v = lib.vehicle_mut("nissan-armada-2011").unwrap();
        let replay = v.sim.as_mut().unwrap().nodes.iter_mut().find_map(|n| match n {
            patina_defs::SimNode::Replay { message_set, .. } => Some(message_set),
            _ => None,
        });
        *replay.unwrap() = "nissan-body".into();
        let p = check(&lib, crate::VENDORS).problems.join("\n");
        assert!(p.contains("vehicles/nissan-armada-2011:") && p.contains("nissan-body"), "{p}");
    }
}
