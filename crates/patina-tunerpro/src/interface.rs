//! The folder of definitions, and TunerPro as a Read / Write Vehicle interface.

use std::{fmt::Write as _, fs, path::Path, sync::Arc};

use patina_cal::import::{self, FolderCache};
use patina_defs::{Library, OwnDefinition};
use patina_flash::{Candidate, Definition, Info, Interface, Medium, Read, ReadRequest, Setting, SettingKind, WriteRequest};

use crate::convert::{Converted, Misfit};
use crate::xdf::Xdf;

/// Definitions that fit an image (each with whether it names the image's calibration ID), and
/// why the others of its size do not (file, why).
pub type Fitting = (Vec<(Converted, bool)>, Vec<(String, Misfit)>);

/// The definitions in a folder (or one file), each read or why not.
#[derive(Debug, Default)]
pub struct Definitions {
    pub xdfs: Vec<Xdf>,
    /// Files that could not be read, with why (password-protected ones among them).
    pub unreadable: Vec<String>,
}

impl Definitions {
    pub fn load(path: &Path) -> Result<Self, String> {
        let mut d = Definitions::default();
        for f in &import::walk(path, "xdf")? {
            match Xdf::load(f) {
                Ok(x) => d.xdfs.push(x),
                Err(e) => d.unreadable.push(e),
            }
        }
        if d.xdfs.is_empty() {
            return Err(if d.unreadable.is_empty() {
                format!("no TunerPro definitions (.xdf) in {}", path.display())
            } else {
                format!("no readable TunerPro definitions in {}: {}", path.display(), d.unreadable.join("; "))
            });
        }
        Ok(d)
    }

    /// Every definition that fits `image`, converted; the ones that mention the image's
    /// calibration ID first. Also why the definitions of the image's size do not fit.
    /// Each fitting definition comes with whether it names the image's calibration ID.
    pub fn describe(&self, image: &[u8], lib: &Library) -> Fitting {
        let known = patina_cal::identify(lib, image).into_iter().find(|c| c.calibration.is_some());
        let id = known.and_then(|k| patina_cal::read_id(k.calibration.as_ref()?, image));
        let mut fits = Vec::new();
        let mut not = Vec::new();
        for x in self.xdfs.iter().filter(|x| x.fits_size(image.len())) {
            match x.describe(image, lib) {
                Ok(c) => fits.push((x, c)),
                Err(e) => not.push((x.file.clone(), e)),
            }
        }
        let named = |x: &Xdf| id.as_deref().is_some_and(|i| x.mentions(i));
        // Named for the image's ID, then the most checksums held, standard tables, tables.
        fits.sort_by_key(|(x, c)| (!named(x), std::cmp::Reverse(c.checksums), std::cmp::Reverse(c.standard.len()), std::cmp::Reverse(c.count)));
        not.sort_by_key(|(f, _)| !id.as_deref().is_some_and(|i| f.contains(i)));
        (fits.into_iter().map(|(x, c)| (c, named(x))).collect(), not)
    }
}

/// TunerPro, as an interface: its setting is the folder of definitions (XDF).
pub struct TunerPro {
    /// The last definitions loaded, by folder.
    cache: FolderCache<Definitions>,
}

impl Default for TunerPro {
    fn default() -> Self {
        TunerPro { cache: FolderCache::new("TunerPro definitions (XDF)") }
    }
}

impl TunerPro {
    fn definitions(&self, setting: &str) -> Result<Arc<Definitions>, String> {
        self.cache.get(setting, Definitions::load)
    }
}

impl Interface for TunerPro {
    fn info(&self) -> Info {
        Info {
            id: "tunerpro".into(),
            name: "TunerPro".into(),
            medium: Medium::Files,
            about: "TunerPro's image files (.bin), described by TunerPro definitions (XDF), e.g. the \
                    community definitions for GM's LS engine controllers. Patina converts the \
                    definition that fits the image and keeps that copy in the project."
                .into(),
            setting: Some(Setting { label: "Definitions folder", kind: SettingKind::Folder, example: "XDF" }),
            files: Some(("TunerPro image", &["bin"])),
            not_yet: None,
        }
    }

