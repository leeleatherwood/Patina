//! Trouble-code descriptions (`dtcs/`): a set of codes and what each means, either the generic
//! meanings every controller shares or one make's own codes.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::{Named, Provenance, schema::parse};

/// One file of `dtcs/`.
#[derive(Debug, Clone, PartialEq)]
pub struct DtcSet {
    pub id: String,
    pub name: String,
    /// The make whose own codes these are; `None` for generic codes (SAE J2012), which mean
    /// the same on every controller.
    pub make: Option<String>,
    /// Code (`P0603`) to description.
    pub codes: BTreeMap<String, String>,
    pub provenance: Provenance,
}

impl Named for DtcSet {
    fn id(&self) -> &str {
        &self.id
    }
    fn name(&self) -> &str {
        &self.name
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDtcSet {
    name: String,
    make: Option<String>,
    evidence: String,
    #[serde(default)]
    note: String,
    codes: BTreeMap<String, String>,
}

pub(crate) fn parse_dtc_set(id: &str, text: &str) -> Result<DtcSet, String> {
    let raw: RawDtcSet = parse(text)?;
    if let Some(bad) = raw.codes.keys().find(|c| !is_code(c)) {
        return Err(format!("'{bad}' is not a trouble code (a letter P, C, B or U and four hex digits)"));
    }
    Ok(DtcSet {
        id: id.to_string(),
        name: raw.name,
        make: raw.make,
        codes: raw.codes,
        provenance: Provenance { evidence: raw.evidence.parse()?, note: raw.note },
    })
}

fn is_code(c: &str) -> bool {
    c.len() == 5 && c.starts_with(['P', 'C', 'B', 'U']) && c[1..].chars().all(|d| d.is_ascii_hexdigit() && !d.is_ascii_lowercase())
}

/// What `code` means: its generic meaning, else each make's own meaning as "Make: meaning"
/// (a manufacturer code means different things on different makes); "" when no set has it.
pub(crate) fn describe<'a>(sets: impl Iterator<Item = &'a DtcSet> + Clone, code: &str) -> String {
    if let Some(d) = sets.clone().filter(|s| s.make.is_none()).find_map(|s| s.codes.get(code)) {
        return d.clone();
    }
    let own: Vec<String> = sets.filter_map(|s| Some(format!("{}: {}", s.make.as_ref()?, s.codes.get(code)?))).collect();
    own.join("; ")
}
