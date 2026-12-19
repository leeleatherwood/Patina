//! An XDF's checksums as Patina's: TunerPro's own sums, and the ones it leaves to a plugin
//! taken from Patina's own definition of the controller.

use patina_cal::import;
use patina_defs::{Checksum, Endian};

use crate::convert::Misfit;
use crate::xdf::{XChecksum, Xdf};

impl Xdf {
    pub(crate) fn checksum(
        &self,
        c: &XChecksum,
        image: &[u8],
        reg: &patina_cal::Registry,
        endian: Endian,
        map: Option<&patina_defs::CalibrationMap>,
    ) -> Result<Sum, Misfit> {
        if let Some(plugin) = &c.plugin {
            // TunerPro leaves this one to a plugin: Patina's own definition may know it.
            let theirs = map.and_then(|m| m.checksums.iter().find(|k| k.at == c.store)).ok_or_else(|| Misfit {
                reason: format!(
                    "checksum '{}' is computed by a TunerPro plugin ({plugin}), and Patina's own definitions \
                     know no checksum at {:#x} for this image",
                    c.title, c.store
                ),
                plugin: true,
            })?;
            let sum = Sum { def: theirs.clone(), from: Some(c.title.clone()) };
            return if reg.checksum_holds(&sum.def, endian, image) {
                Ok(sum)
            } else {
                Err(format!("checksum '{}' does not hold on this image", c.title).into())
            };
        }
        if !matches!(c.bits, 8 | 16 | 32) {
            return Err(format!("checksum '{}': {}-bit sums are not supported", c.title, c.bits).into());
        }
        if c.end < c.start || c.end >= image.len() as u64 {
            return Err(format!("checksum '{}': its range is not inside the image", c.title).into());
        }
        // TunerPro's own methods are sums stored as they are or as their negation; the image
        // read shows which (method 1, the negation, is the one GM definitions use).
        let order: &[&str] = if c.method == 1 { &["negate", "value", "complement"] } else { &["value", "negate", "complement"] };
        for how in order {
            let mut params = toml::Table::new();
            if *how != "value" {
                params.insert("store".into(), toml::Value::String((*how).into()));
            }
            let def = Checksum { algorithm: format!("sum{}", c.bits), range: (c.start, c.end + 1), at: c.store, skip: Vec::new(), params };
            if reg.checksum_holds(&def, endian, image) {
                return Ok(Sum { def, from: None });
            }
        }
        Err(format!("checksum '{}' does not hold on this image", c.title).into())
    }
}

/// A checksum as Patina's calibration map writes it.
#[derive(Debug, Clone)]
pub(crate) struct Sum {
    pub(crate) def: Checksum,
    /// Borrowed from Patina's own definition for this TunerPro checksum (named, or "").
    pub(crate) from: Option<String>,
}

impl Sum {
    pub(crate) fn toml(&self) -> String {
        let comment = match self.from.as_deref() {
            Some("") => Some("From Patina's own definition of the controller (the TunerPro definition does not name it).".to_string()),
            Some(f) => Some(format!("'{f}': TunerPro computes it with a plugin; this is Patina's own definition of it.")),
            None => None,
        };
        import::checksum_toml(&self.def, comment.as_deref())
    }
}
