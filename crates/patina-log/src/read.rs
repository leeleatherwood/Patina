//! Reading the numeric channels of an MDF 4 file back, through the `mf4-rs` crate.

use std::path::Path;

use mf4_rs::{DecodedValue, Mdf, ReadOptions};
use patina_core::Quantity;

/// One numeric channel of a log, with its own sample times.
#[derive(Clone, Debug)]
pub struct Series {
    /// The channel group's name, when it has one.
    pub group: String,
    pub name: String,
    pub unit: String,
    /// What it measures, when the channel's comment names a quantity, as Patina's logs do.
    pub quantity: Option<Quantity>,
    /// Seconds from the first sample [`read_signals`] returns, of any channel.
    pub time: Vec<f64>,
    pub values: Vec<f64>,
}

/// Every numeric channel of the MDF 4 file at `path`, with at least one sample. Bus-logging
/// structures (CAN frames) and text channels are left out.
pub fn read_signals(path: &Path) -> Result<Vec<Series>, String> {
    let name = path.to_str().ok_or_else(|| format!("{} is not a UTF-8 path", path.display()))?;
    let mdf = Mdf::from_file(name).map_err(|e| format!("cannot read {}: {e:?}", path.display()))?;
    let groups = mdf.groups().map_err(|e| format!("cannot read {}: {e:?}", path.display()))?;
    let mut out = Vec::new();
    for (g, info) in groups.iter().enumerate() {
        for ch in info.channels.iter().filter(|c| !c.is_master && (c.data_type.contains("Integer") || c.data_type.contains("Float"))) {
            let Some(ch_name) = &ch.name else { continue };
            let signal = mdf.read(ch_name, &ReadOptions::new().group(g)).map_err(|e| format!("cannot read {ch_name}: {e:?}"))?;
            let mut time = Vec::with_capacity(signal.values.len());
            let mut values = Vec::with_capacity(signal.values.len());
            for (t, v) in signal.timestamps.iter().zip(&signal.values) {
                let v = match v {
                    Some(DecodedValue::Float(v)) => *v,
                    Some(DecodedValue::UnsignedInteger(v)) => *v as f64,
                    Some(DecodedValue::SignedInteger(v)) => *v as f64,
                    _ => continue,
                };
                // A value the sender marked invalid is logged as NaN: no sample.
                if !v.is_finite() {
                    continue;
                }
                time.push(*t);
                values.push(v);
            }
            if time.is_empty() {
                continue;
            }
            out.push(Series {
                group: info.name.clone().unwrap_or_default(),
                name: ch_name.clone(),
                unit: ch.unit.clone().unwrap_or_default(),
                quantity: ch.comment.as_deref().and_then(quantity),
                time,
                values,
            });
        }
    }
    let t0 = out.iter().map(|s| s.time[0]).fold(f64::INFINITY, f64::min);
    for s in &mut out {
        for t in &mut s.time {
            *t -= t0;
        }
    }
    Ok(out)
}

/// The quantity a channel comment names: `<e name="quantity">engine_speed</e>`.
fn quantity(comment: &str) -> Option<Quantity> {
    const KEY: &str = "<e name=\"quantity\">";
    let rest = &comment[comment.find(KEY)? + KEY.len()..];
    rest[..rest.find('<')?].trim().parse().ok()
}
