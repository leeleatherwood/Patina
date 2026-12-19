//! Transmissions: ratios, shift calibration, elements, solenoids, converter.

use patina_core::Evidence;
use serde::Deserialize;

use crate::{Named, Provenance};

use super::{parse, provenance};

/// Shift behaviour for the simulator. Invented unless graded otherwise.
#[derive(Debug, Clone, PartialEq)]
pub struct ShiftCalibration {
    pub shift_time_ms: u64,
    /// Upshift turbine speed at 0 % and 100 % pedal, rpm.
    pub upshift_rpm: (f64, f64),
    /// Downshift below this fraction of where the upshift into the current gear landed.
    pub downshift_margin: f64,
    /// Torque-reduction request at full pedal; half of it at closed pedal.
    pub torque_cut: f64,
    pub lockup_from_gear: u8,
    pub lockup_min_turbine_rpm: f64,
    /// Gear held in limp mode.
    pub limp_gear: u8,
    pub provenance: Provenance,
}

/// The shift elements (clutches and brakes) and which are applied in each gear.
#[derive(Debug, Clone, PartialEq)]
pub struct ShiftElements {
    /// Every element, by its name (`"A"`, `"B"` …).
    pub names: Vec<String>,
    /// The ones that are brakes (hold a member to the case); the rest are clutches.
    pub brakes: Vec<String>,
    /// Applied in forward gear n, at index n − 1.
    pub forward: Vec<Vec<String>>,
    pub reverse: Vec<String>,
    pub neutral: Vec<String>,
    pub provenance: Provenance,
}

impl ShiftElements {
    /// Elements applied in forward `gear` (1-based); empty for a gear the box does not have.
    pub fn applied(&self, gear: u8) -> &[String] {
        usize::from(gear).checked_sub(1).and_then(|k| self.forward.get(k)).map_or(&[], Vec::as_slice)
    }

    /// A shift from `from` to `to`: (elements released, elements applied).
    pub fn change(&self, from: u8, to: u8) -> (Vec<&str>, Vec<&str>) {
        let (a, b) = (self.applied(from), self.applied(to));
        let off = a.iter().filter(|e| !b.contains(e)).map(String::as_str).collect();
        let on = b.iter().filter(|e| !a.contains(e)).map(String::as_str).collect();
        (off, on)
    }

    pub fn is_brake(&self, element: &str) -> bool {
        self.brakes.iter().any(|b| b == element)
    }
}

/// The shift solenoids and the gear each combination of their states engages.
#[derive(Debug, Clone, PartialEq)]
pub struct ShiftSolenoids {
    /// The solenoids, by the names a controller's board wires them as.
    pub names: Vec<String>,
    /// For each forward gear, 1st first: each solenoid on (true) or off, in `names`' order.
    pub gears: Vec<Vec<bool>>,
    /// How long the change from one gear to the next takes once the solenoids switch, ms.
    pub shift_time_ms: f64,
    pub provenance: Provenance,
}

impl ShiftSolenoids {
    /// The forward gear (1-based) the solenoids' states select, if any does.
    pub fn gear(&self, on: &[bool]) -> Option<u8> {
        self.gears.iter().position(|g| g.as_slice() == on).map(|i| i as u8 + 1)
    }
}

/// The torque converter and its lock-up clutch, as the simulator models them.
#[derive(Debug, Clone, PartialEq)]
pub struct Converter {
    /// Capacity factor, rpm / sqrt(N·m): a stalled converter absorbs 1 N·m at K rpm, 4 N·m at 2·K.
    pub k_factor: f64,
    /// Torque ratio at stall.
    pub stall_torque_ratio: f64,
    /// Speed ratio (turbine / engine) from which it no longer multiplies torque.
    pub coupling_speed_ratio: f64,
    /// The lock-up clutch: torque per rpm of slip, and the most it carries.
    pub lockup_nm_per_rpm: f64,
    pub lockup_max_nm: f64,
    pub provenance: Provenance,
}

impl Default for Converter {
    /// The simulator's generic converter (about 2200 rpm stall at 250 N·m) [I].
    fn default() -> Converter {
        Converter {
            k_factor: 140.0,
            stall_torque_ratio: 2.0,
            coupling_speed_ratio: 0.85,
            lockup_nm_per_rpm: 2.0,
            lockup_max_nm: 700.0,
            provenance: Provenance { evidence: Evidence::Inferred, note: "the simulator's generic converter".into() },
        }
    }
}

