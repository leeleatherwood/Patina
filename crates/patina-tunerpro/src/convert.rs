//! An XDF converted for one image: the controller definition and its catalogue, checked the
//! way a tune project checks its stock image.

use std::{collections::BTreeSet, fmt::Write as _};

use patina_cal::import::{self, Span, q, slug};
use patina_defs::{Checksum, ControllerDef, Endian, IdFormat, Library, OwnDefinition, TableError};

use crate::checksum::Sum;
use crate::table::Mapped;
use crate::xdf::{LSB_FIRST, Xdf};

/// A standard table a TunerPro table is known to be: a `[[table.import]]` with `tool =
/// "tunerpro"` in `defs/tables/`, found by words in the table's title (any case). The first
/// table found for each standard id is mapped; later ones stay vendor tables.
pub(crate) struct Standard<'a> {
    pub(crate) id: &'a str,
    pub(crate) import: &'a patina_defs::Import,
}

fn standards(lib: &Library) -> Vec<Standard<'_>> {
    lib.tables().values().flat_map(|t| t.import.iter().filter(|i| i.tool == "tunerpro").map(move |i| Standard { id: &t.id, import: i })).collect()
}

/// One definition converted for one image.
#[derive(Debug, Clone)]
pub struct Converted {
    pub id: String,
    pub title: String,
    /// The controller definition (TOML).
    pub toml: String,
    /// The catalogue of the vendor tables it uses (TOML).
    pub tables: String,
    /// Tables mapped (constants and flags included).
    pub count: usize,
    /// Of which standard tables.
    pub standard: Vec<String>,
    /// Tables left out, with why.
    pub skipped: Vec<(String, String)>,
    /// Checksums kept (each held on the image read).
    pub checksums: usize,
    /// Of which the definition names.
    pub named_checksums: usize,
    /// The image's calibration ID, when Patina's own definitions say where it is.
    pub image_id: Option<String>,
    /// Each mapped table's id and the definition item it came from (an index).
    items: Vec<(String, usize)>,
}

/// Why a definition does not fit an image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Misfit {
    /// Why, as said to a person.
    pub reason: String,
    /// It does not fit because of a checksum TunerPro leaves to a plugin and Patina's own
    /// definitions do not know for this image: it may describe the image, but Patina cannot
    /// check that.
    pub plugin: bool,
}

impl std::fmt::Display for Misfit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.reason)
    }
}

impl From<String> for Misfit {
    fn from(reason: String) -> Self {
        Misfit { reason, plugin: false }
    }
}

const CATALOGUE_HEADER: &str = "# Standard tables converted from a TunerPro definition when the image was read: each\n\
     # comes from one table, constant or flag; their facts are graded W (web source, not verified).\n";

impl Xdf {
    /// Convert the definition for `image`, or say why it does not fit. The result is checked
    /// the way a tune project checks its stock image (the image decodes, and encoding it again
    /// changes nothing); an item that fails is left out, with Patina's reason.
    pub fn describe(&self, image: &[u8], lib: &Library) -> Result<Converted, Misfit> {
        let known = patina_cal::identify(lib, image).into_iter().find(|c| c.calibration.is_some());
        // Something must tie the definition to this image: checksums that hold, or the image's
        // calibration ID in its name.
        if self.checksums.is_empty() {
            let id = known.and_then(|k| patina_cal::read_id(k.calibration.as_ref()?, image));
            if !id.as_deref().is_some_and(|i| self.mentions(i)) {
                return Err("nothing ties it to this image: it has no checksums and does not name the image's calibration ID".to_string().into());
            }
        }
        let registry = patina_cal::Registry::new();
        let std = standards(lib);
        let mut drop: Vec<(usize, String)> = Vec::new();
        loop {
            let c = self.convert(image, known, &std, &drop)?;
            let own = OwnDefinition { id: c.id.clone(), controller: c.toml.clone(), tables: c.tables.clone() };
            let e = match lib.with_own(&[own]) {
                Err(e) => e,
                Ok(l) => match l.controllers().get(&c.id).and_then(|d| d.calibration.as_ref()) {
                    None => TableError::from("no calibration map".to_string()),
                    Some(map) => match registry.check_stock(l.tables(), map, image) {
                        Ok(_) => return Ok(c),
                        Err(e) => e,
                    },
                },
            };
            // The table at fault, as the check names it.
            match e.table.as_ref().and_then(|t| c.items.iter().find(|(id, _)| id == t)) {
                Some((_, i)) if drop.len() < 200 => {
                    drop.push((*i, format!("Patina cannot use it on this image: {}", e.message)));
                }
                _ => return Err(format!("the converted definition does not describe the image: {e}").into()),
            }
        }
    }

