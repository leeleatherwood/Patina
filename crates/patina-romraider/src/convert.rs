//! A set of RomRaider definitions: reading them, finding the ROMs that identify an image, and
//! converting a ROM to a Patina controller definition.

use std::{collections::BTreeMap, fmt::Write as _, fs, path::Path};

use patina_cal::import::{self, CatEntry, Span, q, slug};
use patina_defs::Library;

use crate::checksum::checksums;
use crate::table::Mapped;
use crate::xml::{self, ScalingDef, XRom};

/// A standard table a RomRaider table is known to be: a `[[table.import]]` with `tool =
/// "romraider"` in `defs/tables/`, matched by the table's name. The first one found in a ROM
/// for each standard id is mapped; later ones stay vendor tables.
pub(crate) struct Standard<'a> {
    pub(crate) id: &'a str,
    pub(crate) import: &'a patina_defs::Import,
}

fn standards(lib: &Library) -> Vec<Standard<'_>> {
    lib.tables().values().flat_map(|t| t.import.iter().filter(|i| i.tool == "romraider").map(move |i| Standard { id: &t.id, import: i })).collect()
}

/// Every ROM and scaling in a set of RomRaider definition files.
#[derive(Debug, Default)]
pub struct Definitions {
    roms: BTreeMap<String, XRom>,
    pub(crate) scalings: BTreeMap<String, ScalingDef>,
    /// Files read.
    pub files: usize,
}

/// One converted controller.
#[derive(Debug, Clone)]
pub struct Controller {
    /// The definition's id (its file name): `nissan-zj05b`.
    pub id: String,
    pub xmlid: String,
    pub title: String,
    pub toml: String,
    /// Tables mapped.
    pub tables: usize,
    /// Of which standard tables.
    pub standard: Vec<String>,
    /// Tables left out, with why.
    pub skipped: Vec<(String, String)>,
}

/// The result of converting a set of definitions.
#[derive(Debug, Clone, Default)]
pub struct Import {
    pub controllers: Vec<Controller>,
    /// ROMs not converted, with why.
    pub not_imported: Vec<(String, String)>,
    /// Standard-table catalogues by file name (`nissan-romraider`), as TOML.
    pub catalogues: BTreeMap<String, String>,
}

impl Definitions {
    /// Read a definitions file, or every `.xml` file under a directory.
    pub fn load(path: &Path) -> Result<Self, String> {
        let mut d = Self::default();
        for f in &import::walk(path, "xml")? {
            let bytes = fs::read(f).map_err(|e| format!("{}: {e}", f.display()))?;
            let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            d.add(&String::from_utf8_lossy(&bytes), &name)?;
        }
        if d.roms.is_empty() {
            return Err(format!("no RomRaider ROM definitions in {}", path.display()));
        }
        Ok(d)
    }

    /// Add one file's text.
    pub fn add(&mut self, text: &str, file: &str) -> Result<(), String> {
        let mut roms = Vec::new();
        xml::parse(text, file, &mut roms, &mut self.scalings)?;
        for r in roms {
            self.roms.insert(r.xmlid.clone(), r);
        }
        self.files += 1;
        Ok(())
    }

    /// Convert every ROM that identifies an image (templates are not converted themselves).
    pub fn convert(&self, lib: &Library) -> Import {
        let std = standards(lib);
        let mut out = Import::default();
        let mut catalogue: BTreeMap<String, CatEntry> = BTreeMap::new();
        for rom in self.roms.values() {
            if rom.romid.get("internalidstring").is_none_or(|s| s.trim().is_empty()) {
                continue; // a template
            }
            let resolved = match xml::resolve(rom, &self.roms) {
                Ok(r) => r,
                Err(e) => {
                    out.not_imported.push((rom.xmlid.clone(), e));
                    continue;
                }
            };
            let prefix = self.vendor(rom);
            match self.convert_rom(&resolved, &prefix, &std, &mut catalogue) {
                Ok(c) if c.tables == 0 => out.not_imported.push((
                    rom.xmlid.clone(),
                    if c.skipped.is_empty() {
                        "the definitions give no table addresses for it".into()
                    } else {
                        format!("none of its {} tables could be imported", c.skipped.len())
                    },
                )),
                Ok(c) => out.controllers.push(c),
                Err(e) => out.not_imported.push((rom.xmlid.clone(), e)),
            }
        }
        // Only the vendor tables some converted ROM uses.
        let used: std::collections::BTreeSet<&str> =
            out.controllers.iter().flat_map(|c| c.toml.lines().filter_map(|l| l.strip_prefix("table = \"")).map(|l| l.trim_end_matches('"'))).collect();
        for e in catalogue.values().filter(|e| used.contains(e.id.as_str())) {
            let file = format!("{}-romraider", e.id.split('.').next().unwrap_or("vendor"));
            out.catalogues.entry(file).or_insert_with(|| CATALOGUE_HEADER.to_string()).push_str(&e.toml());
        }
        out
    }