#[derive(Debug, Clone)]
pub struct TransmissionDef {
    pub id: String,
    pub name: String,
    /// Default controller (a `tcu`), if the transmission has its own.
    pub controller: Option<String>,
    pub max_input_torque_nm: Option<f64>,
    /// Forward ratios, 1st first.
    pub ratios: Vec<f64>,
    /// The reverse ratio's magnitude, when known.
    pub reverse_ratio: Option<f64>,
    pub ratios_provenance: Provenance,
    /// The behaviour simulator's shift calibration (patina-sim's gearbox and its mock TCU).
    /// A transmission whose controller's code is run shifts by that code instead.
    pub shift: Option<ShiftCalibration>,
    /// Its shift elements, when the definition gives them.
    pub elements: Option<ShiftElements>,
    /// Which gear the shift solenoids' states select, for a transmission whose controller
    /// switches them (its gearbox then simulated from the controller's outputs).
    pub solenoids: Option<ShiftSolenoids>,
    /// Its converter (the simulator's generic one when the definition gives none).
    pub converter: Converter,
    pub note: String,
}

impl Named for TransmissionDef {
    fn id(&self) -> &str {
        &self.id
    }
    fn name(&self) -> &str {
        &self.name
    }
}

impl TransmissionDef {
    pub fn gears(&self) -> u8 {
        self.ratios.len() as u8
    }

