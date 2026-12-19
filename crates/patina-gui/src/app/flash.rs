//! Flash › Read Vehicle and Write Vehicle: the same steps whatever the interface — hardware on
//! the bus or another tool's files.
//!
//! Over the bus a controller is read and written by its flash method through the engine's
//! diagnostic connection (`patina_engine::flash`), the one the scan tab and AI clients share:
//! on a thread of its own, with its progress shown, since a whole image takes minutes. A write
//! is laid out first as a write plan — the controller, its method, the channel, the image's
//! SHA-256 and where the backup goes — and runs only when the person confirms exactly that.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    thread::JoinHandle,
    time::Duration,
};

use eframe::egui::{self, RichText, TextEdit};
use patina_cal::Build;
use patina_defs::ControllerDef;
use patina_engine::{
    Engine,
    flash::{ReadImage, WriteRequest as PlanRequest},
    project::OpenProject,
};
use patina_flash::{
    Candidate, Definition, Info, Interface, Interfaces, Medium, ReadRequest, SettingKind, WriteRequest,
    method::{FlashError, Flashed, Progress},
};
use patina_session::{ClientId, ShownWrite, WritePlan};

use super::{App, sentence, versions::version_label};

/// Work on the bus, on a thread of its own: its progress, and its result when done.
pub(super) struct Job<T> {
    /// The last progress, in words, and how far the counted part has got.
    progress: Arc<Mutex<(String, Option<f32>)>>,
    handle: Option<JoinHandle<Result<T, String>>>,
}

impl<T: Send + 'static> Job<T> {
    fn start(first: &str, f: impl FnOnce(&mut dyn FnMut(&Progress)) -> Result<T, String> + Send + 'static) -> Self {
        let progress = Arc::new(Mutex::new((first.to_string(), None)));
        let p = progress.clone();
        let handle = std::thread::spawn(move || {
            let mut report = |x: &Progress| {
                if let Ok(mut g) = p.lock() {
                    *g = (x.describe(), x.fraction());
                }
            };
            f(&mut report)
        });
        Self { progress, handle: Some(handle) }
    }

    /// The result once the thread is done (taken once).
    fn done(&mut self) -> Option<Result<T, String>> {
        if !self.handle.as_ref().is_some_and(|h| h.is_finished()) {
            return None;
        }
        let r = self.handle.take()?.join().unwrap_or_else(|_| Err("the job stopped unexpectedly".into()));
        Some(r)
    }

    /// Its progress line and bar; keeps the window repainting while it runs.
    fn show(&self, ui: &mut egui::Ui, pal: &crate::theme::Palette) {
        let (text, fraction) = self.progress.lock().map(|g| g.clone()).unwrap_or_default();
        ui.add_space(4.0);
        match fraction {
            Some(f) => {
                ui.add(egui::ProgressBar::new(f).desired_width(520.0).text(sentence(&text)));
            }
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new(sentence(&text)).color(pal.text));
                });
            }
        }
        ui.ctx().request_repaint_after(Duration::from_millis(150));
    }
}

/// Connect the engine's diagnostic connection to `uri` unless it already is. Another channel
/// is refused: the scan tab or an AI holds it. Returns whether this call opened it.
fn ensure_connected(engine: &Engine, me: ClientId, uri: &str) -> Result<bool, String> {
    let st = engine.diagnostics().status();
    if st.connected {
        return if st.channel == uri {
            Ok(false)
        } else {
            Err(format!("the diagnostic connection is open on {} (the scan tab or an AI client holds it); disconnect it first", st.channel))
        };
    }
    engine.diagnostics().connect(me, uri)?;
    Ok(true)
}

/// Read the controller on `uri` through its flash method, as a Read Vehicle read.
fn read_over_bus(engine: &Engine, me: ClientId, uri: &str, progress: &mut dyn FnMut(&Progress)) -> Result<patina_flash::Read, String> {
    let opened = ensure_connected(engine, me, uri)?;
    let r = engine.flash().read(me, None, progress);
    if opened {
        let _ = engine.diagnostics().disconnect(me);
    }
    let ReadImage { controller, name, method, channel, image, sha256 } = r?;
    let mut candidates = vec![Candidate { definition: Definition::Library(controller.clone()), title: name, notes: Vec::new() }];
    for d in patina_cal::identify(&engine.library, &image) {
        if d.id != controller {
            candidates.push(Candidate { definition: Definition::Library(d.id.clone()), title: d.name.clone(), notes: Vec::new() });
        }
    }
    Ok(patina_flash::Read { image, candidates, how: format!("read over {channel} with {method} (SHA-256 {sha256})") })
}