    /// The ROM definitions that identify `image` (its size and the ID at the ROM's ID address),
    /// each converted with the tables it needs.
    pub fn describe(&self, image: &[u8], lib: &Library) -> Vec<Described> {
        let std = standards(lib);
        let mut out = Vec::new();
        for rom in self.identifying(image) {
            let result = xml::resolve(rom, &self.roms).and_then(|resolved| {
                let mut catalogue = BTreeMap::new();
                let c = self.convert_rom(&resolved, &self.vendor(rom), &std, &mut catalogue)?;
                let mut tables = String::new();
                if !catalogue.is_empty() {
                    tables.push_str(CATALOGUE_HEADER);
                    for e in catalogue.values() {
                        tables.push_str(&e.toml());
                    }
                }
                Ok((c, tables))
            });
            out.push(Described { xmlid: rom.xmlid.clone(), result });
        }
        out
    }

    /// The ROM definitions that identify `image`: its size, and the ID at the ROM's ID address.
    pub(crate) fn identifying<'a>(&'a self, image: &'a [u8]) -> impl Iterator<Item = &'a XRom> + 'a {
        self.roms.values().filter(move |rom| {
            let get = |k: &str| rom.romid.get(k).map(|s| s.trim()).filter(|s| !s.is_empty());
            let (Some(at), Some(id)) = (get("internalidaddress").and_then(xml::hex), get("internalidstring")) else {
                return false;
            };
            image_size(get("filesize"), get("memmodel")).ok() == Some(image.len() as u64)
                && image.get(at as usize..at as usize + id.len()) == Some(id.as_bytes())
        })
    }

    /// The prefix of vendor table ids: the make of the ROM's outermost template.
    fn vendor(&self, rom: &XRom) -> String {
        let mut r = rom;
        let mut seen = 0;
        while let Some(b) = r.base.as_ref().and_then(|b| self.roms.get(b)) {
            r = b;
            seen += 1;
            if seen > 16 {
                break;
            }
        }
        let make = r.romid.get("make").or_else(|| rom.romid.get("make")).map_or("vendor", String::as_str);
        let s = slug(make);
        if s.is_empty() { "vendor".into() } else { s }
    }

    fn convert_rom(&self, rom: &XRom, prefix: &str, std: &[Standard], catalogue: &mut BTreeMap<String, CatEntry>) -> Result<Controller, String> {
        let get = |k: &str| rom.romid.get(k).map(|s| s.trim()).filter(|s| !s.is_empty());
        let size = image_size(get("filesize"), get("memmodel"))?;
        let little = get("endian").is_some_and(|e| e.eq_ignore_ascii_case("little"));
        let id_at = get("internalidaddress").and_then(xml::hex).ok_or("its ID address is missing")?;
        let id_text = get("internalidstring").ok_or("its ID is missing")?;
        if id_at + id_text.len() as u64 > size {
            return Err("its ID lies past the end of the image".into());
        }
        let checksums = checksums(&rom.checksums, size)?;

        // Every table with an address, as Patina would map it.
        let mut candidates = Vec::new();
        let mut skipped = Vec::new();
        // Entries their template does not describe (logger parameters) are not tables.
        for t in rom.tables.iter().filter(|t| t.attr("storageaddress").is_some() && !t.kind.is_empty()) {
            match self.table(t, prefix, size, little, std) {
                Ok(m) => candidates.push(m),
                Err(e) => skipped.push((t.name.clone(), e)),
            }
        }
        // Standard tables first, then the larger tables: when two overlap, those are kept.
        let rank = |m: &Mapped| (if m.standard { 0 } else { 1 }, 3 - m.dims);
        candidates.sort_by_key(rank);
        let mut used_std: Vec<String> = Vec::new();
        let mut taken: Vec<Span> = checksums.iter().map(|c| Span { s: c.slot().0, e: c.slot().1, mask: None, axis: false }).collect();
        let mut accepted: Vec<Mapped> = Vec::new();
        for mut m in candidates {
            if m.standard && used_std.contains(&m.id) {
                match self.table_vendor(&m.source, prefix, size, little) {
                    Ok(v) => m = v,
                    Err(e) => {
                        skipped.push((m.source.name.clone(), e));
                        continue;
                    }
                }
            }
            let own = m.spans();
            if own.iter().enumerate().any(|(i, a)| own[i + 1..].iter().any(|b| a.clashes(b))) {
                skipped.push((m.source.name.clone(), "its values overlap its own axes".into()));
                continue;
            }
            if let Some(clash) = own.iter().find_map(|s| taken.iter().find(|t| s.clashes(t))) {
                let what = accepted
                    .iter()
                    .find(|a| a.spans().iter().any(|s| s.clashes(clash)))
                    .map_or_else(|| "a checksum".to_string(), |a| format!("'{}'", a.source.name));
                skipped.push((m.source.name.clone(), format!("its bytes overlap {what}")));
                continue;
            }
            if !m.standard {
                match catalogue.get(&m.id) {
                    Some(e) if !e.same_shape(&m.cat) => {
                        skipped.push((m.source.name.clone(), format!("its quantities differ from {} in other ROMs", m.id)));
                        continue;
                    }
                    Some(_) => {}
                    None => {
                        catalogue.insert(m.id.clone(), m.cat.clone());
                    }
                }
            } else {
                used_std.push(m.id.clone());
            }
            taken.extend(m.spans());
            accepted.push(m);
        }

        let make = get("make").unwrap_or("");
        let model = get("model").unwrap_or("");
        let year = get("year").unwrap_or("");
        let title = [make, model, year].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" ");
        let title = if title.is_empty() { rom.xmlid.clone() } else { format!("{title} ({})", rom.xmlid) };
        let id = converted_id(prefix, &rom.xmlid);

        let mut s = String::new();
        let _ = writeln!(s, "# Converted from RomRaider definitions ({}) when the image was read.", rom.file);
        let _ = writeln!(s, "# The definitions are their authors' work; this copy stays with the project.");
        let _ = writeln!(s);
        let _ = writeln!(s, "name = {}", q(&title));
        let _ = writeln!(s, "kind = \"ecm\"");
        let _ = writeln!(s, "family = {}", q(prefix));
        let mut facts = Vec::new();
        for (k, label) in [("submodel", ""), ("market", "market "), ("transmission", "transmission "), ("caseid", "case "), ("flashmethod", "flashed with ")] {
            if let Some(v) = get(k) {
                facts.push(format!("{label}{v}"));
            }
        }
        let author = match (get("author"), get("version")) {
            (Some(a), Some(v)) => format!(" by {a}, version {v}"),
            (Some(a), None) => format!(" by {a}"),
            (None, Some(v)) => format!(", version {v}"),
            _ => String::new(),
        };
        let _ = writeln!(s, "note = {}", q(&format!("From RomRaider definitions{author}. {}.", facts.join(", "))));
        let _ = writeln!(s);
        let _ = writeln!(s, "[identity]");
        let _ = writeln!(s, "calibration_id = {}", q(id_text));
        if let Some(cpu) = get("memmodel") {
            let _ = writeln!(s, "cpu = {}", q(cpu));
        }
        let _ = writeln!(s, "evidence = \"W\"");
        let _ = writeln!(s);
        let _ = writeln!(s, "[calibration]");
        let _ = writeln!(s, "size = {size}");
        let _ = writeln!(s, "endian = \"{}\"", if little { "little" } else { "big" });
        let _ = writeln!(s, "id = {{ at = {id_at:#x}, len = {}, known = [{}] }}", id_text.len(), q(id_text));
        let _ = writeln!(s, "evidence = \"W\"");
        let _ = writeln!(s, "note = \"Addresses and scalings from RomRaider definitions; not verified against a known-good image.\"");
        for c in &checksums {
            let _ = writeln!(s);
            s.push_str(&import::checksum_toml(c, None));
        }
        for m in &accepted {
            let _ = writeln!(s);
            s.push_str(&m.toml(&format!("RomRaider definition {}, table '{}'.", rom.xmlid, m.source.name)));
        }
        if !skipped.is_empty() {
            let _ = writeln!(s);
            let _ = writeln!(s, "# Not imported:");
            for (n, why) in &skipped {
                let _ = writeln!(s, "# - {n}: {why}");
            }
        }
        Ok(Controller {
            id,
            xmlid: rom.xmlid.clone(),
            title,
            toml: s,
            tables: accepted.len(),
            standard: accepted.iter().filter(|m| m.standard).map(|m| m.id.clone()).collect(),
            skipped,
        })
    }
}