    /// Ratio of `gear` (clamped to the available gears).
    pub fn ratio(&self, gear: u8) -> f64 {
        self.ratios[(gear.clamp(1, self.gears()) - 1) as usize]
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTransmission {
    name: String,
    controller: Option<String>,
    max_input_torque_nm: Option<f64>,
    #[serde(default)]
    note: String,
    ratios: RawRatios,
    shift: Option<RawShift>,
    elements: Option<RawElements>,
    converter: Option<RawConverter>,
    solenoids: Option<RawSolenoids>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSolenoids {
    names: Vec<String>,
    gears: Vec<Vec<u8>>,
    shift_time_ms: f64,
    evidence: String,
    #[serde(default)]
    note: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawElements {
    names: Vec<String>,
    #[serde(default)]
    brakes: Vec<String>,
    forward: Vec<Vec<String>>,
    #[serde(default)]
    reverse: Vec<String>,
    #[serde(default)]
    neutral: Vec<String>,
    evidence: String,
    #[serde(default)]
    note: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConverter {
    k_factor: f64,
    stall_torque_ratio: f64,
    coupling_speed_ratio: f64,
    lockup_nm_per_rpm: f64,
    lockup_max_nm: f64,
    evidence: String,
    #[serde(default)]
    note: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRatios {
    forward: Vec<f64>,
    /// The reverse ratio's magnitude.
    reverse: Option<f64>,
    evidence: String,
    #[serde(default)]
    note: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawShift {
    shift_time_ms: u64,
    upshift_rpm: [f64; 2],
    downshift_margin: f64,
    torque_cut: f64,
    lockup_from_gear: u8,
    lockup_min_turbine_rpm: f64,
    limp_gear: u8,
    evidence: String,
    #[serde(default)]
    note: String,
}

pub(crate) fn parse_transmission(id: &str, text: &str) -> Result<TransmissionDef, String> {
    let raw: RawTransmission = parse(text)?;
    let r = &raw.ratios.forward;
    if r.is_empty() || r.len() > 15 || r.iter().any(|x| *x <= 0.0) {
        return Err("ratios.forward needs 1–15 positive ratios".into());
    }
    if r.windows(2).any(|w| w[1] >= w[0]) {
        return Err("ratios.forward must fall from 1st to top gear".into());
    }
    let gears = r.len() as u8;
    let shift = match raw.shift {
        Some(s) => {
            if !(1..=gears).contains(&s.limp_gear) || !(1..=gears).contains(&s.lockup_from_gear) {
                return Err(format!("shift.limp_gear and lockup_from_gear must be 1–{gears}"));
            }
            if !(0.0..1.0).contains(&s.downshift_margin) || !(0.0..=1.0).contains(&s.torque_cut) {
                return Err("shift.downshift_margin must be in [0, 1) and torque_cut in [0, 1]".into());
            }
            Some(ShiftCalibration {
                shift_time_ms: s.shift_time_ms,
                upshift_rpm: (s.upshift_rpm[0], s.upshift_rpm[1]),
                downshift_margin: s.downshift_margin,
                torque_cut: s.torque_cut,
                lockup_from_gear: s.lockup_from_gear,
                lockup_min_turbine_rpm: s.lockup_min_turbine_rpm,
                limp_gear: s.limp_gear,
                provenance: provenance(&s.evidence, &s.note)?,
            })
        }
        None => None,
    };
    if raw.controller.is_some() && shift.is_none() {
        return Err("a transmission with its own controller needs [shift] (the behaviour simulator's calibration)".into());
    }
    let solenoids = match raw.solenoids {
        Some(s) => {
            if s.names.is_empty() || s.gears.len() != r.len() || s.gears.iter().any(|g| g.len() != s.names.len() || g.iter().any(|&b| b > 1)) {
                return Err(format!("solenoids.gears needs one row per forward gear ({}), each a 0 or 1 per solenoid in names", r.len()));
            }
            let gears: Vec<Vec<bool>> = s.gears.iter().map(|g| g.iter().map(|&b| b == 1).collect()).collect();
            if gears.iter().enumerate().any(|(i, g)| gears[..i].contains(g)) {
                return Err("solenoids.gears: two gears with the same solenoid states".into());
            }
            if s.shift_time_ms <= 0.0 {
                return Err("solenoids.shift_time_ms must be positive".into());
            }
            Some(ShiftSolenoids { names: s.names, gears, shift_time_ms: s.shift_time_ms, provenance: provenance(&s.evidence, &s.note)? })
        }
        None => None,
    };
    if raw.ratios.reverse.is_some_and(|x| x <= 0.0) {
        return Err("ratios.reverse is the reverse ratio's magnitude: positive".into());
    }
    let elements = match raw.elements {
        None => None,
        Some(e) => Some(elements(e, gears)?),
    };
    let converter = match raw.converter {
        None => Converter::default(),
        Some(c) => {
            let ok = c.k_factor > 0.0
                && c.stall_torque_ratio >= 1.0
                && (0.0..1.0).contains(&c.coupling_speed_ratio)
                && c.coupling_speed_ratio > 0.0
                && c.lockup_nm_per_rpm > 0.0
                && c.lockup_max_nm > 0.0;
            if !ok {
                return Err("converter: k_factor, lockup_nm_per_rpm, lockup_max_nm > 0; stall_torque_ratio >= 1; coupling_speed_ratio in (0, 1)".into());
            }
            Converter {
                k_factor: c.k_factor,
                stall_torque_ratio: c.stall_torque_ratio,
                coupling_speed_ratio: c.coupling_speed_ratio,
                lockup_nm_per_rpm: c.lockup_nm_per_rpm,
                lockup_max_nm: c.lockup_max_nm,
                provenance: provenance(&c.evidence, &c.note)?,
            }
        }
    };
    Ok(TransmissionDef {
        id: id.to_string(),
        name: raw.name,
        controller: raw.controller,
        max_input_torque_nm: raw.max_input_torque_nm,
        ratios_provenance: provenance(&raw.ratios.evidence, &raw.ratios.note)?,
        reverse_ratio: raw.ratios.reverse,
        elements,
        converter,
        ratios: raw.ratios.forward,
        shift,
        solenoids,
        note: raw.note,
    })
}

fn elements(e: RawElements, gears: u8) -> Result<ShiftElements, String> {
    let mut seen = std::collections::BTreeSet::new();
    if e.names.is_empty() || !e.names.iter().all(|n| !n.is_empty() && seen.insert(n.as_str())) {
        return Err("elements.names: one or more distinct names".into());
    }
    if e.forward.len() != usize::from(gears) {
        return Err(format!("elements.forward lists {} gears; ratios.forward has {gears}", e.forward.len()));
    }
    let known = |set: &[String], what: &str| -> Result<(), String> {
        let mut here = std::collections::BTreeSet::new();
        for x in set {
            if !e.names.contains(x) {
                return Err(format!("elements.{what}: '{x}' is not in elements.names"));
            }
            if !here.insert(x) {
                return Err(format!("elements.{what}: '{x}' twice"));
            }
        }
        Ok(())
    };
    known(&e.brakes, "brakes")?;
    known(&e.reverse, "reverse")?;
    known(&e.neutral, "neutral")?;
    for (k, g) in e.forward.iter().enumerate() {
        known(g, &format!("forward[{}]", k + 1))?;
        if g.is_empty() {
            return Err(format!("elements.forward: gear {} applies nothing", k + 1));
        }
    }
    Ok(ShiftElements {
        names: e.names,
        brakes: e.brakes,
        forward: e.forward,
        reverse: e.reverse,
        neutral: e.neutral,
        provenance: provenance(&e.evidence, &e.note)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transmission_ratios_must_fall() {
        let text = r#"
            name = "T"
            [ratios]
            forward = [3.0, 2.0, 2.5]
            evidence = "I"
            [shift]
            shift_time_ms = 400
            upshift_rpm = [1200, 5600]
            downshift_margin = 0.75
            torque_cut = 0.35
            lockup_from_gear = 3
            lockup_min_turbine_rpm = 1100
            limp_gear = 3
            evidence = "I"
        "#;
        assert!(parse_transmission("t", text).unwrap_err().contains("fall"));
    }
}
