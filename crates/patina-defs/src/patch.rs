//! Patches (`patches/`): byte edits to one software version's image, as data.
//!
//! A patch names the controller it is for, what a stock image it applies to holds (its software
//! signature, optionally its exact SHA-256), every edit with the bytes it expects to find and
//! the bytes it puts there, and the checksums to recompute afterwards, in order. Applying one
//! (`patina_cal::Registry::apply_patch`) refuses an image that does not match, so a patch can
//! only ever change the image it was worked out on.

use serde::Deserialize;

use crate::{
    Named, Provenance,
    calibration::{Checksum, Endian, RawChecksum, parse_checksums},
};

/// A patch: edits to one software version's image.
#[derive(Debug, Clone, PartialEq)]
pub struct PatchDef {
    pub id: String,
    pub name: String,
    /// The controller definition whose images it applies to.
    pub controller: String,
    /// The image's size in bytes.
    pub size: u64,
    pub endian: Endian,
    /// Bytes a stock image it applies to holds (the software signature), checked first.
    pub matches: Vec<(u64, Vec<u8>)>,
    /// The exact stock image it was worked out on, when given: anything else is refused.
    pub stock_sha256: Option<String>,
    /// In address order; no two overlap.
    pub edits: Vec<Edit>,
    /// Recomputed after the edits, in this order (a later one may cover an earlier one's place).
    pub checksums: Vec<Checksum>,
    pub provenance: Provenance,
}

/// One edit: `old` must be at `at` before, `new` is there after.
#[derive(Debug, Clone, PartialEq)]
pub struct Edit {
    /// A short name tying edits that belong together (`S1`, `R2`…), from the patch's notes.
    pub site: String,
    pub at: u64,
    pub old: Vec<u8>,
    pub new: Vec<u8>,
    pub note: String,
}

impl PatchDef {
    /// The bytes the patch changes or recomputes: its edits and its checksums' places.
    pub fn touched(&self) -> Vec<(u64, u64)> {
        let mut v: Vec<(u64, u64)> = self.edits.iter().map(|e| (e.at, e.at + e.new.len() as u64)).collect();
        v.extend(self.checksums.iter().map(Checksum::slot));
        v.sort();
        v
    }
}