/// A write laid out and waiting for the person's confirmation.
pub(super) struct Planned {
    plan: WritePlan,
    image: Vec<u8>,
    version: String,
    /// Whether the window opened the connection (and so closes it when done).
    opened: bool,
}

/// The Read Vehicle window: read a controller, then start a project from what was read.
#[derive(Default)]
pub(super) struct ReadVehicle {
    interface: String,
    setting: String,
    file: Option<PathBuf>,
    read: Option<patina_flash::Read>,
    /// The candidate definition chosen.
    chosen: usize,
    name: String,
    vehicle: String,
    parent: Option<PathBuf>,
    error: Option<String>,
    /// A read over the bus, while it runs.
    job: Option<Job<patina_flash::Read>>,
}

/// The Write Vehicle window: build a saved version and write it through an interface.
pub(super) struct WriteVehicle {
    version: String,
    slot: String,
    interface: String,
    setting: String,
    /// What the next drive should show: no write to a controller without one.
    prediction: String,
    result: Option<Result<String, String>>,
    /// Laying out the write (connecting, checking the image), then the plan to confirm.
    preparing: Option<Job<Planned>>,
    planned: Option<Planned>,
    /// The write itself, while it runs.
    /// The write; its own error says whether the controller was changed.
    writing: Option<Job<Result<Flashed, FlashError>>>,
}

/// The interface picker: hardware first, then other tools' files. True when the choice changed.
fn picker(ui: &mut egui::Ui, interfaces: &Interfaces, id: &mut String, salt: &str) -> bool {
    let before = id.clone();
    let current = interfaces.find(id).map(|i| i.info().name).unwrap_or_default();
    egui::ComboBox::from_id_salt(salt).width(340.0).height(480.0).selected_text(current).show_ui(ui, |ui| {
        for (medium, heading) in [(Medium::Hardware, "On the vehicle"), (Medium::Files, "Another tool's files")] {
            ui.label(RichText::new(heading).small().strong());
            for i in interfaces.all().map(|i| i.info()).filter(|i| i.medium == medium) {
                let label = if i.not_yet.is_some() { format!("{}  (not yet)", i.name) } else { i.name.clone() };
                ui.selectable_value(id, i.id.clone(), label);
            }
            ui.add_space(4.0);
        }
    });
    *id != before
}

/// What the interface is, and why it cannot be used yet if it cannot.
fn about(ui: &mut egui::Ui, info: &Info, pal: &crate::theme::Palette) {
    ui.label(RichText::new(&info.about).color(pal.text_weak));
    if let Some(n) = &info.not_yet {
        ui.label(RichText::new(n).color(pal.error));
    }
}

/// The interface's setting (a port, a folder), as a grid row. True when it changed.
fn setting_row(ui: &mut egui::Ui, info: &Info, setting: &mut String, pal: &crate::theme::Palette) -> bool {
    let Some(s) = &info.setting else { return false };
    let mut changed = false;
    ui.label(s.label);
    match s.kind {
        SettingKind::Folder => {
            ui.horizontal(|ui| {
                // Typed or pasted, or chosen.
                changed |= ui.add(TextEdit::singleline(setting).hint_text(format!("e.g. {}", s.example)).desired_width(250.0).text_color(pal.text)).changed();
                if ui.button("Choose…").clicked() {
                    if let Some(dir) = rfd::FileDialog::new().set_title(format!("{} — {}", info.name, s.label)).pick_folder() {
                        *setting = dir.display().to_string();
                        changed = true;
                    }
                }
            });
        }
        SettingKind::Port => {
            changed = ui.add(TextEdit::singleline(setting).hint_text(s.example).desired_width(160.0)).changed();
        }
    }
    ui.end_row();
    changed
}

