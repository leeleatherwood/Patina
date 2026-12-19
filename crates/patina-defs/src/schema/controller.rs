//! Controllers: identity, profile (gear coding, torque cut, monitors, plausibility), calibration.

use patina_core::{GearCoding, GearState};
use serde::Deserialize;

use std::collections::BTreeMap;

use crate::{
    Named, Provenance,
    calibration::{self, CalibrationMap, RawCalibration, StandardTable},
};

use super::{parse, provenance};

/// What the ECM does with a TCU's torque-reduction request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CutGate {
    /// Applied only while the reported target gear is above the engaged gear.
    UpshiftOnly,
    /// Applied whenever requested.
    Always,
    /// Ignored.
    Never,
}

/// What a monitor does when its messages stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MonitorAction {
    /// Set the DTC only.
    Dtc,
    /// Set the DTC and fall back to a limp mode.
    Limp,
}

/// A communication monitor: if any of `messages` is not received for `timeout_ms`, set `dtc`.
#[derive(Debug, Clone, PartialEq)]
pub struct Monitor {
    pub messages: Vec<String>,
    pub timeout_ms: u64,
    pub dtc: String,
    pub action: MonitorAction,
    pub provenance: Provenance,
}

/// A gear-ratio plausibility check (engine speed vs output speed × table ratio).
#[derive(Debug, Clone, PartialEq)]
pub struct Plausibility {
    pub enabled: bool,
    /// Allowed relative error.
    pub tolerance: f64,
    pub min_gear: u8,
    pub min_output_rpm: f64,
    pub sustain_ms: u64,
    pub dtc: String,
    pub provenance: Provenance,
}

/// What a controller accepts and does: used by the planner and by simulated controllers.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Profile {
    pub gear_coding: Option<(GearCoding, Provenance)>,
    pub torque_cut_gate: Option<(CutGate, Provenance)>,
    /// The controller's internal gear-ratio table, 1st gear first.
    pub ratio_table: Option<(Vec<f64>, Provenance)>,
    pub ratio_plausibility: Option<Plausibility>,
    pub monitors: Vec<Monitor>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Identity {
    pub part_number: Option<String>,
    pub calibration_id: Option<String>,
    pub cvn: Option<u32>,
    pub cpu: Option<String>,
    pub provenance: Option<Provenance>,
}

#[derive(Debug, Clone)]
pub struct ControllerDef {
    pub id: String,
    pub name: String,
    /// "ecm", "tcu", …
    pub kind: String,
    /// Code family (selects vendor code such as flash methods, later).
    pub family: Option<String>,
    /// Simulated behaviour implemented in a vendor crate, e.g. "nissan-legacy-ecm".
    pub behavior: Option<String>,
    pub message_set: Option<String>,
    pub identity: Identity,
    pub profile: Profile,
    /// Behaviour-specific parameters, passed through untouched.
    pub params: toml::Table,
    /// Where its calibration tables are in its image, when known.
    pub calibration: Option<CalibrationMap>,
    /// How to run its images on a simulated board (`[sim]`: chip, board, wiring to the engine,
    /// the software it identifies). Passed through untouched: the simulator (`patina-re`'s
    /// `rig`) owns that schema and checks it.
    pub sim: Option<toml::Table>,
    /// How it is read and reprogrammed over its bus, when a method is known (`[flash]`).
    pub flash: Option<crate::flash::FlashDef>,
    pub note: String,
}