const CATALOGUE_HEADER: &str = "# Standard tables converted from RomRaider definitions when the image was read: each\n\
     # comes from one template table; their facts are graded W (web source, not verified).\n";

/// A ROM definition that identifies an image.
#[derive(Debug, Clone)]
pub struct Described {
    pub xmlid: String,
    /// The converted controller and the catalogue of the tables it needs (TOML), or why it
    /// could not be converted.
    pub result: Result<(Controller, String), String>,
}

/// The id of the controller definition converted from the ROM `xmlid` under the make `prefix`:
/// how a write finds that RomRaider still identifies the image as that ROM.
pub(crate) fn converted_id(prefix: &str, xmlid: &str) -> String {
    format!("{prefix}-{}", slug(xmlid).replace('_', "-"))
}

fn image_size(filesize: Option<&str>, memmodel: Option<&str>) -> Result<u64, String> {
    if let Some(f) = filesize {
        let l = f.to_ascii_lowercase().replace(' ', "");
        let digits: String = l.chars().take_while(char::is_ascii_digit).collect();
        if let Ok(n) = digits.parse::<u64>() {
            let rest = &l[digits.len()..];
            return Ok(match rest {
                "kb" | "k" => n * 1024,
                "mb" | "m" => n * 1024 * 1024,
                "" | "b" => n,
                _ => return Err(format!("its file size '{f}' is not understood")),
            });
        }
    }
    // Nissan's definitions often leave the size to the processor.
    let m = memmodel.unwrap_or("").to_ascii_uppercase();
    if m.starts_with("SH7058") {
        Ok(1024 * 1024)
    } else if m.starts_with("SH7055") {
        Ok(512 * 1024)
    } else if m.starts_with("SH7051") {
        Ok(256 * 1024)
    } else {
        Err("its image size is not given".into())
    }
}
