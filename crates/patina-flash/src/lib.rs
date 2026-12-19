//! Reading and writing controllers: the interfaces Flash › Read Vehicle and Write Vehicle offer.
//!
//! An interface is what Patina reads a controller's image through and writes one back with:
//! hardware on the vehicle's bus (a CANable, an M2), or another tool's files (a plain image,
//! RomRaider). Every interface gives the same thing — an image and the definitions that could
//! describe it — so a project starts the same way whatever it was read with. Patina's own files
//! (projects, tables) are loaded and saved, never read or written through an interface.
//!
//! Vendor and format crates add interfaces with [`Interfaces::register`].

pub mod method;

use std::path::Path;

use patina_defs::{ControllerDef, Library, OwnDefinition};
use patina_transport::AdapterStatus;

/// Where an interface reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Medium {
    /// A controller on the vehicle's bus.
    Hardware,
    /// Another tool's files.
    Files,
}

/// What an interface needs set before it is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingKind {
    /// A serial port or device name (`COM5`).
    Port,
    /// A folder (another tool's definitions).
    Folder,
}

#[derive(Debug, Clone)]
pub struct Setting {
    pub label: &'static str,
    pub kind: SettingKind,
    pub example: &'static str,
}

/// What an interface is, for the picker.
#[derive(Debug, Clone)]
pub struct Info {
    /// `slcan`, `image`, `romraider`.
    pub id: String,
    pub name: String,
    pub medium: Medium,
    pub about: String,
    pub setting: Option<Setting>,
    /// For a file interface: what its files are called, and their extensions.
    pub files: Option<(&'static str, &'static [&'static str])>,
    /// Why it cannot read or write yet, when it cannot.
    pub not_yet: Option<String>,
}

/// A read.
pub struct ReadRequest<'a> {
    /// The interface's setting (port, folder), as the person gave it.
    pub setting: &'a str,
    /// For a file interface: the file to read.
    pub file: Option<&'a Path>,
    /// Patina's definitions.
    pub lib: &'a Library,
}

/// What describes an image.
#[derive(Debug, Clone, PartialEq)]
pub enum Definition {
    /// A controller definition in Patina's library, by id.
    Library(String),
    /// One that came with the read (converted from another tool's definitions); a project
    /// keeps it.
    Own(OwnDefinition),
}

impl Definition {
    pub fn id(&self) -> &str {
        match self {
            Definition::Library(id) => id,
            Definition::Own(o) => &o.id,
        }
    }

    pub fn own(&self) -> Option<&OwnDefinition> {
        match self {
            Definition::Library(_) => None,
            Definition::Own(o) => Some(o),
        }
    }
}

/// A definition that describes a read image.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub definition: Definition,
    pub title: String,
    /// What the person should know: tables it could not describe, and the like.
    pub notes: Vec<String>,
}

/// What a read gives.
pub struct Read {
    pub image: Vec<u8>,
    /// The definitions that describe the image, best first. Empty: none does.
    pub candidates: Vec<Candidate>,
    /// How it was read, kept in the project's stock record.
    pub how: String,
}

/// A write.
pub struct WriteRequest<'a> {
    pub setting: &'a str,
    /// For a file interface: the file to write.
    pub file: Option<&'a Path>,
    /// A built image: it has passed every build check.
    pub image: &'a [u8],
    pub definition: &'a ControllerDef,
}

pub trait Interface: Send + Sync {
    fn info(&self) -> Info;
    fn read(&self, req: &ReadRequest) -> Result<Read, String>;
    /// Write, and say what was done.
    fn write(&self, req: &WriteRequest) -> Result<String, String>;
}

/// The interfaces a program offers.
pub struct Interfaces {
    list: Vec<Box<dyn Interface>>,
}

impl Default for Interfaces {
    fn default() -> Self {
        Self::new()
    }
}

impl Interfaces {
    /// The hardware adapters patina-transport knows, and the plain image file.
    pub fn new() -> Self {
        let mut list: Vec<Box<dyn Interface>> = Vec::new();
        for k in patina_transport::adapter::builtin() {
            if k.scheme != "loopback" {
                list.push(hardware(k));
            }
        }
        list.push(Box::new(ImageFile));
        Self { list }
    }

    /// Add an interface, in place of any with the same id.
    pub fn register(&mut self, i: Box<dyn Interface>) {
        let id = i.info().id;
        match self.list.iter().position(|x| x.info().id == id) {
            Some(p) => self.list[p] = i,
            None => self.list.push(i),
        }
    }

    pub fn all(&self) -> impl Iterator<Item = &dyn Interface> {
        self.list.iter().map(|b| b.as_ref())
    }

    pub fn find(&self, id: &str) -> Option<&dyn Interface> {
        self.all().find(|i| i.info().id.eq_ignore_ascii_case(id))
    }
}

/// The file a file interface was given, or why not.
pub fn needs_file<'a>(file: Option<&'a Path>, what: &str) -> Result<&'a Path, String> {
    file.ok_or_else(|| format!("choose the {what} first"))
}

/// Write `bytes` to `path` through a temporary file, so a failed write leaves no half file.
pub fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension("patina-tmp");
    std::fs::write(&tmp, bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })
}