impl Named for PatchDef {
    fn id(&self) -> &str {
        &self.id
    }
    fn name(&self) -> &str {
        &self.name
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPatch {
    name: String,
    controller: String,
    size: u64,
    endian: String,
    #[serde(rename = "match")]
    matches: Vec<RawMatch>,
    stock_sha256: Option<String>,
    evidence: String,
    #[serde(default)]
    note: String,
    #[serde(rename = "edit")]
    edits: Vec<RawEdit>,
    #[serde(rename = "checksum", default)]
    checksums: Vec<RawChecksum>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawMatch {
    at: u64,
    text: Option<String>,
    bytes: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEdit {
    site: String,
    at: u64,
    old: String,
    new: String,
    #[serde(default)]
    note: String,
}

fn hex(s: &str, what: &str) -> Result<Vec<u8>, String> {
    let h: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes: Option<Vec<u8>> = (h.len().is_multiple_of(2) && !h.is_empty())
        .then(|| (0..h.len()).step_by(2).map(|i| u8::from_str_radix(h.get(i..i + 2)?, 16).ok()).collect())
        .flatten();
    bytes.ok_or_else(|| format!("{what}: hex digits, two per byte"))
}

/// `match = [{ at, text | bytes }]`: bytes at places, inside an image of `size` bytes.
pub(crate) fn parse_matches(raw: &[RawMatch], size: u64) -> Result<Vec<(u64, Vec<u8>)>, String> {
    let mut matches = Vec::new();
    for m in raw {
        let what = format!("match at {:#x}", m.at);
        let bytes = match (&m.text, &m.bytes) {
            (Some(t), None) if !t.is_empty() => t.as_bytes().to_vec(),
            (None, Some(b)) => hex(b, &what)?,
            _ => return Err(format!("{what}: give text or bytes")),
        };
        if m.at + bytes.len() as u64 > size {
            return Err(format!("{what}: past the end of the image ({size:#x} bytes)"));
        }
        matches.push((m.at, bytes));
    }
    Ok(matches)
}

pub(crate) fn parse_patch(id: &str, text: &str) -> Result<PatchDef, String> {
    let raw: RawPatch = toml::from_str(text).map_err(|e| e.to_string().trim_end().to_string())?;
    let endian = match raw.endian.as_str() {
        "big" => Endian::Big,
        "little" => Endian::Little,
        other => return Err(format!("endian '{other}': use big or little")),
    };
    let inside = |at: u64, len: u64, what: &str| {
        if at + len > raw.size { Err(format!("{what}: past the end of the image ({:#x} bytes)", raw.size)) } else { Ok(()) }
    };
    let matches = parse_matches(&raw.matches, raw.size)?;
    if matches.is_empty() {
        return Err("a patch needs at least one match: the software it is for".into());
    }
    let stock_sha256 = match raw.stock_sha256 {
        Some(s) if s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit()) => Some(s.to_ascii_lowercase()),
        Some(_) => return Err("stock_sha256: 64 hex digits".into()),
        None => None,
    };
    let mut edits = Vec::new();
    for e in raw.edits {
        let what = format!("edit {} at {:#x}", e.site, e.at);
        let (old, new) = (hex(&e.old, &format!("{what} old"))?, hex(&e.new, &format!("{what} new"))?);
        if old.len() != new.len() {
            return Err(format!("{what}: old and new differ in length"));
        }
        if old == new {
            return Err(format!("{what}: changes nothing"));
        }
        if e.site.trim().is_empty() {
            return Err(format!("edit at {:#x}: name its site", e.at));
        }
        inside(e.at, old.len() as u64, &what)?;
        edits.push(Edit { site: e.site, at: e.at, old, new, note: e.note });
    }
    if edits.is_empty() {
        return Err("a patch without edits".into());
    }
    edits.sort_by_key(|e| e.at);
    let checksums = parse_checksums(raw.checksums)?;
    for c in &checksums {
        inside(c.range.0, c.range.1 - c.range.0, &format!("checksum at {:#x}", c.at))?;
    }
    let patch = PatchDef {
        id: id.to_string(),
        name: raw.name,
        controller: raw.controller,
        size: raw.size,
        endian,
        matches,
        stock_sha256,
        edits,
        checksums,
        provenance: Provenance { evidence: raw.evidence.parse()?, note: raw.note },
    };
    let t = patch.touched();
    if let Some(w) = t.windows(2).find(|w| w[1].0 < w[0].1) {
        return Err(format!("bytes {:#x}..{:#x} and {:#x}..{:#x} are changed twice", w[0].0, w[0].1, w[1].0, w[1].1));
    }
    for (at, bytes) in &patch.matches {
        let m = (*at, at + bytes.len() as u64);
        if let Some(s) = t.iter().find(|s| s.0 < m.1 && m.0 < s.1) {
            return Err(format!("an edit at {:#x} changes the bytes it is matched by", s.0));
        }
    }
    Ok(patch)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OK: &str = r#"
name = "test"
controller = "demo-ecm"
size = 0x100
endian = "big"
match = [{ at = 0x10, text = "ABC" }]
evidence = "I"

[[edit]]
site = "A"
at = 0x40
old = "e208"
new = "e209"

[[checksum]]
algorithm = "sum16"
range = [0x0, 0x100]
at = 0xfe
"#;

    #[test]
    fn a_patch_parses_and_refuses_what_it_cannot_apply() {
        let p = parse_patch("t", OK).unwrap();
        assert_eq!(p.edits[0].old, [0xe2, 0x08]);
        assert_eq!(p.matches[0], (0x10, b"ABC".to_vec()));
        assert_eq!(p.touched(), [(0x40, 0x42), (0xfe, 0x100)]);
        let bad = |from: &str, to: &str| parse_patch("t", &OK.replace(from, to)).unwrap_err();
        assert!(bad("new = \"e209\"", "new = \"e2\"").contains("length"));
        assert!(bad("new = \"e209\"", "new = \"e208\"").contains("nothing"));
        assert!(bad("at = 0x40", "at = 0xff").contains("past the end"));
        assert!(bad("at = 0x40", "at = 0xfd").contains("twice"));
        assert!(bad("at = 0x40", "at = 0x11").contains("matched by"));
        assert!(bad("match = [{ at = 0x10, text = \"ABC\" }]", "match = []").contains("at least one match"));
    }
}
