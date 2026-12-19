//! Nissan's RomRaider checksum types as generic checksums.

use std::collections::BTreeMap;

use patina_cal::import;
use patina_defs::Checksum;

use crate::xml;

/// A generic checksum, `skip` kept to what lies inside its range.
fn checksum(algorithm: &str, range: (u64, u64), at: u64, skip: Vec<(u64, u64)>) -> Checksum {
    let skip = skip.into_iter().filter(|(s, e)| *s >= range.0 && *e <= range.1).collect();
    Checksum { algorithm: algorithm.into(), range, at, skip, params: toml::Table::new() }
}

/// Nissan's checksum types as generic checksums, in an order where each is computed after
/// every checksum stored inside its range.
pub(crate) fn checksums(list: &[BTreeMap<String, String>], size: u64) -> Result<Vec<Checksum>, String> {
    if list.is_empty() {
        return Err("its checksums are not described, so a build could not be flashed safely".into());
    }
    let mut out = Vec::new();
    for c in list {
        let kind = c.get("type").map(|t| t.to_ascii_lowercase()).unwrap_or_default();
        let get = |k: &str| c.get(k).and_then(|v| xml::hex(v)).ok_or_else(|| format!("its {kind} checksum has no {k}"));
        // RomRaider reads words starting below `end`: the range ends at the last word's end.
        let words = |start: u64, end: u64, w: u64| start + (end.saturating_sub(start)).div_ceil(w) * w;
        match kind.as_str() {
            "std" | "alt" => {
                let (start, end, sum, xor) = (get("start")?, get("end")?, get("sumloc")?, get("xorloc")?);
                let end = words(start, end, 4);
                for loc in [sum, xor] {
                    if loc >= start && loc < end && (loc - start) % 4 != 0 {
                        return Err(format!("its {kind} checksum is not on a word boundary"));
                    }
                }
                out.push(checksum("sum32", (start, end), sum, vec![(xor, xor + 4)]));
                out.push(checksum("xor32", (start, end), xor, vec![(sum, sum + 4)]));
            }
            "alt2" => {
                let (start, end, sum, xor) = (get("start")?, get("end")?, get("sumloc")?, get("xorloc")?);
                let skip = c.get("skiploc").and_then(|v| xml::hex(v)).unwrap_or(0x20000);
                let end32 = words(start + 4, end, 4);
                let around = [(sum, sum + 4), (xor, xor + 4), (skip, skip + 4)];
                let others = |own: u64| around.iter().copied().filter(|(s, _)| *s != own).collect::<Vec<_>>();
                out.push(checksum("sum32", (start + 4, end32), sum, others(sum)));
                out.push(checksum("xor32", (start + 4, end32), xor, others(xor)));
                out.push(checksum("sum16", (start + 2, skip), start, vec![]));
                out.push(checksum("sum16", (skip + 2, words(skip + 2, end, 2)), skip, vec![]));
            }
            other => return Err(format!("its checksum type '{other}' is not supported yet")),
        }
    }
    for c in &out {
        if c.range.1 > size || c.slot().1 > size {
            return Err("a checksum lies past the end of the image".into());
        }
    }
    let order = import::checksum_order(&out)?;
    Ok(order.into_iter().map(|i| out[i].clone()).collect())
}