impl App {
    fn default_interface(&self) -> String {
        if self.interfaces.find(&self.last_interface).is_some() { self.last_interface.clone() } else { "image".into() }
    }

    pub(super) fn start_read(&mut self) {
        let interface = self.default_interface();
        self.read_vehicle =
            Some(ReadVehicle { setting: self.interface_settings.get(&interface).cloned().unwrap_or_default(), interface, ..Default::default() });
    }

    /// Open Write Vehicle on `version` (default: the latest save).
    pub(super) fn start_write(&mut self, version: Option<String>) {
        let Some(p) = &self.project else { return };
        let version = version.or_else(|| p.versions.first().map(|v| v.id.clone())).unwrap_or_default();
        let slot = p.project.slots().first().map(|s| s.slot.clone()).unwrap_or_default();
        let interface = self.default_interface();
        self.write_vehicle = Some(WriteVehicle {
            setting: self.interface_settings.get(&interface).cloned().unwrap_or_default(),
            interface,
            version,
            slot,
            prediction: String::new(),
            result: None,
            preparing: None,
            planned: None,
            writing: None,
        });
    }

    pub(super) fn read_vehicle_window(&mut self, ctx: &egui::Context) {
        let pal = self.pal;
        let App { read_vehicle, interfaces, interface_settings, last_interface, engine, me, .. } = self;
        let Some(rv) = read_vehicle else { return };
        let me = *me;
        let (mut close, mut create) = (false, false);
        egui::Window::new("Read Vehicle").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.set_max_width(560.0);
            ui.label(
                RichText::new(
                    "Read a controller's whole image, then start a project from it. The project keeps the image untouched and every version you save.",
                )
                .color(pal.text_weak),
            );
            ui.add_space(8.0);
            read_interface_row(ui, rv, interfaces, interface_settings);
            let Some(iface) = interfaces.find(&rv.interface) else { return };
            let info = iface.info();
            about(ui, &info, &pal);
            ui.add_space(8.0);
            egui::Grid::new("read-vehicle").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                let do_read = read_source_rows(ui, rv, &info, interface_settings, &pal);
                perform_read(rv, iface, &info, do_read, last_interface, engine, me);
                identified_rows(ui, rv, &pal);
            });
            read_status(ui, rv, &info, &pal);
            ui.add_space(10.0);
            read_buttons(ui, rv, &mut create, &mut close);
        });
        if create {
            self.create_project(ctx);
            return;
        }
        if close {
            self.read_vehicle = None;
        }
    }

    /// Start the project from what Read Vehicle read, and open it; or say why not.
    fn create_project(&mut self, ctx: &egui::Context) {
        let Some(rv) = &mut self.read_vehicle else { return };
        let (Some(read), Some(parent)) = (&rv.read, &rv.parent) else { return };
        let Some(c) = read.candidates.get(rv.chosen) else { return };
        let dir = parent.join(rv.name.trim());
        let result = patina_project::start_from_read(
            &dir,
            rv.name.trim(),
            rv.vehicle.trim(),
            c.definition.id(),
            c.definition.own(),
            None,
            &read.image,
            &read.how,
            &self.engine.library,
            &patina_cal::Registry::new(),
        )
        .map(|_| ());
        match result {
            Ok(()) => {
                self.read_vehicle = None;
                self.launch_project(ctx, &dir);
            }
            Err(e) => rv.error = Some(sentence(&e)),
        }
    }

    pub(super) fn write_vehicle_window(&mut self, ctx: &egui::Context) {
        let pal = self.pal;
        let App { write_vehicle, interfaces, interface_settings, last_interface, project, engine, me, .. } = self;
        let (Some(wv), Some(p)) = (write_vehicle, project) else { return };
        let me = *me;
        let mut close = false;
        finish_write_jobs(wv, p, engine, me);
        let busy = wv.preparing.is_some() || wv.writing.is_some();
        egui::Window::new("Write Vehicle").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.set_max_width(560.0);
            ui.label(RichText::new("Build a saved version — every check runs first — and write it through an interface.").color(pal.text_weak));
            ui.add_space(8.0);
            write_interface_row(ui, wv, interfaces, interface_settings, busy);
            let Some(iface) = interfaces.find(&wv.interface) else { return };
            let info = iface.info();
            let bus = info.medium == Medium::Hardware;
            about(ui, &info, &pal);
            ui.add_space(8.0);
            write_form(ui, wv, p, &info, interface_settings, busy, bus, &pal);
            if let Some(pl) = &wv.planned {
                write_plan(ui, pl, engine, &pal);
            }
            write_status(ui, wv, &pal);
            ui.add_space(10.0);
            write_buttons(ui, wv, p, iface, &info, busy, bus, engine, me, last_interface, &pal, &mut close);
        });
        if close {
            self.write_vehicle = None;
        }
    }
}

