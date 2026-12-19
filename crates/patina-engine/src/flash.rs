//! Reading and reprogramming a controller over the engine's diagnostic connection, with the
//! core's flash engine (`patina_flash::method`).
//!
//! Flash methods are registered from outside, by the vendor crates the program was built with
//! (`Options::open`, `patina_vendor::Vendor::flash`), and selected by the name a
//! controller definition's `[flash] method` gives. The connection is the one the scan tab and
//! the diagnostic tools share ([`crate::diag`]); while a controller is read or written it is
//! marked busy and every other request is refused rather than kept waiting.
//!
//! A write is a session write plan ([`Session::prepare_image_write`]): the controller, the
//! method, the channel, the image's SHA-256 and where the backup goes are laid out first and
//! shown to whoever approves the write; [`Flash::write`] runs only with exactly those fields
//! and an image whose bytes hash to the planned SHA-256. Then the core's engine reads and keeps
//! the backup, checks everything it checks, and writes. Every read and write of a controller is
//! recorded in the session log as a diagnostic event.
//!
//! [`Session::prepare_image_write`]: patina_session::Session::prepare_image_write

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

use patina_defs::ControllerDef;
use patina_flash::method::{self, FlashError, Flashed, Methods, Progress};
use patina_project::{FlashRecord, FlashResult};
use patina_session::{ClientId, DiagnosticAction, ImageWrite, Seq, ShownWrite, WritePlan, WriteStatus};

use crate::{Engine, lock, system_ms};

/// A write refused before anything reached the controller.
fn untouched(why: String) -> FlashError {
    FlashError::Untouched(format!("nothing written: {why}"))
}

/// The tune project's record of writing plan `plan` (version `version` of `slot`), or `None`
/// when the write was refused or stopped before the controller was changed: that is not a
/// flash.
pub fn record(plan: &WritePlan, version: &str, slot: &str, outcome: &Result<Flashed, FlashError>) -> Option<FlashRecord> {
    let (result, sha256) = match outcome {
        Ok(done) => (FlashResult::Written, done.sha256.clone()),
        Err(e) if e.changed() => (FlashResult::Failed(e.message().to_string()), plan.content_hash.clone()),
        Err(_) => return None,
    };
    let image = plan.image.as_ref();
    Some(FlashRecord {
        version: version.to_string(),
        slot: slot.to_string(),
        definition: image.map_or(String::new(), |i| i.controller.clone()),
        sha256,
        when: chrono::Local::now().to_rfc3339(),
        result,
        note: image.map_or(String::new(), |i| format!("backup {}", i.backup)),
    })
}

/// The flash methods the engine was given. Lock order: this, then the diagnostic link.
#[derive(Default)]
pub(crate) struct FlashState {
    methods: Mutex<Methods>,
}

/// The engine's flash engine; from [`Engine::flash`].
pub struct Flash<'a> {
    e: &'a Engine,
}

impl Engine {
    /// Reading and writing controllers over the diagnostic connection.
    pub fn flash(&self) -> Flash<'_> {
        Flash { e: self }
    }
}

/// A controller's whole image, read over the connection.
#[derive(Debug, Clone)]
pub struct ReadImage {
    /// The controller definition it was identified as.
    pub controller: String,
    pub name: String,
    pub method: String,
    pub channel: String,
    pub image: Vec<u8>,
    pub sha256: String,
}

/// How [`Flash::read_memory`] reads: as which definition, and what differs from it.
#[derive(Debug, Clone, Default)]
pub struct ReadAs<'a> {
    /// The controller definition whose flash method reads.
    pub controller: &'a str,
    /// Another module than the one that definition's method asks.
    pub module: Option<patina_obd::Module>,
    /// Settings over the definition's `[flash.params]`.
    pub params: toml::Table,
}

/// A few bytes of a controller's memory, from [`Flash::read_memory`].
#[derive(Debug, Clone)]
pub struct MemoryRead {
    /// The flash method they were read with.
    pub method: String,
    /// The engine speed reported just before; `None` if nothing reported one.
    pub engine_rpm: Option<f64>,
    pub bytes: Vec<u8>,
}