    fn read(&self, req: &ReadRequest) -> Result<Read, String> {
        let path = patina_flash::needs_file(req.file, "image file")?;
        let defs = self.definitions(req.setting)?;
        let image = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let (fits, not) = defs.describe(&image, req.lib);
        let mut candidates = Vec::new();
        for (c, named) in fits {
            let mut notes = Vec::new();
            if let Some(i) = &c.image_id {
                notes.push(if named {
                    format!("calibration ID {i}")
                } else {
                    format!("calibration ID {i}, which the definition does not name: check it is made for it")
                });
            }
            notes.push(format!(
                "{} {}{}",
                c.count,
                if c.count == 1 { "table" } else { "tables" },
                if c.standard.is_empty() { String::new() } else { format!(", as standard: {}", c.standard.join(", ")) }
            ));
            let n = c.checksums;
            notes.push(format!("{n} {} held on the image", if n == 1 { "checksum" } else { "checksums" }));
            if c.named_checksums == 0 {
                notes.push(format!(
                    "The definition names no checksums{}: an image written from it may fail checks the controller makes",
                    if n == 0 { String::new() } else { format!(" ({} from Patina's own definition kept)", if n == 1 { "the one" } else { "those" }) }
                ));
            }
            if !c.skipped.is_empty() {
                let n = c.skipped.len();
                notes.push(format!(
                    "{n} {} Patina cannot represent yet {} left out (listed at the end of the definition)",
                    if n == 1 { "item" } else { "items" },
                    if n == 1 { "is" } else { "are" }
                ));
            }
            notes.push("Every address and scaling is from the definition, graded W: not verified.".into());
            candidates.push(Candidate {
                title: c.title.clone(),
                definition: Definition::Own(OwnDefinition { id: c.id, controller: c.toml, tables: c.tables }),
                notes,
            });
        }
        if candidates.is_empty() {
            let mut why = format!("No TunerPro definition in the folder fits this {}-byte image", image.len());
            let known = patina_cal::identify(req.lib, &image).into_iter().find(|c| c.calibration.is_some());
            let id = known.and_then(|k| patina_cal::read_id(k.calibration.as_ref()?, &image));
            let mut not: Vec<&(String, Misfit)> = not.iter().collect();
            match (&known, &id) {
                (_, Some(i)) => {
                    let _ = write!(why, " (calibration ID {i})");
                    if not.iter().all(|(f, _)| !f.contains(i.as_str())) && defs.xdfs.iter().all(|x| !x.mentions(i)) {
                        let _ = write!(why, ". None of the definitions names {i}: the folder has none for it");
                        not.clear();
                    } else {
                        not.retain(|(f, _)| f.contains(i.as_str()));
                    }
                }
                (None, None) if not.iter().any(|(_, e)| e.plugin) => {
                    let _ = write!(
                        why,
                        ". Patina's own definitions do not recognise it, so the checksums TunerPro leaves to \
                         plugins cannot be checked"
                    );
                    not.retain(|(_, e)| !e.plugin);
                }
                _ => {}
            }
            if !not.is_empty() {
                let list: Vec<String> = not.iter().take(4).map(|(f, e)| format!("{f}: {e}")).collect();
                let _ = write!(why, ". {}{}", list.join("; "), if not.len() > 4 { format!("; and {} more", not.len() - 4) } else { String::new() });
            }
            if !defs.unreadable.is_empty() {
                let _ = write!(why, ". {} could not be read (password-protected definitions cannot)", defs.unreadable.len());
            }
            return Err(why);
        }
        let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
        let with = candidates.first().map_or(String::new(), |c| format!(", definition {}", c.title));
        Ok(Read { image, candidates, how: format!("TunerPro image file {name}{with}") })
    }

    fn write(&self, req: &WriteRequest) -> Result<String, String> {
        let path = patina_flash::needs_file(req.file, "image file")?;
        if let Some(m) = &req.definition.calibration {
            if m.size != req.image.len() as u64 {
                return Err(format!("the image is {} bytes, the definition {}; it was not written", req.image.len(), m.size));
            }
        }
        patina_flash::write_file(path, req.image)?;
        Ok(format!("Wrote {} bytes to {}: open it in TunerPro, or flash it with the tool you use for TunerPro images.", req.image.len(), path.display()))
    }
}