    fn convert(&self, image: &[u8], known: Option<&ControllerDef>, std: &[Standard], drop: &[(usize, String)]) -> Result<Converted, Misfit> {
        if !self.fits_size(image.len()) {
            return Err(format!("it is for a {}-byte image", self.size.unwrap_or(0)).into());
        }
        let size = image.len() as u64;
        let little = self.byte_order();
        let map = known.and_then(|k| k.calibration.as_ref());
        let prefix = known.and_then(|k| k.family.as_deref()).map_or_else(|| "xdf".to_string(), slug);

        let reg = patina_cal::Registry::new();
        let endian = if little { Endian::Little } else { Endian::Big };
        let mut checksums: Vec<Sum> = Vec::new();
        for c in &self.checksums {
            checksums.push(self.checksum(c, image, &reg, endian, map)?);
        }
        let named = checksums.len();
        // Patina's own checksums for the controller apply whatever the definition names.
        for k in map.map_or(&[][..], |m| m.checksums.as_slice()) {
            if checksums.iter().any(|c| c.def.at == k.at) {
                continue;
            }
            if !reg.checksum_holds(k, endian, image) {
                return Err(format!("Patina's own checksum at {:#x} does not hold on this image", k.at).into());
            }
            checksums.push(Sum { def: k.clone(), from: Some(String::new()) });
        }
        let defs: Vec<Checksum> = checksums.iter().map(|c| c.def.clone()).collect();
        let checksums: Vec<Sum> = import::checksum_order(&defs)?.into_iter().map(|i| checksums[i].clone()).collect();

        // Every item, as Patina would map it.
        let mut candidates = Vec::new();
        let mut skipped = Vec::new();
        let mut used_ids = BTreeSet::new();
        for (i, it) in self.items.iter().enumerate() {
            if let Some((_, why)) = drop.iter().find(|(d, _)| *d == i) {
                skipped.push((it.title.clone(), why.clone()));
                continue;
            }
            match self.item(it, &prefix, image, little, std, &mut used_ids) {
                Ok(mut m) => {
                    m.source.index = i;
                    candidates.push(m);
                }
                Err(e) => skipped.push((it.title.clone(), e)),
            }
        }
        // Standard tables first, then tables before single values: when two overlap, those
        // are kept.
        candidates.sort_by_key(|m| (!m.standard, 3 - m.dims));
        let mut used_std: Vec<String> = Vec::new();
        let mut taken: Vec<Span> = checksums.iter().map(|c| Span { s: c.def.slot().0, e: c.def.slot().1, mask: None, axis: false }).collect();
        let mut accepted: Vec<Mapped> = Vec::new();
        for mut m in candidates {
            if m.standard && used_std.contains(&m.id) {
                m = match m.source.vendor.take() {
                    Some(v) => *v,
                    None => continue,
                };
            }
            let own = m.spans();
            if let Some(clash) = own.iter().find_map(|s| taken.iter().find(|t| s.clashes(t))) {
                let what = accepted
                    .iter()
                    .find(|a| a.spans().iter().any(|s| s.clashes(clash)))
                    .map_or_else(|| "a checksum".to_string(), |a| format!("'{}'", a.source.title));
                skipped.push((m.source.title.clone(), format!("its bytes overlap {what}")));
                continue;
            }
            if m.standard {
                used_std.push(m.id.clone());
            }
            taken.extend(own);
            accepted.push(m);
        }

        let image_id = map.and_then(|m| m.id.as_ref()).and_then(|_| patina_cal::read_id(map?, image));
        let title = if self.title.is_empty() { self.file.clone() } else { self.title.clone() };
        let id = format!("{prefix}-{}", slug(&title).replace('_', "-"));

        let mut s = String::new();
        let _ = writeln!(s, "# Converted from a TunerPro definition ({}) when the image was read.", self.file);
        let _ = writeln!(s, "# The definition is its authors' work; this copy stays with the project.");
        let _ = writeln!(s);
        let _ = writeln!(s, "name = {}", q(&title));
        let _ = writeln!(s, "kind = {}", q(known.map_or("ecm", |k| k.kind.as_str())));
        let _ = writeln!(s, "family = {}", q(&prefix));
        let mut note = format!("From a TunerPro definition{}", if self.author.is_empty() { String::new() } else { format!(" ({})", self.author) });
        if let Some(k) = known {
            let _ = write!(note, ", for a {}", k.name);
        }
        note.push('.');
        let about = clean(&self.description, 400);
        if !about.is_empty() {
            let _ = write!(note, " {about}");
        }
        let _ = writeln!(s, "note = {}", q(&note));
        if let Some(i) = &image_id {
            let _ = writeln!(s);
            let _ = writeln!(s, "[identity]");
            let _ = writeln!(s, "calibration_id = {}", q(i));
            let _ = writeln!(s, "evidence = \"O\"");
            let _ = writeln!(s, "note = \"Read from the image.\"");
        }
        let _ = writeln!(s);
        let _ = writeln!(s, "[calibration]");
        let _ = writeln!(s, "size = {size:#x}");
        let _ = writeln!(s, "endian = \"{}\"", if little { "little" } else { "big" });
        if let (Some(m), Some(i)) = (map, &image_id) {
            if let Some(mi) = &m.id {
                let format = match mi.format {
                    IdFormat::Ascii => "ascii",
                    IdFormat::Number => "number",
                };
                let _ = writeln!(s, "id = {{ at = {:#x}, len = {}, format = \"{format}\", known = [{}] }}", mi.at, mi.len, q(i));
            }
        }
        if let Some(m) = map.filter(|m| !m.signature.is_empty()) {
            let list: Vec<String> = m.signature.iter().map(|(at, b)| format!("{{ at = {at:#x}, bytes = \"{}\" }}", patina_core::hex::compact(b))).collect();
            let _ = writeln!(s, "signature = [{}]", list.join(", "));
        }
        let _ = writeln!(s, "evidence = \"W\"");
        let _ = writeln!(
            s,
            "note = \"Addresses and scalings from a TunerPro definition; not verified against a known-good image. Every checksum held on the image read.\""
        );
        for c in &checksums {
            let _ = writeln!(s);
            s.push_str(&c.toml());
        }
        for m in &accepted {
            let _ = writeln!(s);
            s.push_str(&m.toml(&format!("TunerPro definition {}, '{}'.", self.file, m.source.title)));
        }
        if !skipped.is_empty() {
            let _ = writeln!(s);
            let _ = writeln!(s, "# Not imported:");
            for (n, why) in &skipped {
                let _ = writeln!(s, "# - {n}: {why}");
            }
        }
        let mut tables = String::new();
        let vendor: Vec<&Mapped> = accepted.iter().filter(|m| !m.standard).collect();
        if !vendor.is_empty() {
            tables.push_str(CATALOGUE_HEADER);
            for m in vendor {
                tables.push_str(&m.cat.toml());
            }
        }
        Ok(Converted {
            id,
            title,
            toml: s,
            tables,
            count: accepted.len(),
            standard: accepted.iter().filter(|m| m.standard).map(|m| m.id.clone()).collect(),
            skipped,
            checksums: checksums.len(),
            named_checksums: named,
            image_id,
            items: accepted.iter().map(|m| (m.id.clone(), m.source.index)).collect(),
        })
    }

    /// The byte order most of the definition's multi-byte numbers use.
    fn byte_order(&self) -> bool {
        let wide = self.items.iter().filter(|i| i.data.bits > 8);
        let (lsb, msb) = wide.fold((0, 0), |(l, m), i| if i.data.flags & LSB_FIRST != 0 { (l + 1, m) } else { (l, m + 1) });
        if lsb == msb { self.little } else { lsb > msb }
    }
}

/// Whitespace collapsed, at most `max` bytes.
pub(crate) fn clean(s: &str, max: usize) -> String {
    let mut note = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if note.len() > max {
        let cut = (0..=max).rev().find(|i| note.is_char_boundary(*i)).unwrap_or(0);
        note.truncate(cut);
        note.push('…');
    }
    note
}
