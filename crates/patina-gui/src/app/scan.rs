//! The scan-tool tab: a live OBD-II data stream read from a controller over CAN.
//!
//! The connection is the engine's ([`patina_engine::diag`]), not the tab's: only one process
//! can hold an adapter, and AI clients use the same connection over MCP. So the tab is a client
//! of it, as the table editor is a client of the session — connecting here connects the engine,
//! a connection an AI opened shows here, and clearing codes or opening the vendor session goes
//! through the engine, which records it in the session log (the Activity view lists them).
//!
//! The OBD reads block, so polling runs on a background thread that reads through the engine
//! one request at a time (an AI's requests interleave) and publishes snapshots into a shared
//! buffer; the UI only reads the latest snapshot and asks for a repaint.

use std::{
    collections::VecDeque,
    fs::File,
    io::BufWriter,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use eframe::egui::{self, RichText, Ui, vec2};
use patina_engine::Engine;
use patina_obd::Module;
use patina_session::{ClientId, EventKind};

use crate::{gauge, theme::Palette};

mod poller;

use poller::{Link, poll};

/// Points of history kept per PID for the sparkline.
const HISTORY: usize = 240;

/// One live PID row.
struct Row {
    pid: u8,
    name: String,
    unit: String,
    value: f64,
    history: VecDeque<f32>,
    known: bool,
    raw: Vec<u8>,
}

/// One trouble code: which list it is in, the code, and its description.
struct CodeRow {
    kind: &'static str,
    code: String,
    desc: String,
}

/// Shared live state, written by the poller and read by the UI.
#[derive(Default)]
struct Live {
    status: String,
    /// The ECU's identity (mode 09), shown once read.
    info: String,
    error: bool,
    rows: Vec<Row>,
    dtcs: Vec<CodeRow>,
    /// The freeze frame: the code it was captured for, and the frozen PID values.
    freeze_dtc: String,
    freeze: Vec<(String, String)>,
    /// I/M readiness monitors.
    readiness: patina_obd::Readiness,
    /// Manufacturer-enhanced parameters, as the vendor provider reports them.
    enhanced: Vec<patina_obd::vendor::EnhancedReading>,
    /// Result of the last clear or session request, shown briefly.
    note: String,
}

#[derive(PartialEq, Clone, Copy)]
enum View {
    Data,
    Codes,
    Monitors,
    Enhanced,
    Activity,
}

/// Where to log, shared with the poller. `None` means not logging.
type LogSink = Arc<Mutex<Option<ScanLog>>>;

/// A log being recorded: an MDF 4 file with a signal group per PID, each value written at the
/// moment it was read.
struct ScanLog {
    writer: patina_log::Writer<BufWriter<File>>,
    start: Instant,
    /// The PIDs, in the order of the log's groups.
    pids: Vec<u8>,
}

impl ScanLog {
    fn record(&mut self, pid: u8, value: f64) {
        if let Some(g) = self.pids.iter().position(|&p| p == pid) {
            let _ = self.writer.record(g, self.start.elapsed().as_secs_f64(), &[value]);
        }
    }
}

impl Drop for ScanLog {
    /// Logging stops by dropping the log: write what is held in memory.
    fn drop(&mut self) {
        let _ = self.writer.flush();
    }
}

/// The module the tab reads, shared with the poller. `None`: broadcast, read from the first
/// module, 7E8 or 18DAF110 (until
/// the modules on the bus are known; then the first is chosen).
type Selected = Arc<Mutex<Option<Module>>>;

#[derive(PartialEq, Clone, Copy)]
enum Source {
    Sim,
    Slcan,
    Uri,
}

/// What the person asked for that changes the vehicle's state; carried out by the poller so
/// the UI never waits for the bus.
#[derive(Clone, Copy)]
enum Request {
    Clear,
    OpenEnhanced,
    CloseEnhanced,
}

/// A running poller and the connection (generation) it follows.
struct Poller {
    generation: u64,
    stop: Arc<AtomicBool>,
    handle: JoinHandle<()>,
}

pub struct ScanTab {
    id: u64,
    engine: Arc<Engine>,
    /// This window's session client: what the engine records our actions under.
    me: ClientId,
    source: Source,
    rom_path: String,
    port: String,
    bitrate: String,
    uri_text: String,
    live: Arc<Mutex<Live>>,
    requests: Arc<Mutex<Vec<Request>>>,
    module: Selected,
    poller: Option<Poller>,
    /// A connect in progress (opening an adapter can take a moment).
    connecting: Option<JoinHandle<()>>,
    log: LogSink,
    view: View,
}

impl ScanTab {
    pub fn new(engine: Arc<Engine>, me: ClientId) -> Self {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        ScanTab {
            id: COUNTER.fetch_add(1, Ordering::Relaxed),
            engine,
            me,
            source: Source::Sim,
            rom_path: String::new(),
            port: "COM5".into(),
            bitrate: "500k".into(),
            uri_text: String::new(),
            live: Arc::new(Mutex::new(Live::default())),
            requests: Arc::new(Mutex::new(Vec::new())),
            module: Arc::new(Mutex::new(None)),
            poller: None,
            connecting: None,
            log: Arc::new(Mutex::new(None)),
            view: View::Data,
        }
    }

    pub fn tab_id(&self) -> u64 {
        self.id
    }

    /// Whether the engine holds a connection to a vehicle (whoever opened it).
    pub fn connected(&self) -> bool {
        self.engine.diagnostics().status().connected
    }

    fn uri(&self) -> String {
        match self.source {
            Source::Sim => format!("sim:{}?mode=normal", self.rom_path),
            Source::Slcan => format!("slcan:{}?bitrate={}&mode=normal", self.port, self.bitrate),
            Source::Uri => self.uri_text.trim().to_string(),
        }
    }

    /// Connect the engine to the vehicle, off the UI thread.
    fn connect(&mut self) {
        if self.connecting.as_ref().is_some_and(|h| !h.is_finished()) {
            return;
        }
        *self.live.lock().unwrap() = Live { status: "connecting…".into(), ..Live::default() };
        let (engine, me, uri, live) = (self.engine.clone(), self.me, self.uri(), self.live.clone());
        self.connecting = Some(thread::spawn(move || {
            if let Err(e) = engine.diagnostics().connect(me, &uri) {
                let mut l = live.lock().unwrap();
                l.status = e;
                l.error = true;
            }
        }));
    }

    /// Take the engine's adapter off the bus (for every client: the connection is shared).
    fn disconnect(&mut self) {
        self.stop_poller();
        *self.log.lock().unwrap() = None;
        if self.connected() {
            let _ = self.engine.diagnostics().disconnect(self.me);
        }
        let mut live = self.live.lock().unwrap();
        if !live.error {
            live.status = "disconnected".into();
        }
    }

    fn stop_poller(&mut self) {
        if let Some(p) = self.poller.take() {
            p.stop.store(true, Ordering::Relaxed);
            let _ = p.handle.join();
        }
    }

    /// Follow the engine's connection: start a poller for a new one (ours or an AI's), stop it
    /// when the connection ends.
    fn follow(&mut self) {
        let st = self.engine.diagnostics().status();
        let current = self.poller.as_ref().map(|p| p.generation);
        let finished = self.poller.as_ref().is_some_and(|p| p.handle.is_finished());
        if !st.connected || current != Some(st.generation) || finished {
            self.stop_poller();
        }
        if st.connected && self.poller.is_none() && current != Some(st.generation) {
            {
                let mut l = self.live.lock().unwrap();
                *l = Live { status: "connected — discovering supported PIDs…".into(), ..Live::default() };
            }
            *self.module.lock().unwrap() = None;
            let stop = Arc::new(AtomicBool::new(false));
            let link = Link {
                engine: self.engine.clone(),
                me: self.me,
                generation: st.generation,
                live: self.live.clone(),
                stop: stop.clone(),
                requests: self.requests.clone(),
                module: self.module.clone(),
                log: self.log.clone(),
            };
            let generation = st.generation;
            let handle = thread::spawn(move || poll(link));
            self.poller = Some(Poller { generation, stop, handle });
        }
    }

    fn ask(&self, r: Request) {
        self.requests.lock().unwrap().push(r);
    }

    pub fn ui(&mut self, ui: &mut Ui, pal: &Palette) {
        self.follow();
        ui.add_space(6.0);
        self.controls(ui, pal);
        ui.separator();
        match self.view {
            View::Data => self.stream(ui, pal),
            View::Codes => self.codes(ui, pal),
            View::Monitors => self.monitors(ui, pal),
            View::Enhanced => self.enhanced(ui, pal),
            View::Activity => self.activity(ui, pal),
        }
        // Keep repainting while connected, and slowly otherwise, so a connection an AI opens
        // shows up.
        let every = if self.connected() { 100 } else { 500 };
        ui.ctx().request_repaint_after(Duration::from_millis(every));
    }

    fn controls(&mut self, ui: &mut Ui, pal: &Palette) {
        let st = self.engine.diagnostics().status();
        let running = st.connected;
        let busy = self.connecting.as_ref().is_some_and(|h| !h.is_finished());
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!running, |ui| {
                ui.selectable_value(&mut self.source, Source::Sim, "Virtual vehicle");
                ui.selectable_value(&mut self.source, Source::Slcan, "CANable (SLCAN)");
                ui.selectable_value(&mut self.source, Source::Uri, "Channel URI");
            });
            ui.separator();
            if running {
                ui.label(RichText::new(&st.channel).monospace().color(pal.text));
            } else {
                match self.source {
                    Source::Sim => {
                        ui.label("ROM:");
                        ui.add(egui::TextEdit::singleline(&mut self.rom_path).desired_width(260.0).hint_text("path to controller image"));
                        if ui.button("Browse…").clicked() {
                            if let Some(p) = rfd::FileDialog::new().set_title("Open controller image").pick_file() {
                                self.rom_path = p.display().to_string();
                            }
                        }
                    }
                    Source::Slcan => {
                        ui.label("Port:");
                        ui.add(egui::TextEdit::singleline(&mut self.port).desired_width(120.0));
                        ui.label("Bitrate:");
                        ui.add(egui::TextEdit::singleline(&mut self.bitrate).desired_width(60.0));
                    }
                    Source::Uri => {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.uri_text)
                                .desired_width(320.0)
                                .hint_text("e.g. tcp:127.0.0.1:35000?mode=normal (CAN) or vpw:127.0.0.1:35000?mode=normal (J1850)"),
                        );
                    }
                }
            }
            ui.separator();
            if !running {
                let can = !busy
                    && match self.source {
                        Source::Sim => !self.rom_path.is_empty(),
                        Source::Slcan => true,
                        Source::Uri => !self.uri_text.trim().is_empty(),
                    };
                if ui.add_enabled(can, egui::Button::new("Connect")).on_hover_text("Requests transmit on the bus (mode=normal)").clicked() {
                    self.connect();
                }
            } else if ui.button("Disconnect").on_hover_text("Takes the adapter off the bus, for AI clients too").clicked() {
                self.disconnect();
            }
        });
        let (status, error, info) = {
            let live = self.live.lock().unwrap();
            (live.status.clone(), live.error, live.info.clone())
        };
        ui.horizontal(|ui| {
            let color = if error { pal.error } else { pal.text_weak };
            ui.label(RichText::new(status).color(color));
            if running {
                if let Some(by) = st.connected_by.filter(|&b| b != self.me.0) {
                    let who = self.engine.session().state().clients.get(&ClientId(by)).map_or_else(|| format!("client {by}"), |c| c.label.clone());
                    ui.label(RichText::new(format!("· connected by {who}")).color(pal.text_weak));
                }
                if st.enhanced_open {
                    ui.label(
                        RichText::new(format!(
                            "· {} session open on {}",
                            st.vendor.clone().unwrap_or_default(),
                            st.enhanced_module.clone().unwrap_or_default()
                        ))
                        .color(pal.accent),
                    );
                }
                if st.modules.len() > 1 {
                    let mut sel = *self.module.lock().unwrap();
                    let label = |m: Option<Module>| {
                        st.modules
                            .iter()
                            .find(|i| i.module == m)
                            .map_or_else(|| m.map_or(format!("{} (broadcast)", st.first_module()), |m| m.to_string()), |i| format!("{} {}", i.id, i.name))
                    };
                    egui::ComboBox::from_id_salt(("scan-module", self.id)).selected_text(label(sel)).show_ui(ui, |ui| {
                        for i in &st.modules {
                            ui.selectable_value(&mut sel, i.module, format!("{} {}", i.id, i.name));
                        }
                    });
                    *self.module.lock().unwrap() = sel;
                }
            }
            if !info.is_empty() {
                ui.label(RichText::new("  ·  ").color(pal.text_weak));
                ui.label(RichText::new(info).color(pal.accent));
            }
        });
        // The views on a row of their own: the status row grows with the module picker, the
        // vendor session and the module's identity, and must not push them off the tab.
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.view, View::Data, "Live data");
            ui.selectable_value(&mut self.view, View::Codes, "Trouble codes");
            ui.selectable_value(&mut self.view, View::Monitors, "Monitors");
            ui.selectable_value(&mut self.view, View::Enhanced, "Enhanced");
            ui.selectable_value(&mut self.view, View::Activity, "Activity");
            if running {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let logging = self.log.lock().unwrap().is_some();
                    if logging {
                        if ui.button("Stop logging").clicked() {
                            *self.log.lock().unwrap() = None;
                        }
                    } else if ui.button("Log…").clicked() {
                        self.start_log();
                    }
                });
            }
        });
    }

    fn start_log(&mut self) {
        let Some(path) = rfd::FileDialog::new().set_title("Log data to").set_file_name("scan-log.mf4").add_filter("MDF 4 log", &["mf4"]).save_file() else {
            return;
        };
        // A group per PID the catalog decodes, its signal in the PID's quantity where it has one.
        let (pids, groups): (Vec<u8>, Vec<patina_log::Group>) = {
            let live = self.live.lock().unwrap();
            live.rows
                .iter()
                .filter(|r| r.known)
                .map(|r| {
                    let signal = match patina_obd::pid::quantity(r.pid) {
                        Some(q) => patina_log::Signal::of(&r.name, q),
                        None => patina_log::Signal::in_unit(&r.name, &r.unit),
                    };
                    (r.pid, patina_log::Group { name: r.name.clone(), signals: vec![signal] })
                })
                .unzip()
        };
        let layout = patina_log::Layout { can: false, groups };
        let opened = File::create(&path).and_then(|f| patina_log::Writer::new(BufWriter::new(f), std::time::SystemTime::now(), &layout));
        match opened {
            Ok(writer) => *self.log.lock().unwrap() = Some(ScanLog { writer, start: Instant::now(), pids }),
            Err(e) => {
                let mut live = self.live.lock().unwrap();
                live.status = format!("cannot open log: {e}");
                live.error = true;
            }
        }
    }

    /// Add what the vehicle reads now to `into`, by quantity, for the PIDs that measure one
    /// (`patina_obd::pid::quantity`). Nothing when no poller is streaming.
    pub fn readings(&self, into: &mut crate::model::Readings) {
        if self.poller.as_ref().is_none_or(|p| p.handle.is_finished()) {
            return;
        }
        let live = self.live.lock().unwrap();
        for row in live.rows.iter().filter(|r| r.value.is_finite()) {
            if let Some(q) = patina_obd::pid::quantity(row.pid) {
                into.insert(q.name(), row.value);
            }
        }
    }

    /// The decoded PIDs as tiles, large enough to read from the driver's seat; PIDs the
    /// catalog cannot decode below them, raw.
    fn stream(&mut self, ui: &mut Ui, pal: &Palette) {
        let live = self.live.lock().unwrap();
        if live.rows.is_empty() {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(if self.connected() { "waiting for data…" } else { "Not connected" }).color(pal.text_weak));
            });
            return;
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(4.0);
            let gap = 8.0;
            let cols = ((ui.available_width() + gap) / (200.0 + gap)).floor().max(1.0);
            let w = ((ui.available_width() - gap * (cols - 1.0)) / cols).floor();
            let known: Vec<&Row> = live.rows.iter().filter(|r| r.known).collect();
            for chunk in known.chunks(cols as usize) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for row in chunk {
                        let tile = gauge::Tile {
                            label: &row.name,
                            unit: &row.unit,
                            // Whole numbers (counts, states) without decimals.
                            value: gauge::value_text(
                                row.value,
                                gauge::decimals_for(row.value).min(crate::model::decimals(row.history.iter().map(|&v| f64::from(v)), 2)),
                            ),
                            ink: pal.text,
                            history: Some(&row.history),
                        };
                        gauge::tile(ui, vec2(w, 84.0), pal, &tile).on_hover_text(format!("PID {:02X}", row.pid));
                    }
                });
                ui.add_space(gap - ui.spacing().item_spacing.y);
            }
            let raw: Vec<&Row> = live.rows.iter().filter(|r| !r.known).collect();
            if !raw.is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new("NOT DECODED").font(crate::theme::strong(11.0)).color(pal.text_weak));
                egui::Grid::new(("scan-raw", self.id)).num_columns(2).spacing([16.0, 3.0]).show(ui, |ui| {
                    for row in raw {
                        ui.label(RichText::new(&row.name).color(pal.text_weak));
                        ui.label(RichText::new(format!("{:02X?}", row.raw)).monospace().color(pal.text_weak));
                        ui.end_row();
                    }
                });
            }
        });
    }

    fn codes(&mut self, ui: &mut Ui, pal: &Palette) {
        let (dtcs, note, freeze_dtc, freeze) = {
            let l = self.live.lock().unwrap();
            let rows: Vec<(&'static str, String, String)> = l.dtcs.iter().map(|c| (c.kind, c.code.clone(), c.desc.clone())).collect();
            (rows, l.note.clone(), l.freeze_dtc.clone(), l.freeze.clone())
        };
        let connected = self.connected();
        ui.horizontal(|ui| {
            if ui
                .add_enabled(connected, egui::Button::new("Clear codes"))
                .on_hover_text(
                    "Erase this module's stored and pending codes, its freeze frame and its readiness monitors (mode 04, to this module only). Not undoable.",
                )
                .clicked()
            {
                self.ask(Request::Clear);
            }
            if !note.is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new(note).color(pal.text_weak));
            }
        });
        ui.add_space(8.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if dtcs.is_empty() {
                ui.label(RichText::new("No trouble codes reported.").color(pal.text_weak));
            }
            for (kind, code, desc) in &dtcs {
                ui.horizontal(|ui| {
                    ui.set_height(22.0);
                    ui.allocate_ui(vec2(80.0, 20.0), |ui| {
                        ui.label(RichText::new(*kind).color(pal.text_weak).small());
                    });
                    ui.allocate_ui(vec2(70.0, 20.0), |ui| {
                        ui.label(RichText::new(code).color(pal.accent).monospace().strong());
                    });
                    ui.label(RichText::new(if desc.is_empty() { "—" } else { desc }).color(pal.text));
                });
            }
            // The freeze frame: the PID snapshot captured when a code set.
            if !freeze.is_empty() {
                ui.add_space(12.0);
                ui.separator();
                ui.add_space(4.0);
                let for_code = if freeze_dtc.is_empty() { "—".to_string() } else { freeze_dtc };
                ui.label(RichText::new(format!("Freeze frame  ·  captured for {for_code}")).strong().color(pal.text));
                ui.add_space(6.0);
                egui::Grid::new("freeze-frame").num_columns(4).spacing([28.0, 3.0]).show(ui, |ui| {
                    for pair in freeze.chunks(2) {
                        for (name, val) in pair {
                            ui.label(RichText::new(name).color(pal.text_weak));
                            ui.label(RichText::new(val).color(pal.accent).monospace());
                        }
                        ui.end_row();
                    }
                });
            }
        });
    }

    fn monitors(&mut self, ui: &mut Ui, pal: &Palette) {
        let r = self.live.lock().unwrap().readiness.clone();
        ui.horizontal(|ui| {
            let (mil_txt, mil_col) = if r.mil { ("ON", pal.error) } else { ("off", pal.text_weak) };
            ui.label(RichText::new("MIL").color(pal.text_weak));
            ui.label(RichText::new(mil_txt).color(mil_col).strong());
            ui.add_space(16.0);
            ui.label(RichText::new(format!("{} confirmed code{}", r.dtc_count, if r.dtc_count == 1 { "" } else { "s" })).color(pal.text_weak));
        });
        ui.add_space(8.0);
        if r.monitors.is_empty() {
            ui.label(RichText::new("No monitor data.").color(pal.text_weak));
            return;
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for m in &r.monitors {
                ui.horizontal(|ui| {
                    ui.set_height(22.0);
                    ui.allocate_ui(vec2(200.0, 20.0), |ui| {
                        let col = if m.supported { pal.text } else { pal.text_weak };
                        ui.label(RichText::new(m.name).color(col));
                    });
                    let (txt, col) = if !m.supported {
                        ("not supported", pal.text_weak)
                    } else if m.complete {
                        ("Ready", pal.accent)
                    } else {
                        ("Not ready", pal.error)
                    };
                    ui.label(RichText::new(txt).color(col).strong());
                });
            }
        });
    }

    fn enhanced(&mut self, ui: &mut Ui, pal: &Palette) {
        let st = self.engine.diagnostics().status();
        let vendors = self.engine.diagnostics().vendors();
        let rows = self.live.lock().unwrap().enhanced.clone();
        ui.horizontal(|ui| {
            if st.enhanced_open {
                ui.label(
                    RichText::new(format!(
                        "{} enhanced parameters from module {} — identified ones are named and scaled; the rest are shown raw as naming is worked out.",
                        st.vendor.clone().unwrap_or_default(),
                        st.enhanced_module.clone().unwrap_or_default()
                    ))
                        .color(pal.text_weak),
                );
                if ui.button("Close session").on_hover_text("Stop holding it; the ECU returns to its default session when it times out").clicked() {
                    self.ask(Request::CloseEnhanced);
                }
            } else {
                ui.label(
                    RichText::new(if vendors.is_empty() {
                        "No vendor enhanced-diagnostics provider is built in — only standard OBD-II is available.".to_string()
                    } else {
                        format!("Enhanced data needs the manufacturer's diagnostic session ({}). Opening it moves the controller out of its default session; on some ECUs standard PIDs pause while it is held.", vendors.join(", "))
                    })
                    .color(pal.text_weak),
                );
                if ui
                    .add_enabled(st.connected && !vendors.is_empty(), egui::Button::new("Open enhanced session"))
                    .on_hover_text("On the module shown (the first, 7E8 or 18DAF110, if none is chosen) only; the others stay in their default session")
                    .clicked()
                {
                    self.ask(Request::OpenEnhanced);
                }
            }
        });
        ui.add_space(8.0);
        if !st.enhanced_open {
            return;
        }
        if rows.is_empty() {
            ui.label(RichText::new("reading enhanced data…").color(pal.text_weak));
            return;
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            egui::Grid::new("enhanced").num_columns(2).spacing([48.0, 3.0]).show(ui, |ui| {
                for (i, r) in rows.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&r.id).color(pal.text_weak).monospace());
                        ui.label(RichText::new(r.name.unwrap_or("")).color(pal.text));
                    });
                    let shown = match r.value {
                        Some(v) => format!("{v:.2} {}", r.unit),
                        None => patina_core::hex::spaced(&r.raw),
                    };
                    ui.label(RichText::new(shown).color(pal.accent).monospace());
                    if i % 2 == 1 {
                        ui.end_row();
                    }
                }
            });
        });
    }

    /// What was done on the vehicle, by whom: the diagnostic events in the session log.
    fn activity(&mut self, ui: &mut Ui, pal: &Palette) {
        let rows: Vec<(u64, String, &'static str, String, String, bool)> = {
            let s = self.engine.session();
            let clients = &s.state().clients;
            let mut v: Vec<_> = s
                .events()
                .iter()
                .rev()
                .filter_map(|e| match &e.kind {
                    EventKind::Diagnostic { action, channel, detail, ok } => {
                        let who = if e.client == self.me {
                            "You".to_string()
                        } else if e.client == ClientId::ENGINE {
                            "Patina".to_string()
                        } else {
                            clients.get(&e.client).map_or_else(|| format!("client {}", e.client.0), |c| c.label.clone())
                        };
                        Some((e.at_ms, who, action.describe(), channel.clone(), detail.clone(), *ok))
                    }
                    _ => None,
                })
                .take(200)
                .collect();
            v.reverse();
            v
        };
        if rows.is_empty() {
            ui.label(RichText::new("Nothing done on a vehicle yet. Connecting, the enhanced session and clearing codes are listed here, by whoever did them (you or an AI client).").color(pal.text_weak));
            return;
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
            egui::Grid::new("diag-activity").num_columns(4).spacing([16.0, 3.0]).show(ui, |ui| {
                for (at, who, what, channel, detail, ok) in &rows {
                    ui.label(RichText::new(super::clock(*at)).color(pal.text_weak).monospace());
                    ui.label(RichText::new(who).color(pal.text));
                    ui.label(RichText::new(*what).color(if *ok { pal.accent } else { pal.error }).strong());
                    ui.label(RichText::new(format!("{detail}  ·  {channel}")).color(pal.text_weak));
                    ui.end_row();
                }
            });
        });
    }
}

impl Drop for ScanTab {
    /// Closing the tab stops its polling. A connection this window opened is closed with it;
    /// one an AI client opened stays (it is the AI's to close).
    fn drop(&mut self) {
        self.stop_poller();
        if self.engine.diagnostics().status().connected_by == Some(self.me.0) {
            let _ = self.engine.diagnostics().disconnect(self.me);
        }
    }
}