fn file_name(p: &Path) -> String {
    p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// A controller on the bus, through one of patina-transport's adapters: an interface for the
/// picker. Reading and writing over a bus take the controller's flash method
/// ([`method::read_controller`], [`method::flash_controller`]) on a channel the program holds
/// (the engine's diagnostic connection), with progress, so a front end runs them itself;
/// [`Interface::read`] and [`Interface::write`] here only say so.
pub fn hardware(kind: patina_transport::AdapterKind) -> Box<dyn Interface> {
    Box::new(Hardware { kind })
}

/// The channel URI for a hardware interface and its setting (a port, `host:port`, an image
/// for a virtual controller): transmitting, as reading and reprogramming need.
pub fn channel_uri(scheme: &str, setting: &str) -> String {
    let setting = setting.trim();
    if setting.contains("mode=") {
        format!("{scheme}:{setting}")
    } else if setting.contains('?') {
        format!("{scheme}:{setting}&mode=normal")
    } else {
        format!("{scheme}:{setting}?mode=normal")
    }
}

struct Hardware {
    kind: patina_transport::AdapterKind,
}

const OVER_THE_BUS: &str = "Reading and writing a controller over the bus run its flash method on the engine's diagnostic connection (the desktop app's Read / Write Vehicle, `patina flash`, MCP `read_controller` / `write_controller`).";

impl Interface for Hardware {
    fn info(&self) -> Info {
        // Flash methods talk CAN; an adapter that reaches only J1850 (or K-line) has none yet.
        let can = self.kind.open_can.is_some() || self.kind.status == AdapterStatus::Planned;
        let not_yet = if self.kind.status == AdapterStatus::Planned {
            Some("Patina cannot drive this adapter yet.".to_string())
        } else if !can {
            Some("No flash method reads or writes a controller over this network yet (they talk CAN).".to_string())
        } else {
            None
        };
        let about = if can {
            format!("{} Reads and writes a controller whose definition names a flash method, found on the bus by its software.", self.kind.notes)
        } else {
            self.kind.notes.to_string()
        };
        Info {
            id: self.kind.scheme.into(),
            name: self.kind.name.into(),
            medium: Medium::Hardware,
            about: about.trim().to_string(),
            setting: Some(Setting {
                label: "Port",
                kind: SettingKind::Port,
                example: self.kind.example.split_once(':').map_or("", |(_, t)| t.split('?').next().unwrap_or("")),
            }),
            files: None,
            not_yet,
        }
    }

    fn read(&self, _: &ReadRequest) -> Result<Read, String> {
        Err(self.info().not_yet.unwrap_or_else(|| OVER_THE_BUS.into()))
    }

    fn write(&self, _: &WriteRequest) -> Result<String, String> {
        Err(self.info().not_yet.unwrap_or_else(|| OVER_THE_BUS.into()))
    }
}

/// A plain image file (`.bin`), described by Patina's own definitions.
pub struct ImageFile;

impl Interface for ImageFile {
    fn info(&self) -> Info {
        Info {
            id: "image".into(),
            name: "Image file".into(),
            medium: Medium::Files,
            about: "A controller's whole image as a plain file (.bin), from any tool that reads or flashes one. \
                    Patina's own definitions describe it."
                .into(),
            setting: None,
            files: Some(("Image", &["bin", "rom", "img"])),
            not_yet: None,
        }
    }

    fn read(&self, req: &ReadRequest) -> Result<Read, String> {
        let path = needs_file(req.file, "image file")?;
        let image = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let candidates = patina_cal::identify(req.lib, &image)
            .into_iter()
            .map(|d| Candidate { definition: Definition::Library(d.id.clone()), title: d.name.clone(), notes: Vec::new() })
            .collect();
        Ok(Read { image, candidates, how: format!("image file {}", file_name(path)) })
    }

    fn write(&self, req: &WriteRequest) -> Result<String, String> {
        let path = needs_file(req.file, "image file")?;
        write_file(path, req.image)?;
        Ok(format!("Wrote {} bytes to {}.", req.image.len(), path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hardware_reads_through_a_flash_method() {
        let all = Interfaces::new();
        let ids: Vec<String> = all.all().map(|i| i.info().id).collect();
        assert!(ids.contains(&"slcan".into()) && ids.contains(&"m2".into()) && ids.contains(&"image".into()), "{ids:?}");
        assert!(!ids.contains(&"loopback".into()));
        let lib = Library::default();
        let err = all.find("slcan").unwrap().read(&ReadRequest { setting: "COM5", file: None, lib: &lib }).err().unwrap();
        assert!(err.contains("flash method"), "{err}");
        assert!(all.find("m2").unwrap().info().not_yet.is_some(), "a planned adapter says so");
        assert!(all.find("vpw").unwrap().info().not_yet.is_some(), "no flash method talks J1850");
        assert!(all.find("tcp").unwrap().info().not_yet.is_none());
        assert_eq!(channel_uri("tcp", "127.0.0.1:35000"), "tcp:127.0.0.1:35000?mode=normal");
        assert_eq!(channel_uri("slcan", "COM5?bitrate=500000"), "slcan:COM5?bitrate=500000&mode=normal");
        let err = all.find("image").unwrap().read(&ReadRequest { setting: "", file: None, lib: &lib }).err().unwrap();
        assert!(err.contains("choose the image file"), "{err}");
    }
}