impl Named for ControllerDef {
    fn id(&self) -> &str {
        &self.id
    }
    fn name(&self) -> &str {
        &self.name
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawController {
    name: String,
    kind: String,
    family: Option<String>,
    behavior: Option<String>,
    message_set: Option<String>,
    #[serde(default)]
    note: String,
    identity: Option<RawIdentity>,
    #[serde(default)]
    profile: RawProfile,
    #[serde(default)]
    params: toml::Table,
    calibration: Option<RawCalibration>,
    sim: Option<toml::Table>,
    flash: Option<crate::flash::RawFlash>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawIdentity {
    part_number: Option<String>,
    calibration_id: Option<String>,
    cvn: Option<u32>,
    cpu: Option<String>,
    evidence: Option<String>,
    #[serde(default)]
    note: String,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawProfile {
    gear_codes: Option<RawGearCodes>,
    torque_cut: Option<RawTorqueCut>,
    ratio_table: Option<RawRatioTable>,
    ratio_plausibility: Option<RawPlausibility>,
    #[serde(rename = "monitor", default)]
    monitors: Vec<RawMonitor>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawGearCodes {
    park_neutral: Vec<u8>,
    reverse: Vec<u8>,
    forward_max: u8,
    /// Gear an unknown code is read as: "P/N", "R" or a forward gear number.
    unknown_as: toml::Value,
    evidence: String,
    #[serde(default)]
    note: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTorqueCut {
    gate: String,
    evidence: String,
    #[serde(default)]
    note: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRatioTable {
    ratios: Vec<f64>,
    evidence: String,
    #[serde(default)]
    note: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPlausibility {
    #[serde(default)]
    enabled: bool,
    tolerance: f64,
    min_gear: u8,
    min_output_rpm: f64,
    sustain_ms: u64,
    dtc: String,
    evidence: String,
    #[serde(default)]
    note: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMonitor {
    messages: Vec<String>,
    timeout_ms: u64,
    dtc: String,
    #[serde(default = "dtc_action")]
    action: String,
    evidence: String,
    #[serde(default)]
    note: String,
}

fn dtc_action() -> String {
    "dtc".into()
}

fn gear_state(v: &toml::Value) -> Result<GearState, String> {
    match v {
        toml::Value::Integer(n) if (1..=15).contains(n) => Ok(GearState::Forward(*n as u8)),
        toml::Value::String(s) if s.eq_ignore_ascii_case("P/N") => Ok(GearState::ParkNeutral),
        toml::Value::String(s) if s.eq_ignore_ascii_case("R") => Ok(GearState::Reverse),
        other => Err(format!("gear '{other}': use \"P/N\", \"R\" or a forward gear 1-15")),
    }
}

pub(crate) fn parse_controller(id: &str, text: &str, tables: &BTreeMap<String, StandardTable>) -> Result<ControllerDef, crate::TableError> {
    let raw: RawController = parse(text)?;
    let flash = raw.flash.map(crate::flash::parse_flash).transpose()?;
    // A controller known only well enough to reprogram still has a map: no tables, its
    // software and sums (FlashDef::map).
    let calibration = match raw.calibration.map(|c| calibration::calibration(c, tables)).transpose()? {
        Some(c) => Some(c),
        None => flash.as_ref().map(crate::flash::FlashDef::map),
    };
    if raw.behavior.is_some() && raw.message_set.is_none() {
        return Err("a controller with a behavior needs a message_set".to_string().into());
    }
    let p = raw.profile;
    let gear_coding = match p.gear_codes {
        Some(g) => {
            let coding = GearCoding { park_neutral: g.park_neutral, reverse: g.reverse, forward_max: g.forward_max, unknown_as: gear_state(&g.unknown_as)? };
            coding.validate()?;
            Some((coding, provenance(&g.evidence, &g.note)?))
        }
        None => None,
    };
    let torque_cut_gate = match p.torque_cut {
        Some(t) => {
            let gate = match t.gate.as_str() {
                "upshift-only" => CutGate::UpshiftOnly,
                "always" => CutGate::Always,
                "never" => CutGate::Never,
                other => {
                    return Err(format!("torque_cut gate '{other}': use upshift-only, always or never").into());
                }
            };
            Some((gate, provenance(&t.evidence, &t.note)?))
        }
        None => None,
    };
    let ratio_table = match p.ratio_table {
        Some(r) => {
            if r.ratios.is_empty() || r.ratios.iter().any(|x| *x <= 0.0) {
                return Err("ratio_table ratios must be positive and non-empty".to_string().into());
            }
            Some((r.ratios, provenance(&r.evidence, &r.note)?))
        }
        None => None,
    };
    let ratio_plausibility = match p.ratio_plausibility {
        Some(r) => Some(Plausibility {
            enabled: r.enabled,
            tolerance: r.tolerance,
            min_gear: r.min_gear,
            min_output_rpm: r.min_output_rpm,
            sustain_ms: r.sustain_ms,
            dtc: r.dtc,
            provenance: provenance(&r.evidence, &r.note)?,
        }),
        None => None,
    };
    let mut monitors = Vec::new();
    for m in p.monitors {
        let action = match m.action.as_str() {
            "dtc" => MonitorAction::Dtc,
            "limp" => MonitorAction::Limp,
            other => return Err(format!("monitor action '{other}': use dtc or limp").into()),
        };
        if m.messages.is_empty() {
            return Err(format!("monitor for {} lists no messages", m.dtc).into());
        }
        monitors.push(Monitor { messages: m.messages, timeout_ms: m.timeout_ms, dtc: m.dtc, action, provenance: provenance(&m.evidence, &m.note)? });
    }
    let identity = match raw.identity {
        Some(i) => Identity {
            provenance: match &i.evidence {
                Some(e) => Some(provenance(e, &i.note)?),
                None => None,
            },
            part_number: i.part_number,
            calibration_id: i.calibration_id,
            cvn: i.cvn,
            cpu: i.cpu,
        },
        None => Identity::default(),
    };
    Ok(ControllerDef {
        id: id.to_string(),
        name: raw.name,
        kind: raw.kind,
        family: raw.family,
        behavior: raw.behavior,
        message_set: raw.message_set,
        identity,
        profile: Profile { gear_coding, torque_cut_gate, ratio_table, ratio_plausibility, monitors },
        params: raw.params,
        calibration,
        sim: raw.sim,
        flash,
        note: raw.note,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn controller_profile_parses() {
        let text = r#"
            name = "ECM"
            kind = "ecm"
            behavior = "x"
            message_set = "m"
            [profile]
            gear_codes = { park_neutral = [0, 10], reverse = [9], forward_max = 7, unknown_as = 1, evidence = "O" }
            torque_cut = { gate = "upshift-only", evidence = "O" }
            [[profile.monitor]]
            messages = ["A"]
            timeout_ms = 1000
            dtc = "U1001"
            evidence = "I"
        "#;
        let c = parse_controller("ecm", text, &BTreeMap::new()).unwrap();
        let (g, _) = c.profile.gear_coding.unwrap();
        assert_eq!(g.decode(8), GearState::Forward(1));
        assert_eq!(c.profile.torque_cut_gate.unwrap().0, CutGate::UpshiftOnly);
        assert_eq!(c.profile.monitors[0].action, MonitorAction::Dtc);
        let bad = text.replace("upshift-only", "sometimes");
        assert!(parse_controller("ecm", &bad, &BTreeMap::new()).unwrap_err().message.contains("sometimes"));
    }

    #[test]
    fn numeric_ids_and_signatures() {
        let gm = |id: &str, sig: &str| {
            format!(
                "name = \"P\"\nkind = \"pcm\"\n[calibration]\nsize = 0x1000\nendian = \"big\"\n\
                 id = {{ {id} }}\nsignature = [{sig}]\nevidence = \"O\"\n"
            )
        };
        let c =
            parse_controller("p", &gm("at = 4, len = 4, format = \"number\", known = [\"12587603\"]", "{ at = 0xffe, bytes = \"4A FC\" }"), &BTreeMap::new())
                .unwrap();
        let m = c.calibration.unwrap();
        assert_eq!(m.id.unwrap().format, crate::IdFormat::Number);
        assert_eq!(m.signature, vec![(0xffe, vec![0x4a, 0xfc])]);
        let bad = |id: &str, sig: &str| parse_controller("p", &gm(id, sig), &BTreeMap::new()).unwrap_err().message;
        assert!(bad("at = 4, len = 2, format = \"number\", known = [\"70000\"]", "").contains("fit in len"));
        assert!(bad("at = 4, len = 4, format = \"number\", known = [\"OS1\"]", "").contains("decimal"));
        assert!(bad("at = 4, len = 4", "{ at = 0, bytes = \"4AF\" }").contains("hex digits"));
        assert!(bad("at = 4, len = 4", "{ at = 0xfff, bytes = \"4AFC\" }").contains("past the end"));
    }
}