/// Read Vehicle's interface picker; another interface brings back its own setting and clears
/// what was read.
fn read_interface_row(ui: &mut egui::Ui, rv: &mut ReadVehicle, interfaces: &Interfaces, interface_settings: &mut HashMap<String, String>) {
    ui.horizontal(|ui| {
        ui.label("Interface");
        let old = rv.interface.clone();
        if rv.job.is_none() && picker(ui, interfaces, &mut rv.interface, "read-interface") {
            interface_settings.insert(old, std::mem::take(&mut rv.setting));
            rv.setting = interface_settings.get(&rv.interface).cloned().unwrap_or_default();
            (rv.file, rv.read, rv.error) = (None, None, None);
        }
    });
}

/// The interface's setting and what to read (a file, or the controller), as grid rows. True
/// when the person asked for a read.
fn read_source_rows(
    ui: &mut egui::Ui,
    rv: &mut ReadVehicle,
    info: &Info,
    interface_settings: &mut HashMap<String, String>,
    pal: &crate::theme::Palette,
) -> bool {
    let mut do_read = false;
    if setting_row(ui, info, &mut rv.setting, pal) {
        interface_settings.insert(rv.interface.clone(), rv.setting.clone());
        (rv.read, rv.error) = (None, None);
    }
    match info.files {
        Some((what, exts)) => {
            ui.label(what);
            ui.horizontal(|ui| {
                let shown = rv.file.as_ref().and_then(|p| p.file_name()).map_or("—".into(), |n| n.to_string_lossy().into_owned());
                ui.label(RichText::new(shown).color(pal.text));
                if ui.button("Choose…").clicked() {
                    if let Some(path) = rfd::FileDialog::new().set_title(format!("{} — {what}", info.name)).add_filter(what, exts).pick_file() {
                        rv.file = Some(path);
                        do_read = true;
                    }
                }
            });
        }
        None => {
            ui.label("Controller");
            if ui.add_enabled(rv.job.is_none() && info.not_yet.is_none(), egui::Button::new("Read")).clicked() {
                do_read = true;
            }
        }
    }
    ui.end_row();
    do_read
}

/// Carry out a read the person asked for (`do_read`), and take a read over the bus once it is
/// done. Draws nothing.
fn perform_read(rv: &mut ReadVehicle, iface: &dyn Interface, info: &Info, mut do_read: bool, last_interface: &mut String, engine: &Arc<Engine>, me: ClientId) {
    if do_read && info.medium == Medium::Hardware {
        // Over the bus: the controller's flash method, on a thread, with progress.
        *last_interface = rv.interface.clone();
        (rv.error, rv.read, rv.chosen) = (None, None, 0);
        let (engine, uri) = (engine.clone(), patina_flash::channel_uri(&info.id, &rv.setting));
        rv.job = Some(Job::start(&format!("connecting to {uri}"), move |p| read_over_bus(&engine, me, &uri, p)));
        do_read = false;
    }
    if let Some(r) = rv.job.as_mut().and_then(Job::done) {
        rv.job = None;
        match r {
            Ok(r) => rv.read = Some(r),
            Err(e) => rv.error = Some(sentence(&e)),
        }
    }
    if do_read {
        *last_interface = rv.interface.clone();
        rv.error = None;
        rv.chosen = 0;
        match iface.read(&ReadRequest { setting: &rv.setting, file: rv.file.as_deref(), lib: &engine.library }) {
            Ok(r) => {
                if r.candidates.is_empty() {
                    rv.error = Some(match info.id.as_str() {
                        "image" => "No controller definition in Patina describes this image (its size and calibration ID). If another tool's definitions describe it, read it through that tool (RomRaider, say).".into(),
                        _ => format!("None of {}'s definitions identify this image.", info.name),
                    });
                }
                if rv.name.is_empty() {
                    rv.name = rv.file.as_ref().and_then(|p| p.file_stem()).map_or(String::new(), |s| s.to_string_lossy().into_owned());
                }
                rv.read = Some(r);
            }
            Err(e) => {
                rv.read = None;
                rv.error = Some(sentence(&e));
            }
        }
    }
}

