//! Engines: speeds and torque.

use serde::Deserialize;

use crate::{Named, Provenance};

use super::{parse, provenance};

#[derive(Debug, Clone)]
pub struct EngineDef {
    pub id: String,
    pub name: String,
    pub idle_rpm: f64,
    pub redline_rpm: f64,
    pub speeds: Provenance,
    /// Full-load torque curve: (rpm, N·m), rpm ascending.
    pub torque_curve: Vec<(f64, f64)>,
    /// Torque at closed throttle near idle, N·m.
    pub idle_torque_nm: f64,
    /// Torque at closed throttle above idle (engine braking), N·m.
    pub overrun_torque_nm: f64,
    pub torque: Provenance,
    /// The engine as the simulator builds it (`[sim]`: wheels, firing order, mechanics, the
    /// throttle body). Passed through untouched: `patina-re`'s `rig` owns that schema.
    pub sim: Option<toml::Table>,
    pub note: String,
}

impl Named for EngineDef {
    fn id(&self) -> &str {
        &self.id
    }
    fn name(&self) -> &str {
        &self.name
    }
}

impl EngineDef {
    /// How many cylinders it has: the length of its `[sim]` firing order, when it has one.
    pub fn cylinders(&self) -> Option<usize> {
        self.sim.as_ref()?.get("firing_order")?.as_array().map(Vec::len).filter(|&n| n > 0)
    }

    /// Full-load torque at `rpm` (linear interpolation, clamped at the ends).
    pub fn full_load_torque(&self, rpm: f64) -> f64 {
        let c = &self.torque_curve;
        if rpm <= c[0].0 {
            return c[0].1;
        }
        for w in c.windows(2) {
            let ((r0, t0), (r1, t1)) = (w[0], w[1]);
            if rpm <= r1 {
                return t0 + (t1 - t0) * (rpm - r0) / (r1 - r0);
            }
        }
        c[c.len() - 1].1
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEngine {
    name: String,
    #[serde(default)]
    note: String,
    speeds: RawSpeeds,
    torque: RawTorque,
    sim: Option<toml::Table>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSpeeds {
    idle_rpm: f64,
    redline_rpm: f64,
    evidence: String,
    #[serde(default)]
    note: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTorque {
    curve: Vec<[f64; 2]>,
    idle_nm: f64,
    overrun_nm: f64,
    evidence: String,
    #[serde(default)]
    note: String,
}

pub(crate) fn parse_engine(id: &str, text: &str) -> Result<EngineDef, String> {
    let raw: RawEngine = parse(text)?;
    let curve: Vec<(f64, f64)> = raw.torque.curve.iter().map(|[r, t]| (*r, *t)).collect();
    if curve.len() < 2 || curve.windows(2).any(|w| w[1].0 <= w[0].0) {
        return Err("torque curve needs at least two points with rising rpm".into());
    }
    if raw.speeds.redline_rpm <= raw.speeds.idle_rpm {
        return Err("redline must be above idle".into());
    }
    Ok(EngineDef {
        id: id.to_string(),
        name: raw.name,
        idle_rpm: raw.speeds.idle_rpm,
        redline_rpm: raw.speeds.redline_rpm,
        speeds: provenance(&raw.speeds.evidence, &raw.speeds.note)?,
        torque_curve: curve,
        idle_torque_nm: raw.torque.idle_nm,
        overrun_torque_nm: raw.torque.overrun_nm,
        torque: provenance(&raw.torque.evidence, &raw.torque.note)?,
        sim: raw.sim,
        note: raw.note,
    })
}
