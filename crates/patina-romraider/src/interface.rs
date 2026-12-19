//! RomRaider as a Read / Write Vehicle interface.

use std::{fs, sync::Arc};

use patina_cal::import::FolderCache;
use patina_defs::OwnDefinition;
use patina_flash::{Candidate, Definition, Info, Interface, Medium, Read, ReadRequest, Setting, SettingKind, WriteRequest};

use crate::convert::{Definitions, converted_id};

/// RomRaider, as an interface: its setting is the folder of definitions.
pub struct RomRaider {
    /// The last definitions loaded, by folder.
    cache: FolderCache<Definitions>,
}

impl Default for RomRaider {
    fn default() -> Self {
        RomRaider { cache: FolderCache::new("RomRaider definitions") }
    }
}

impl RomRaider {
    fn definitions(&self, setting: &str) -> Result<Arc<Definitions>, String> {
        self.cache.get(setting, Definitions::load)
    }
}

impl Interface for RomRaider {
    fn info(&self) -> Info {
        Info {
            id: "romraider".into(),
            name: "RomRaider".into(),
            medium: Medium::Files,
            about: "RomRaider's image files (.bin), described by RomRaider's own definitions (XML), \
                    e.g. NissanDefinitions for Nissan. Patina converts the definition that \
                    identifies the image and keeps that copy in the project."
                .into(),
            setting: Some(Setting { label: "Definitions folder", kind: SettingKind::Folder, example: "NissanDefinitions" }),
            files: Some(("RomRaider image", &["bin", "rom"])),
            not_yet: None,
        }
    }

    fn read(&self, req: &ReadRequest) -> Result<Read, String> {
        let path = patina_flash::needs_file(req.file, "image file")?;
        let defs = self.definitions(req.setting)?;
        let image = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut candidates = Vec::new();
        let mut refused = Vec::new();
        for d in defs.describe(&image, req.lib) {
            match d.result {
                Ok((c, tables)) if c.tables > 0 => {
                    let mut notes = vec![format!(
                        "{} tables{}",
                        c.tables,
                        if c.standard.is_empty() { String::new() } else { format!(", as standard: {}", c.standard.join(", ")) }
                    )];
                    if !c.skipped.is_empty() {
                        let n = c.skipped.len();
                        notes.push(format!(
                            "{n} {} Patina cannot represent yet {} left out (listed at the end of the definition)",
                            if n == 1 { "table" } else { "tables" },
                            if n == 1 { "is" } else { "are" }
                        ));
                    }
                    notes.push("Every address and scaling is from the definitions, graded W: not verified.".into());
                    candidates.push(Candidate {
                        title: c.title.clone(),
                        definition: Definition::Own(OwnDefinition { id: c.id, controller: c.toml, tables }),
                        notes,
                    });
                }
                Ok(_) => refused.push(format!("{}: the definitions give no table addresses for it", d.xmlid)),
                Err(e) => refused.push(format!("{}: {e}", d.xmlid)),
            }
        }
        if candidates.is_empty() && !refused.is_empty() {
            return Err(format!("The definitions know this image but Patina cannot use them: {}", refused.join("; ")));
        }
        let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
        let with = candidates.first().map_or(String::new(), |c| format!(", definition {}", c.title));
        Ok(Read { image, candidates, how: format!("RomRaider image file {name}{with}") })
    }

    fn write(&self, req: &WriteRequest) -> Result<String, String> {
        let path = patina_flash::needs_file(req.file, "image file")?;
        // The ID is never a table, so RomRaider still recognises what Patina built; check anyway.
        if let Ok(defs) = self.definitions(req.setting) {
            let family = req.definition.family.as_deref().unwrap_or_default();
            if !defs.identifying(req.image).any(|r| converted_id(family, &r.xmlid) == req.definition.id) {
                return Err("RomRaider's definitions no longer identify this image; it was not written".into());
            }
        }
        patina_flash::write_file(path, req.image)?;
        Ok(format!("Wrote {} bytes to {}: open it in RomRaider, or flash it with the tool you use for RomRaider images.", req.image.len(), path.display()))
    }
}