/// Once something identifies the image: what it was identified as, and the project's name,
/// vehicle and folder, as grid rows.
fn identified_rows(ui: &mut egui::Ui, rv: &mut ReadVehicle, pal: &crate::theme::Palette) {
    let candidates = rv.read.as_ref().map_or(&[][..], |r| &r.candidates[..]);
    if !candidates.is_empty() {
        ui.label("Identified as");
        if candidates.len() == 1 {
            ui.label(&candidates[0].title);
        } else {
            egui::ComboBox::from_id_salt("read-candidate").selected_text(&candidates[rv.chosen.min(candidates.len() - 1)].title).show_ui(ui, |ui| {
                for (i, c) in candidates.iter().enumerate() {
                    ui.selectable_value(&mut rv.chosen, i, &c.title);
                }
            });
        }
        ui.end_row();
        if let Some(c) = candidates.get(rv.chosen) {
            if !c.notes.is_empty() {
                ui.label("");
                ui.label(RichText::new(c.notes.join("\n")).color(pal.text_weak));
                ui.end_row();
            }
        }
        ui.label("Project name");
        ui.add(TextEdit::singleline(&mut rv.name).desired_width(280.0));
        ui.end_row();
        ui.label("Vehicle");
        ui.add(TextEdit::singleline(&mut rv.vehicle).hint_text("e.g. 2011 Armada, VK56DE").desired_width(280.0));
        ui.end_row();
        ui.label("Save in");
        ui.horizontal(|ui| {
            // Typed or pasted, or chosen.
            let mut text = rv.parent.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
            let edit = TextEdit::singleline(&mut text).hint_text("a folder").desired_width(250.0).text_color(pal.text);
            if ui.add(edit).changed() {
                rv.parent = (!text.is_empty()).then(|| PathBuf::from(&text));
            }
            if ui.button("Choose…").clicked() {
                if let Some(dir) = rfd::FileDialog::new().set_title("Folder for the project").pick_folder() {
                    rv.parent = Some(dir);
                }
            }
        });
        ui.end_row();
    }
}

/// Below the form: the project's folder, a read's progress, what a read over the bus read, and
/// any error.
fn read_status(ui: &mut egui::Ui, rv: &ReadVehicle, info: &Info, pal: &crate::theme::Palette) {
    if let (Some(parent), false, true) = (&rv.parent, rv.name.trim().is_empty(), rv.read.as_ref().is_some_and(|r| !r.candidates.is_empty())) {
        ui.label(RichText::new(format!("The project will be the folder {}", parent.join(rv.name.trim()).display())).color(pal.text_weak));
    }
    if let Some(job) = &rv.job {
        job.show(ui, pal);
    }
    if let (Some(r), None) = (&rv.read, &rv.job) {
        if info.medium == Medium::Hardware {
            ui.label(
                RichText::new(format!("Read {} bytes, {}; its software and every sum the controller checks hold.", r.image.len(), r.how)).color(pal.text_weak),
            );
        }
    }
    if let Some(e) = &rv.error {
        ui.add_space(4.0);
        ui.label(RichText::new(e).color(pal.error));
    }
}

/// Create project and Cancel.
fn read_buttons(ui: &mut egui::Ui, rv: &ReadVehicle, create: &mut bool, close: &mut bool) {
    ui.horizontal(|ui| {
        let ready = rv.job.is_none() && rv.read.as_ref().is_some_and(|r| !r.candidates.is_empty()) && rv.parent.is_some() && !rv.name.trim().is_empty();
        if ui.add_enabled(ready, egui::Button::new("Create project")).clicked() {
            *create = true;
        }
        // A read on the bus is not left half done.
        if ui.add_enabled(rv.job.is_none(), egui::Button::new("Cancel")).clicked() {
            *close = true;
        }
    });
}

