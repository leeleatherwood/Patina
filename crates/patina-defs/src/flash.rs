//! How a controller is read and reprogrammed over its bus (`[flash]` in a controller
//! definition): the method that does it (vendor code, by name), the image span it rewrites, the
//! spans the controller's own reprogramming code changes by itself, and the sums the controller
//! checks. The core's flash engine (`patina-flash`) enforces these; the method's own parameters
//! pass through to the vendor crate untouched.

use serde::Deserialize;

use crate::{
    Provenance,
    calibration::{CalibrationMap, Checksum, Endian, IdFormat, ImageId, RawChecksum, parse_checksums},
    patch::{RawMatch, parse_matches},
};

#[derive(Debug, Clone, PartialEq)]
pub struct FlashDef {
    /// The flash method, implemented by a vendor crate (`nissan-ncs-can`).
    pub method: String,
    /// The image's size in bytes.
    pub size: u64,
    /// The byte order of the image's words (its checksums are summed in it).
    pub endian: Endian,
    /// Bytes an image it applies to holds (its software), checked on the image to be written
    /// and on what the controller holds before anything is written.
    pub matches: Vec<(u64, Vec<u8>)>,
    /// The span the method writes, [start, end): afterwards the controller holds the image's
    /// bytes there. Everything outside it must already be what the controller holds.
    pub writes: (u64, u64),
    /// Spans the controller's own reprogramming code rewrites by itself (a log of
    /// reprogrammings, a start marker): afterwards they may differ from the image and from what
    /// was there before.
    pub kept: Vec<(u64, u64)>,
    /// The sums the controller checks: each must hold on an image before it is written.
    pub checksums: Vec<Checksum>,
    /// The method's own parameters, passed through.
    pub params: toml::Table,
    pub provenance: Provenance,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawFlash {
    method: String,
    size: u64,
    #[serde(default)]
    endian: Option<String>,
    #[serde(rename = "match")]
    matches: Vec<RawMatch>,
    writes: [u64; 2],
    #[serde(default)]
    kept: Vec<[u64; 2]>,
    #[serde(rename = "checksum", default)]
    checksums: Vec<RawChecksum>,
    #[serde(default)]
    params: toml::Table,
    evidence: String,
    #[serde(default)]
    note: String,
}

pub(crate) fn parse_flash(raw: RawFlash) -> Result<FlashDef, String> {
    let size = raw.size;
    let span = |s: [u64; 2], what: &str| {
        if s[0] < s[1] && s[1] <= size {
            Ok((s[0], s[1]))
        } else {
            Err(format!("{what} [{:#x}, {:#x}]: start before end, inside the image ({size:#x} bytes)", s[0], s[1]))
        }
    };
    let writes = span(raw.writes, "flash writes")?;
    let kept = raw.kept.iter().map(|&k| span(k, "flash kept")).collect::<Result<Vec<_>, _>>()?;
    let matches = parse_matches(&raw.matches, size)?;
    if matches.is_empty() {
        return Err("flash: give a match, the software the method was worked out on".into());
    }
    let checksums = parse_checksums(raw.checksums)?;
    for c in &checksums {
        if c.range.1 > size {
            return Err(format!("flash checksum at {:#x}: its range ends past the image", c.at));
        }
    }
    if raw.method.trim().is_empty() {
        return Err("flash: name its method".into());
    }
    let endian = match raw.endian.as_deref().unwrap_or("big") {
        "big" => Endian::Big,
        "little" => Endian::Little,
        other => return Err(format!("flash endian '{other}': use big or little")),
    };
    Ok(FlashDef {
        method: raw.method,
        size,
        endian,
        matches,
        writes,
        kept,
        checksums,
        params: raw.params,
        provenance: Provenance { evidence: raw.evidence.parse()?, note: raw.note },
    })
}

impl FlashDef {
    /// Whether `image` is of the software the method applies to.
    pub fn fits(&self, image: &[u8]) -> bool {
        image.len() as u64 == self.size && self.matches.iter().all(|(at, b)| image.get(*at as usize..*at as usize + b.len()) == Some(b.as_slice()))
    }

    /// Whether byte `a` lies in a kept span.
    pub fn is_kept(&self, a: u64) -> bool {
        self.kept.iter().any(|k| (k.0..k.1).contains(&a))
    }

    /// A calibration map with no tables, from what reprogramming knows: the image's size and
    /// byte order, its software (the matches: the first that is text is its calibration ID,
    /// all of them its signature) and the sums it must hold. A controller with `[flash]` and
    /// no `[calibration]` gets this one, so its images are identified, kept in a project and
    /// built (stock, or a patched image) with its sums checked, before any table is known.
    pub fn map(&self) -> CalibrationMap {
        let text = self.matches.iter().find(|(_, b)| !b.is_empty() && b.iter().all(|c| c.is_ascii_graphic() || *c == b' '));
        CalibrationMap {
            codec: None,
            size: self.size,
            endian: self.endian,
            id: text.map(|(at, b)| ImageId { at: *at, len: b.len() as u64, format: IdFormat::Ascii, known: vec![String::from_utf8_lossy(b).into_owned()] }),
            signature: self.matches.clone(),
            tables: Vec::new(),
            checksums: self.checksums.clone(),
            provenance: Provenance {
                evidence: self.provenance.evidence,
                note: format!("From [flash]: no tables yet. {}", self.provenance.note).trim().to_string(),
            },
        }
    }
}