/// A write to lay out: what, to which controller, and why.
pub struct WriteRequest<'a> {
    /// The controller's role, e.g. `ecm`.
    pub target: &'a str,
    pub summary: &'a str,
    /// What the next drive or log should show.
    pub prediction: &'a str,
    pub image: &'a [u8],
    /// Where the image comes from, as shown: a file path, a project version.
    pub image_label: &'a str,
    /// The controller definition; found from the image when not given.
    pub controller: Option<&'a str>,
    /// Where the backup goes; a new file under the engine's backup folder when not given.
    pub backup: Option<&'a Path>,
}

impl Flash<'_> {
    /// Add flash methods: `f` registers them (a vendor's `Vendor::flash`).
    pub fn register(&self, f: impl FnOnce(&mut Methods)) {
        f(&mut lock(&self.e.flash.methods));
    }

    /// The registered methods' names.
    pub fn methods(&self) -> Vec<&'static str> {
        lock(&self.e.flash.methods).ids().collect()
    }

    /// Where a backup goes when none is named: `backups/` in the state folder.
    pub fn backup_dir(&self) -> PathBuf {
        self.e.state_dir().join("backups")
    }

    fn candidates<'l>(&'l self, controller: Option<&str>) -> Result<Vec<&'l ControllerDef>, String> {
        Ok(match controller {
            Some(id) => {
                let c = self.e.library.controller(id).ok_or_else(|| format!("no controller definition '{id}'"))?;
                if c.flash.is_none() {
                    return Err(format!("{} has no [flash] section: no way to read or write it is known", c.id));
                }
                vec![c]
            }
            None => self.e.library.controllers().values().filter(|c| c.flash.is_some()).collect(),
        })
    }

    /// Read the whole image of the controller on the connection. The controller is the one
    /// named, or the first whose flash method reads its software back; the image read must hold
    /// that software and every sum the controller checks. `progress` sees each step.
    pub fn read(&self, client: ClientId, controller: Option<&str>, progress: &mut dyn FnMut(&Progress)) -> Result<ReadImage, String> {
        let candidates = self.candidates(controller)?;
        let methods = lock(&self.e.flash.methods);
        let d = self.e.diagnostics();
        let mut found = None;
        let r = d.hold_can("finding the controller by its software", |ch, channel| {
            let (c, f, m) = method::identify(&methods, candidates, ch)
                .ok_or("no controller with a known flash method answers on this connection with its software (is the key on and the engine stopped?)")?;
            found = Some((c.id.clone(), f.method.clone(), channel.to_string()));
            d.set_busy(&format!("reading {}", c.id));
            let image = method::read_controller(m, f, ch, &mut |p| {
                d.set_busy(&format!("reading {}: {}", c.id, p.describe()));
                progress(&p);
            })?;
            Ok(ReadImage {
                controller: c.id.clone(),
                name: c.name.clone(),
                method: f.method.clone(),
                channel: channel.to_string(),
                sha256: patina_cal::sha256_hex(&image),
                image,
            })
        });
        drop(methods);
        let channel = d.status().channel;
        match &r {
            Ok(img) => d.record(
                client,
                DiagnosticAction::ReadController,
                &channel,
                &format!("{} through {}: {} bytes, SHA-256 {}", img.controller, img.method, img.image.len(), img.sha256),
                true,
            ),
            Err(e) => {
                if let Some((c, m, _)) = &found {
                    d.record(client, DiagnosticAction::ReadController, &channel, &format!("{c} through {m}: {e}"), false);
                }
            }
        }
        r
    }

    /// Read `len` bytes at `addr` from the controller on the connection, the way `how`'s
    /// flash method reads, without taking the controller for that one
    /// ([`method::read_memory`]), or from another `module` than the one that is asked. Refused while the engine runs, as far as the vehicle says.
    pub fn read_memory(&self, client: ClientId, how: &ReadAs, addr: u64, len: u64) -> Result<MemoryRead, String> {
        let controller = how.controller;
        let candidates = self.candidates(Some(controller))?;
        let methods = lock(&self.e.flash.methods);
        let (_, f, m) =
            method::flashable(&methods, candidates).into_iter().next().ok_or_else(|| format!("{controller}'s flash method is not in this program"))?;
        let aimed = how.module.map(|to| m.aimed_at(f, to.request_id(), to.response_id())).transpose()?;
        let aimed = method::with_params(m, aimed.as_ref().unwrap_or(f), &how.params)?;
        let d = self.e.diagnostics();
        let rpm = d.with(None, |o| Ok(o.engine_rpm()))?;
        if let Some(n) = rpm.filter(|n| *n > 0.0) {
            return Err(format!("nothing read: the engine is running ({n:.0} rpm); stop it, key on"));
        }
        let r = d.hold_can(&format!("reading {len} bytes at {addr:#x}"), |ch, _| method::read_memory(m, &aimed, ch, addr, len));
        let whose = how.module.map_or(String::new(), |to| format!(" of module {to}"));
        let with = if how.params.is_empty() { String::new() } else { format!(" with {}", how.params) };
        let how = format!("{len} bytes at {addr:#x}{whose} through {} as {controller}{with}", f.method);
        let detail = match &r {
            Ok(_) => how,
            Err(e) => format!("{how}: {e}"),
        };
        d.record(client, DiagnosticAction::ReadMemory, &d.status().channel, &detail, r.is_ok());
        Ok(MemoryRead { method: f.method.clone(), engine_rpm: rpm, bytes: r? })
    }

    /// Lay out a write of `r.image` to the controller on the connection, as a session write
    /// plan. Touches no vehicle: the controller is found from the image (its size and software)
    /// or named, the image must be whole (its software and every sum the controller checks),
    /// and the backup must go to a file that does not exist yet.
    pub fn prepare(&self, client: ClientId, r: &WriteRequest) -> Result<WritePlan, String> {
        let info = self.e.diagnostics().status();
        if !info.connected {
            return Err("no vehicle connected: connect_vehicle first (the plan names the channel the write goes over)".into());
        }
        let candidates = self.candidates(r.controller)?;
        let id = {
            let methods = lock(&self.e.flash.methods);
            let fits = method::for_image(&methods, candidates, r.image);
            match (fits.as_slice(), r.controller) {
                ([(c, _, _)], _) => c.id.clone(),
                ([], Some(id)) => {
                    let c = self.e.library.controller(id).expect("a candidate");
                    let f = c.flash.as_ref().expect("a candidate has [flash]");
                    return Err(match methods.get(&f.method) {
                        None => format!("{id}'s flash method {} is not built into this program", f.method),
                        Some(_) => format!("the image is not {id}'s software: {}", method::image_problems(f, r.image).join("; ")),
                    });
                }
                ([], None) => return Err("no controller definition with a flash method applies to this image (its size and software)".into()),
                (many, None) => {
                    let ids: Vec<&str> = many.iter().map(|(c, _, _)| c.id.as_str()).collect();
                    return Err(format!("several controllers fit this image ({}): name one as controller", ids.join(", ")));
                }
                (_, Some(_)) => unreachable!("one candidate"),
            }
        };
        let c = self.e.library.controller(&id).expect("found in the library");
        let f = c.flash.clone().expect("a candidate has [flash]");
        let problems = method::image_problems(&f, r.image);
        if !problems.is_empty() {
            return Err(format!("this image cannot go to {}: {}", c.id, problems.join("; ")));
        }
        let backup = match r.backup {
            Some(p) => p.to_path_buf(),
            None => self.backup_dir().join(format!("{}-{}.bin", c.id, system_ms())),
        };
        let backup = std::path::absolute(&backup).unwrap_or(backup);
        if backup.exists() {
            return Err(format!("{} already exists: the backup goes to a new file", backup.display()));
        }
        let sha = patina_cal::sha256_hex(r.image);
        let image = ImageWrite {
            controller: c.id.clone(),
            method: f.method.clone(),
            channel: info.channel,
            image: r.image_label.to_string(),
            backup: backup.display().to_string(),
        };
        let mut s = self.e.session();
        let plan = s.prepare_image_write(client, r.target, r.summary, r.prediction, &sha, image).map_err(|e| e.to_string())?;
        Ok(s.state().writes[&plan].clone())
    }

    /// Write the image of plan `plan` to the controller, exactly as `shown` (the fields the
    /// approving call carried) and only if `image` is the planned one (its SHA-256). Before
    /// anything is erased the core's engine reads the controller, checks it holds the software
    /// the image is for, and keeps that backup in the planned file; after writing it reads the
    /// controller back. The plan is spent once the checks here pass, whatever happens on the
    /// bus: the controller may have changed.
    pub fn write(&self, client: ClientId, plan: Seq, shown: &ShownWrite, image: &[u8], progress: &mut dyn FnMut(&Progress)) -> Result<Flashed, FlashError> {
        let w = {
            let s = self.e.session();
            s.check_write(plan, shown).map_err(|e| untouched(e.to_string()))?;
            s.state().writes[&plan].clone()
        };
        let iw = w
            .image
            .clone()
            .ok_or_else(|| untouched(format!("write plan {plan} writes the draft, which Patina cannot build into an image over this path yet")))?;
        let sha = patina_cal::sha256_hex(image);
        if sha != w.content_hash {
            return Err(untouched(format!("the image's SHA-256 is now {sha}, not the {} the plan showed (the file changed?)", w.content_hash)));
        }
        let c = self.e.library.controller(&iw.controller).ok_or_else(|| untouched(format!("no controller definition '{}'", iw.controller)))?;
        let f = c.flash.as_ref().filter(|f| f.method == iw.method).ok_or_else(|| untouched(format!("{}'s flash method is no longer {}", c.id, iw.method)))?;
        let info = self.e.diagnostics().status();
        if !info.connected || info.channel != iw.channel {
            return Err(untouched(format!(
                "the plan is for {}, and the connection is {}",
                iw.channel,
                if info.connected { info.channel.as_str() } else { "closed" }
            )));
        }
        let backup = PathBuf::from(&iw.backup);
        if backup.exists() {
            return Err(untouched(format!("{} already exists, and a backup is never written over", backup.display())));
        }
        let methods = lock(&self.e.flash.methods);
        let m = methods.get(&iw.method).ok_or_else(|| untouched(format!("the flash method {} is not built into this program", iw.method)))?;
        self.e.session().execute_write(plan, shown).map_err(|e| untouched(e.to_string()))?;

        let d = self.e.diagnostics();
        let what = format!("writing {} (plan {plan})", c.id);
        // The connection refusing (busy, gone, not CAN) is before anything was sent.
        let r = d
            .hold_can(&what, |ch, _| {
                let mut keep = |b: &[u8]| -> Result<String, String> {
                    if let Some(dir) = backup.parent().filter(|p| !p.as_os_str().is_empty()) {
                        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
                    }
                    if backup.exists() {
                        return Err(format!("{} already exists", backup.display()));
                    }
                    patina_flash::write_file(&backup, b)?;
                    Ok(backup.display().to_string())
                };
                Ok(method::flash_controller(m, f, ch, image, &w.content_hash, &mut keep, &mut |p| {
                    d.set_busy(&format!("{what}: {}", p.describe()));
                    progress(&p);
                }))
            })
            .unwrap_or_else(|e| Err(untouched(e)));
        drop(methods);
        let backed_up = backup.exists();
        let detail = match &r {
            Ok(done) => format!(
                "plan {plan}: {} through {}, image {} written ({} bytes), read back and checked; backup {} in {}",
                c.id, iw.method, done.sha256, done.written, done.backup_sha256, iw.backup
            ),
            Err(e) => format!(
                "plan {plan}: {} through {}, image {}: {e}{}",
                c.id,
                iw.method,
                w.content_hash,
                if backed_up { format!(" (backup in {})", iw.backup) } else { String::new() }
            ),
        };
        if r.is_ok() || backed_up {
            d.controller_restarted();
        }
        d.record(client, DiagnosticAction::WriteController, &iw.channel, &detail, r.is_ok());
        r
    }

    /// Where the backup of a write of `slot`'s version `number` goes: a new file in
    /// [`Flash::backup_dir`], named for the slot, the version and the time.
    pub fn backup_for(&self, slot: &str, number: usize) -> PathBuf {
        self.backup_dir().join(format!("{slot}-v{number}-before-{}.bin", chrono::Local::now().format("%Y%m%d-%H%M%S")))
    }

    /// The prepared whole-image plans, newest first.
    pub fn prepared(&self) -> Vec<WritePlan> {
        let s = self.e.session();
        s.state().writes.values().rev().filter(|w| w.status == WriteStatus::Prepared && w.image.is_some()).cloned().collect()
    }
}