/// Finished work on the bus: a write laid out (or why not), or a write done, which the project
/// records.
fn finish_write_jobs(wv: &mut WriteVehicle, p: &mut OpenProject, engine: &Engine, me: ClientId) {
    if let Some(r) = wv.preparing.as_mut().and_then(Job::done) {
        wv.preparing = None;
        match r {
            Ok(planned) => wv.planned = Some(planned),
            Err(e) => wv.result = Some(Err(sentence(&e))),
        }
    }
    if let Some(r) = wv.writing.as_mut().and_then(Job::done) {
        wv.writing = None;
        // A job that stopped unexpectedly may have changed the controller.
        let r = r.unwrap_or_else(|e| Err(FlashError::Changed(e)));
        let planned = wv.planned.take();
        if let Some(pl) = &planned {
            if pl.opened {
                let _ = engine.diagnostics().disconnect(me);
            }
        }
        let backup = planned.as_ref().and_then(|x| x.plan.image.as_ref()).map_or(String::new(), |i| i.backup.clone());
        // A refusal before anything was erased is not a flash; anything after is recorded.
        let rec = planned.as_ref().and_then(|x| patina_engine::flash::record(&x.plan, &x.version, &wv.slot, &r));
        let shown = match r {
            Ok(done) => Ok(format!(
                "Written and read back: the controller holds the image (SHA-256 {}). {} bytes differ only where its own reprogramming code keeps records. Backup of what it held: {backup}.",
                done.sha256, done.kept_differences
            )),
            Err(e) => Err(sentence(e.message())),
        };
        let kept = match rec {
            Some(rec) => p.project.record_flash(rec).and_then(|()| p.refresh()),
            None => Ok(()),
        };
        wv.result = Some(match (shown, kept) {
            (r, Ok(())) => r,
            (Ok(m), Err(e)) => Ok(format!("{m} (The project could not record the flash: {e}.)")),
            (Err(m), Err(_)) => Err(m),
        });
    }
}

/// Write Vehicle's interface picker, fixed while work runs or a plan waits; another interface
/// brings back its own setting.
fn write_interface_row(ui: &mut egui::Ui, wv: &mut WriteVehicle, interfaces: &Interfaces, interface_settings: &mut HashMap<String, String>, busy: bool) {
    ui.add_enabled_ui(!busy && wv.planned.is_none(), |ui| {
        ui.horizontal(|ui| {
            ui.label("Interface");
            let old = wv.interface.clone();
            if picker(ui, interfaces, &mut wv.interface, "write-interface") {
                interface_settings.insert(old, std::mem::take(&mut wv.setting));
                wv.setting = interface_settings.get(&wv.interface).cloned().unwrap_or_default();
                wv.result = None;
            }
        });
    });
}

/// The version, the controller, the interface's setting and (over the bus) the prediction, as
/// a grid, fixed while work runs or a plan waits.
#[allow(clippy::too_many_arguments)]
fn write_form(
    ui: &mut egui::Ui,
    wv: &mut WriteVehicle,
    p: &OpenProject,
    info: &Info,
    interface_settings: &mut HashMap<String, String>,
    busy: bool,
    bus: bool,
    pal: &crate::theme::Palette,
) {
    ui.add_enabled_ui(!busy && wv.planned.is_none(), |ui| {
        egui::Grid::new("write-vehicle").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
            ui.label("Version");
            let current = p.versions.iter().find(|v| v.id == wv.version).map_or(String::new(), |v| format!("{} · {}", version_label(v), v.summary));
            egui::ComboBox::from_id_salt("write-version").width(340.0).selected_text(current).show_ui(ui, |ui| {
                for v in &p.versions {
                    ui.selectable_value(&mut wv.version, v.id.clone(), format!("{} · {}", version_label(v), v.summary));
                }
            });
            ui.end_row();
            let slots = p.project.slots();
            ui.label("Controller");
            let name = |slot: &str| format!("{} · {}", slot.to_uppercase(), p.project.definition(slot).map_or("", |d| d.name.as_str()));
            if slots.len() > 1 {
                egui::ComboBox::from_id_salt("write-slot").selected_text(name(&wv.slot)).show_ui(ui, |ui| {
                    for s in &slots {
                        ui.selectable_value(&mut wv.slot, s.slot.clone(), name(&s.slot));
                    }
                });
            } else {
                ui.label(name(&wv.slot));
            }
            ui.end_row();
            if setting_row(ui, info, &mut wv.setting, pal) {
                interface_settings.insert(wv.interface.clone(), wv.setting.clone());
            }
            if bus {
                ui.label("Prediction");
                ui.add(TextEdit::singleline(&mut wv.prediction).hint_text("what the next drive or log should show").desired_width(340.0));
                ui.end_row();
            }
        });
    });
}

/// The plan, as the write will run it: confirm exactly this.
fn write_plan(ui: &mut egui::Ui, pl: &Planned, engine: &Engine, pal: &crate::theme::Palette) {
    let iw = pl.plan.image.as_ref();
    let def = iw.and_then(|i| engine.library.controller(&i.controller));
    let flash = def.and_then(|d| d.flash.as_ref());
    ui.add_space(8.0);
    ui.label(RichText::new("Write this?").strong());
    egui::Grid::new("write-plan").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
        let mut row = |k: &str, v: String| {
            ui.label(k);
            ui.label(RichText::new(v).color(pal.text));
            ui.end_row();
        };
        row("Controller", def.map_or_else(|| iw.map_or(String::new(), |i| i.controller.clone()), |d| format!("{} ({})", d.name, d.id)));
        row("Method", flash.map_or(String::new(), |f| format!("{} [{}] {}", f.method, f.provenance.evidence, f.provenance.note).trim().to_string()));
        row("Channel", iw.map_or(String::new(), |i| i.channel.clone()));
        row("Image", iw.map_or(String::new(), |i| i.image.clone()));
        row("SHA-256", pl.plan.content_hash.clone());
        row("Erases and writes", flash.map_or(String::new(), |f| format!("{:#x}..{:#x} of {:#x} bytes", f.writes.0, f.writes.1, f.size)));
        row("Backup", iw.map_or(String::new(), |i| i.backup.clone()));
        row("Prediction", pl.plan.prediction.clone());
    });
    ui.label(
        RichText::new("The controller's whole image is read and kept in the backup file first. Then its program and calibration are erased and the image written; it is read back afterwards. Key on, engine stopped, a steady supply; it takes minutes and must not be interrupted.")
            .color(pal.text_weak),
    );
}

/// The progress of work on the bus, and how the last step ended.
fn write_status(ui: &mut egui::Ui, wv: &WriteVehicle, pal: &crate::theme::Palette) {
    if let Some(job) = &wv.preparing {
        job.show(ui, pal);
    }
    if let Some(job) = &wv.writing {
        job.show(ui, pal);
    }
    match &wv.result {
        Some(Ok(m)) => {
            ui.add_space(4.0);
            ui.label(RichText::new(m).color(pal.text));
        }
        Some(Err(e)) => {
            ui.add_space(4.0);
            ui.label(RichText::new(e).color(pal.error));
        }
        None => {}
    }
}

/// The buttons: with a plan laid out, Write to the controller and Cancel; else Write file… or
/// Prepare write… (which builds the version), and Close.
#[allow(clippy::too_many_arguments)]
fn write_buttons(
    ui: &mut egui::Ui,
    wv: &mut WriteVehicle,
    p: &OpenProject,
    iface: &dyn Interface,
    info: &Info,
    busy: bool,
    bus: bool,
    engine: &Arc<Engine>,
    me: ClientId,
    last_interface: &mut String,
    pal: &crate::theme::Palette,
    close: &mut bool,
) {
    ui.horizontal(|ui| {
        if let Some(pl) = &wv.planned {
            if wv.writing.is_none() {
                let write = egui::Button::new(RichText::new("Write to the controller").color(pal.error));
                if ui.add(write).clicked() {
                    let (engine, plan, image) = (engine.clone(), pl.plan.clone(), pl.image.clone());
                    wv.result = None;
                    wv.writing = Some(Job::start("reading the backup", move |progress| {
                        Ok(engine.flash().write(me, plan.seq, &ShownWrite::of(&plan), &image, progress))
                    }));
                }
                if ui.button("Cancel").clicked() {
                    if pl.opened {
                        let _ = engine.diagnostics().disconnect(me);
                    }
                    wv.planned = None;
                }
            }
            return;
        }
        let label = if info.files.is_some() { "Write file…" } else { "Prepare write…" };
        let ready = !wv.version.is_empty() && !busy && info.not_yet.is_none() && (!bus || !wv.prediction.trim().is_empty());
        if ui.add_enabled(ready, egui::Button::new(label)).clicked() {
            *last_interface = wv.interface.clone();
            wv.result = None;
            let file = match info.files {
                Some((what, exts)) => {
                    let number = p.versions.iter().find(|v| v.id == wv.version).map_or(0, |v| v.number);
                    let suggested = format!("{}-v{number}-{}.bin", p.name().replace([' ', '/', '\\'], "-"), wv.slot);
                    match rfd::FileDialog::new().set_title(format!("{} — {what}", info.name)).set_file_name(&suggested).add_filter(what, exts).save_file() {
                        Some(f) => Some(f),
                        None => return,
                    }
                }
                None => None,
            };
            let built = match p.project.build(&p.reg, &wv.version, &wv.slot) {
                Err(e) => Err(format!("Cannot build: {}", sentence(&e))),
                Ok(b) => p.project.definition(&wv.slot).map(|def| (b, def)).ok_or_else(|| "The project has no definition for this controller.".to_string()),
            };
            match (built, bus) {
                (Err(e), _) => wv.result = Some(Err(e)),
                (Ok((b, def)), false) => {
                    wv.result = Some(
                        iface.write(&WriteRequest { setting: &wv.setting, file: file.as_deref(), image: &b.image, definition: def }).map_err(|e| sentence(&e)),
                    );
                }
                (Ok((b, def)), true) => prepare_write(wv, p, info, b, def, engine, me),
            }
        }
        if ui.add_enabled(!busy, egui::Button::new("Close")).clicked() {
            *close = true;
        }
    });
}

/// Over the bus: connect and lay the write out as a plan to confirm, on a thread.
fn prepare_write(wv: &mut WriteVehicle, p: &OpenProject, info: &Info, b: Build, def: &ControllerDef, engine: &Arc<Engine>, me: ClientId) {
    let number = p.versions.iter().find(|v| v.id == wv.version).map_or(0, |v| v.number);
    let summary = p.versions.iter().find(|v| v.id == wv.version).map_or(String::new(), |v| v.summary.clone());
    let label = format!("{} version {number} ({}), {}", p.name(), &wv.version[..7.min(wv.version.len())], wv.slot);
    let controller = engine.library.controller(&def.id).filter(|c| c.flash.is_some()).map(|c| c.id.clone());
    let backup = engine.flash().backup_for(&wv.slot, number);
    let (engine, uri, target, prediction, version) =
        (engine.clone(), patina_flash::channel_uri(&info.id, &wv.setting), wv.slot.clone(), wv.prediction.trim().to_string(), wv.version.clone());
    let summary = if summary.trim().is_empty() { format!("version {number}") } else { format!("version {number}: {summary}") };
    wv.preparing = Some(Job::start(&format!("connecting to {uri}"), move |_| {
        let opened = ensure_connected(&engine, me, &uri)?;
        let r = engine.flash().prepare(
            me,
            &PlanRequest {
                target: &target,
                summary: &summary,
                prediction: &prediction,
                image: &b.image,
                image_label: &label,
                controller: controller.as_deref(),
                backup: Some(&backup),
            },
        );
        match r {
            Ok(plan) => Ok(Planned { plan, image: b.image, version, opened }),
            Err(e) => {
                if opened {
                    let _ = engine.diagnostics().disconnect(me);
                }
                Err(e)
            }
        }
    }));
}
