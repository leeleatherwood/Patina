//! The window: the driver's seat (key, starter, pedal, the conditions the engine sees), the
//! simulator's inside view (engine, cylinders, output pins, CAN traffic, named RAM values) and
//! the wire. What Patina sees of the car comes only through the wire.

use std::{path::PathBuf, process::ExitCode, sync::Arc, time::Duration};

use eframe::egui::{self, Color32, RichText, Ui};
use patina_defs::Library;
use patina_re::{plant::engine::Controls, rig};
use patina_sim::Range;
use patina_vendor::Vendor;
use patina_virtual::{
    Car, GearboxView, Power, Snapshot,
    vehicle::{BusView, NodeView},
};

use crate::{
    Args, LoadOptions, load,
    wire::{Wire, WireView},
};

const OK: Color32 = Color32::from_rgb(110, 200, 120);
const WARN: Color32 = Color32::from_rgb(230, 180, 80);
const BAD: Color32 = Color32::from_rgb(230, 100, 90);

/// Open an image: the one named, or one the user picks.
fn pick_image() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Open a controller image")
        .add_filter("Controller image", &["bin", "rom", "img", "hex"])
        .add_filter("All files", &["*"])
        .pick_file()
}

pub fn run(lib: Library, vendors: &'static [&'static dyn Vendor], args: Args, bench: crate::mcp::Shared) -> ExitCode {
    let Some(path) = args.image.clone().or_else(pick_image) else {
        return ExitCode::SUCCESS;
    };
    let mut app = App {
        lib,
        vendors,
        wire_uri: args.wire.clone().unwrap_or_default(),
        wire_given: args.wire.is_some(),
        state_root: args.state_root.clone(),
        state: args.state.clone(),
        vehicle: args.vehicle.clone(),
        gear_report: args.gear_report,
        auto_start: args.start,
        controls: Controls::warm(),
        stage: Stage::Empty,
        starter_held: false,
        bench,
        captured: None,
        logging: None,
        logged: None,
    };
    app.open(path, args.rig.as_deref());
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Patina Bench — virtual car")
            .with_inner_size([1360.0, 880.0])
            .with_min_inner_size([900.0, 560.0]),
        ..Default::default()
    };
    match eframe::run_native("Patina Bench", options, Box::new(move |_cc| Ok(Box::new(app)))) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

enum Stage {
    Empty,
    /// No definition identifies the image: the user picks the rig.
    Pick {
        path: PathBuf,
        error: String,
        choice: String,
    },
    Running(Box<Running>),
}

struct Running {
    path: PathBuf,
    // The wire goes first: it holds the car too, and the car saves its state when the last
    // holder lets go.
    wire: Option<Wire>,
    wire_error: Option<String>,
    car: Arc<Car>,
    state_dir: Option<PathBuf>,
}

struct App {
    lib: Library,
    /// The program's vendor crates: the behaviours of the vehicle's other controllers.
    vendors: &'static [&'static dyn Vendor],
    wire_uri: String,
    /// The wire was named on the command line (else each car gets its network's default).
    wire_given: bool,
    /// The state folder of the project worked in (`patina_defs::place`).
    state_root: PathBuf,
    state: Option<String>,
    vehicle: Option<String>,
    gear_report: Option<patina_core::GearReport>,
    auto_start: bool,
    controls: Controls,
    stage: Stage,
    starter_held: bool,
    /// The car the bench's MCP endpoint reaches.
    bench: crate::mcp::Shared,
    /// The last capture's result, shown under the button.
    captured: Option<String>,
    /// The log the car is writing, if any, and what happened to the last one.
    logging: Option<PathBuf>,
    logged: Option<String>,
}

impl App {
    fn open(&mut self, path: PathBuf, rig: Option<&str>) {
        if let Ok(mut b) = self.bench.lock() {
            *b = None;
        }
        self.captured = None;
        self.stage = Stage::Empty; // stops the car that was running (and saves its state)
        let options = LoadOptions {
            vendors: self.vendors,
            state_root: &self.state_root,
            rig,
            state: self.state.as_deref(),
            vehicle: self.vehicle.as_deref(),
            gear_report: self.gear_report,
        };
        match load(&self.lib, &path, &options) {
            Ok(mut l) => {
                l.spec.auto_start = self.auto_start;
                l.spec.controls = self.controls;
                let state_dir = l.spec.state_dir.clone();
                let car = Arc::new(Car::start(l.spec));
                if !self.wire_given {
                    self.wire_uri = crate::wire::default_uri(car.network()).to_string();
                }
                let (wire, wire_error) = match Wire::open(&self.wire_uri, car.clone()) {
                    Ok(w) => (Some(w), None),
                    Err(e) => (None, Some(e)),
                };
                if let Ok(mut b) = self.bench.lock() {
                    *b = Some(crate::mcp::OnBench {
                        car: car.clone(),
                        image: l.path.clone(),
                        wire: self.wire_uri.clone(),
                        captures: crate::captures_dir(&self.state_root),
                    });
                }
                self.stage = Stage::Running(Box::new(Running { path: l.path, wire, wire_error, car, state_dir }));
            }
            Err(error) => {
                let choice = rig::rigs(&self.lib).first().map(|r| r.0.clone()).unwrap_or_default();
                self.stage = Stage::Pick { path, error, choice };
            }
        }
    }

    fn reopen_wire(&mut self) {
        if let Stage::Running(r) = &mut self.stage {
            r.wire = None;
            match Wire::open(&self.wire_uri, r.car.clone()) {
                Ok(w) => (r.wire, r.wire_error) = (Some(w), None),
                Err(e) => r.wire_error = Some(e),
            }
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        ui.ctx().request_repaint_after(Duration::from_millis(100));
        let mut open_other = false;
        let mut pick: Option<(PathBuf, String)> = None;
        let mut reconnect = false;

        // The top bar: which image, on which rig.
        egui::Panel::top("top").show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.button("Open image…").clicked() {
                    open_other = true;
                }
                match &self.stage {
                    Stage::Running(r) => {
                        let rig = r.car.rig();
                        ui.label(RichText::new(r.path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned())).strong());
                        ui.label(format!(
                            "· {} · software {} · engine {} · {}",
                            rig.controller_name,
                            rig.software.as_deref().unwrap_or("not identified"),
                            rig.engine_id.as_deref().unwrap_or("none"),
                            rig.cpu
                        ));
                        if let Some(v) = &r.car.snapshot().vehicle {
                            ui.label(RichText::new(format!("· in {v}")).strong());
                        }
                    }
                    Stage::Pick { path, .. } => {
                        ui.label(path.display().to_string());
                    }
                    Stage::Empty => {}
                }
            });
        });

        match &mut self.stage {
            Stage::Empty => {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.label("Open a controller image to start.");
                });
            }
            Stage::Pick { path, error, choice } => {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.heading("Which rig does this image run on?");
                    ui.label(RichText::new(error.as_str()).color(WARN));
                    ui.add_space(8.0);
                    for (id, name) in rig::rigs(&self.lib) {
                        ui.radio_value(choice, id.clone(), format!("{name} ({id})"));
                    }
                    ui.add_space(8.0);
                    ui.label("Without software data (RAM holds, named values) the firmware may not run the engine.");
                    if ui.add_enabled(!choice.is_empty(), egui::Button::new("Run on this rig")).clicked() {
                        pick = Some((path.clone(), choice.clone()));
                    }
                });
            }
            Stage::Running(r) => {
                let snap = r.car.snapshot();
                // The car's controls as last set, by the window or over the bench's MCP.
                self.controls = r.car.controls();
                let wire = r.wire.as_ref().map(Wire::view);
                // The driver's seat: one section per module on the bench, each with what
                // adjusts it.
                egui::Panel::left("modules").resizable(true).default_size(320.0).show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        module(ui, &format!("ECM · {}", r.car.rig().controller_name), "the image, on its rig", |ui| {
                            ecm(ui, &r.car, &snap, &mut self.controls, &mut self.starter_held);
                        });
                        if let Some(g) = &snap.gearbox {
                            gearbox(ui, &r.car, &snap, g);
                        }
                        for b in &snap.buses {
                            for n in &b.nodes {
                                node(ui, &r.car, &snap, b, n);
                            }
                        }
                    });
                });
                // The wire.
                egui::Panel::right("wire").resizable(true).default_size(320.0).show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        reconnect = wire_panel(ui, &mut self.wire_uri, wire.as_ref(), r.wire_error.as_deref(), &snap);
                        ui.separator();
                        ui.label(RichText::new("ECU STATE").small().strong());
                        match &r.state_dir {
                            Some(d) => ui.label(RichText::new(d.display().to_string()).small()),
                            None => ui.label(RichText::new("kept in memory only").small()),
                        };
                        if ui.button("Save the car's state now").on_hover_text("Write the controller's EEPROM and RAM, its registers, the inside view and the last five minutes of the flight recorder to captures/ in the project's .patina folder (the car runs on). Do this first when something looks wrong: closing the car loses it.").clicked() {
                            let stem = r.path.file_stem().map_or("car".into(), |s| s.to_string_lossy().into_owned());
                            let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
                            let dir = crate::captures_dir(&self.state_root).join(format!("{stem}-{secs}"));
                            self.captured = Some(match r.car.capture(&dir, "saved from the bench window") {
                                Ok(_) => format!("saved to {}", dir.display()),
                                Err(e) => format!("not saved: {e}"),
                            });
                        }
                        if let Some(c) = &self.captured {
                            ui.label(RichText::new(c.as_str()).small());
                        }
                        ui.add_space(4.0);
                        match &self.logging {
                            Some(file) => {
                                if ui.button("Stop recording").on_hover_text(file.display().to_string()).clicked() {
                                    self.logged = Some(match r.car.log_to(None) {
                                        Ok(()) => format!("log written to {}", file.display()),
                                        Err(e) => format!("log not finished: {e}"),
                                    });
                                    self.logging = None;
                                }
                            }
                            None => {
                                if ui.button("Record a log").on_hover_text("Write the car to an MDF 4 log (.mf4) in captures/ in the project's .patina folder until stopped: every frame on its buses, its values every 100 ms and the controller's named RAM. Open it in Patina with File › Open log….").clicked() {
                                    let stem = r.path.file_stem().map_or("car".into(), |s| s.to_string_lossy().into_owned());
                                    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
                                    let dir = crate::captures_dir(&self.state_root);
                                    let file = dir.join(format!("{stem}-{secs}.mf4"));
                                    match std::fs::create_dir_all(&dir).map_err(|e| e.to_string()).and_then(|()| r.car.log_to(Some(&file))) {
                                        Ok(()) => {
                                            self.logged = Some(format!("recording to {}", file.display()));
                                            self.logging = Some(file);
                                        }
                                        Err(e) => self.logged = Some(format!("not recording: {e}")),
                                    }
                                }
                            }
                        }
                        if let Some(l) = &self.logged {
                            ui.label(RichText::new(l.as_str()).small());
                        }
                        ui.add_space(4.0);
                        for e in snap.events.iter().rev() {
                            ui.label(RichText::new(e.as_str()).small().weak());
                        }
                    });
                });
                // The inside view.
                egui::CentralPanel::default().show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| inside(ui, &r.car, &snap));
                });
            }
        }

        if reconnect {
            self.reopen_wire();
        }
        if let Some((path, rig)) = pick {
            self.open(path, Some(&rig));
        }
        if open_other {
            if let Some(p) = pick_image() {
                self.open(p, None);
            }
        }
    }
}

/// A module's section of the left panel: its name, what it is, and its controls.
fn module(ui: &mut Ui, title: &str, what: &str, body: impl FnOnce(&mut Ui)) {
    ui.add_space(6.0);
    egui::Frame::group(ui.style()).inner_margin(8.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(title).heading().strong());
        ui.label(RichText::new(what).small().weak());
        body(ui);
    });
}

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(title).small().strong());
    ui.add_space(2.0);
}

/// The ECM's controls: the key, the starter, the pedal and the conditions the engine sees.
fn ecm(ui: &mut Ui, car: &Car, snap: &Snapshot, c: &mut Controls, starter_held: &mut bool) {
    section(ui, "KEY AND STARTER");
    let (text, color) = match &snap.power {
        Power::On => ("Key ON".to_string(), OK),
        Power::AfterRun => ("Key OFF · after-run (ECM still powered)".to_string(), WARN),
        Power::Off => ("Key OFF · ECM powered down".to_string(), Color32::GRAY),
        Power::Stopped(e) => (format!("CPU stopped: {e}"), BAD),
    };
    ui.label(RichText::new(text).color(color).strong());
    ui.horizontal(|ui| {
        let on = matches!(snap.power, Power::On);
        if ui.button(if on { "Turn key off" } else { "Turn key on" }).clicked() {
            car.key(!on);
        }
        if ui.add_enabled(on, egui::Button::new("Start engine")).on_hover_text("Crank until the engine runs (up to 4 s)").clicked() {
            car.start_engine();
        }
    });
    let held = ui.add_enabled(matches!(snap.power, Power::On), egui::Button::new("Crank (hold)")).is_pointer_button_down_on();
    if held != *starter_held {
        *starter_held = held;
        car.starter(held);
    }
    if snap.cranking {
        ui.label(RichText::new("cranking…").color(WARN));
    }

    let mut changed = false;
    section(ui, "PEDAL AND LOAD");
    let mut pedal = c.pedal * 100.0;
    changed |= ui.add(egui::Slider::new(&mut pedal, 0.0..=100.0).text("pedal %")).changed();
    c.pedal = pedal / 100.0;
    changed |=
        ui.add(egui::Slider::new(&mut c.load_nm, 0.0..=400.0).text("load N·m")).on_hover_text("Torque the crank turns against (a dyno, accessories)").changed();
    changed |= ui.add(egui::Slider::new(&mut c.steering_mpa, 0.0..=8.0).text("power steering MPa")).changed();

    section(ui, "CONDITIONS");
    changed |= ui.add(egui::Slider::new(&mut c.coolant_c, -30.0..=120.0).text("coolant °C")).changed();
    changed |= ui.add(egui::Slider::new(&mut c.intake_c, -30.0..=60.0).text("intake air °C")).changed();
    changed |= ui.add(egui::Slider::new(&mut c.fuel_c, -30.0..=60.0).text("fuel °C")).changed();
    changed |= ui
        .add(egui::Slider::new(&mut c.battery_rest_v, 8.0..=13.0).text("battery V"))
        .on_hover_text("The battery's own voltage, engine stopped; the starter pulls it down while cranking")
        .changed();
    changed |= ui
        .add(egui::Slider::new(&mut c.battery_v, 8.0..=16.0).text("charging V"))
        .on_hover_text("The supply with the engine running (the alternator's regulated voltage)")
        .changed();
    changed |= ui.add(egui::Slider::new(&mut c.battery_a, -20.0..=60.0).text("charging A")).changed();
    changed |= ui.add(egui::Slider::new(&mut c.baro_kpa, 60.0..=105.0).text("barometer kPa")).changed();
    let mut leak = c.evap_leak_mm2.unwrap_or(0.0);
    if ui
        .add(egui::Slider::new(&mut leak, 0.0..=20.0).text("EVAP leak mm²"))
        .on_hover_text("A hole in the fuel tank's vapour space: about 0.8 mm² is a 1 mm hole (a small leak), several mm² a loose cap")
        .changed()
    {
        c.evap_leak_mm2 = Some(leak);
        changed = true;
    }
    if ui.button("Defaults (warm)").clicked() {
        *c = Controls::warm();
        changed = true;
    }
    if changed {
        car.set_controls(*c);
    }
}

/// A node on one of the vehicle's buses (a behaviour transmission, replayed modules): its
/// state, its plug, and the selector and brake when they act on it.
fn node(ui: &mut Ui, car: &Car, snap: &Snapshot, bus: &BusView, n: &NodeView) {
    let what = match n.kind.as_str() {
        "behavior" => "a behaviour model (no image runs)",
        "replay" => "messages replayed with fixed data",
        k => k,
    };
    module(ui, &n.name, &format!("{what} · on bus '{}'", bus.name), |ui| {
        for l in &n.status {
            ui.label(RichText::new(l.as_str()).small());
        }
        ui.label(RichText::new(format!("sent {} · heard {}", n.sent, n.heard)).small().weak());
        let mut on = n.connected;
        if ui
            .checkbox(&mut on, "on the bus")
            .on_hover_text("Unplugged it keeps running but sends to nobody and hears nothing, as with its connector pulled")
            .changed()
        {
            car.connect(&n.name, on);
        }
        if !n.connected {
            ui.label(RichText::new("unplugged: the others time its messages out").color(WARN));
        }
        if n.drives {
            section(ui, "SELECTOR AND BRAKE");
            let mut d = snap.drive;
            let before = d;
            ui.horizontal(|ui| {
                for (r, name) in [(Range::Park, "P"), (Range::Reverse, "R"), (Range::Neutral, "N"), (Range::Drive, "D")] {
                    ui.selectable_value(&mut d.range, r, RichText::new(name).strong().size(18.0));
                }
            });
            let mut brake = d.brake * 100.0;
            ui.add(egui::Slider::new(&mut brake, 0.0..=100.0).text("brake %"));
            d.brake = brake / 100.0;
            if d != before {
                car.drive(d);
            }
        }
    });
}

/// A transmission the ECM shifts itself (its solenoids, converter clutch and range switch on
/// the board): the selector and brake, and what the firmware's outputs do to the gearbox.
fn gearbox(ui: &mut Ui, car: &Car, snap: &Snapshot, g: &GearboxView) {
    module(ui, &g.transmission, "shifted by the ECM's own outputs; no controller of its own", |ui| {
        section(ui, "SELECTOR AND BRAKE");
        ui.horizontal(|ui| {
            for l in &g.levers {
                if ui.selectable_label(*l == g.lever, RichText::new(l.as_str()).strong().size(18.0)).clicked() && *l != g.lever {
                    car.lever(l);
                }
            }
        });
        let mut d = snap.drive;
        let mut brake = d.brake * 100.0;
        if ui.add(egui::Slider::new(&mut brake, 0.0..=100.0).text("brake %")).changed() {
            d.brake = brake / 100.0;
            car.drive(d);
        }
        section(ui, "GEARBOX");
        let gear = if matches!(g.lever.as_str(), "P" | "N" | "R") { g.lever.clone() } else { format!("gear {}", g.gear) };
        ui.label(RichText::new(format!("{gear}{}", if g.shifting { " (shifting)" } else { "" })).strong());
        let sol: Vec<String> = g.solenoids.iter().map(|x| format!("{} {}", x.name, if x.on { "on" } else { "off" })).collect();
        ui.label(RichText::new(format!("solenoids {}", sol.join(" · "))).small());
        ui.label(RichText::new(format!("converter clutch {:.0} % duty · {:.0} N·m", g.converter_duty * 100.0, g.lockup_nm)).small());
        ui.label(RichText::new(format!("{:.1} km/h · output {:.0} rpm · turbine {:.0} rpm", g.speed_kmh, g.output_rpm, g.turbine_rpm)).small());
        if let Some(x) = g.shifts.last() {
            ui.label(RichText::new(format!("{} shifts; last {}-{} at {:.1} s", g.shifts.len(), x.from, x.to, x.t_s)).small().weak());
        }
    });
}

/// The simulator's inside view.
fn inside(ui: &mut Ui, car: &Car, s: &Snapshot) {
    let rig = car.rig();
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("{:.0} rpm", s.rpm)).size(30.0).strong());
        ui.add_space(16.0);
        ui.vertical(|ui| {
            ui.label(format!("throttle plate {:.1} %", s.plate * 100.0));
            match s.throttle_duty {
                Some(d) => ui.label(format!("ECM throttle motor drive {:+.0} % (net duty)", d * 100.0)),
                None => ui.label("throttle follows the pedal (no motor)"),
            };
            ui.label(format!("combustions {} · misfires {}", s.combustions, s.misfires));
            if let Some(e) = s.evap {
                ui.label(format!("EVAP {:.2} kPa · purge {:.0} % · vent {:.0} % open", e.tank_kpa, e.purge * 100.0, e.vent * 100.0))
                    .on_hover_text("the fuel tank's vapour space (absolute pressure) and its valves, as the ECM drives them");
            }
        });
        ui.add_space(16.0);
        ui.vertical(|ui| {
            let col = if s.capacity >= 1.1 {
                OK
            } else if s.capacity >= 1.0 {
                WARN
            } else {
                BAD
            };
            ui.label(format!("emulated {:.1} s · boot {}", s.ms / 1000.0, s.boots));
            if matches!(s.power, Power::On | Power::AfterRun) {
                ui.label(RichText::new(format!("real time ×{:.2} · headroom ×{:.2}", s.speed, s.capacity)).color(col))
                    .on_hover_text("headroom: emulated time over the time spent emulating it; above 1 the emulator keeps up with real time");
            } else {
                ui.label(RichText::new("not running").weak());
            }
            if s.lag_ms > 0.0 {
                ui.label(RichText::new(format!("fell behind: {:.0} ms dropped", s.lag_ms)).color(BAD));
            }
        });
    });
    if !rig.note.is_empty() {
        ui.label(RichText::new(rig.note.as_str()).small().color(WARN));
    }

    if let Some(v) = &s.vehicle {
        vehicle_view(ui, v, s);
    }

    section(ui, "CYLINDERS (from the firmware's output pins)");
    egui::Grid::new("cylinders").striped(true).num_columns(5).spacing([24.0, 2.0]).show(ui, |ui| {
        for h in ["cyl", "injection ms", "spark advance °", "dwell ms", "lambda"] {
            ui.label(RichText::new(h).weak());
        }
        ui.end_row();
        let f = |x: Option<f64>, d: usize| x.map_or("—".to_string(), |v| format!("{v:.d$}"));
        for (k, c) in s.cylinders.iter().enumerate() {
            ui.label(format!("{}", k + 1));
            ui.monospace(f(c.injection_ms, 2));
            ui.monospace(f(c.advance_deg, 1));
            ui.monospace(f(c.dwell_ms, 2));
            ui.monospace(f(c.lambda, 2));
            ui.end_row();
        }
    });

    if !s.ram.is_empty() {
        section(ui, "RAM (named by the definition)");
        egui::Grid::new("ram").striped(true).num_columns(3).spacing([24.0, 2.0]).show(ui, |ui| {
            for r in &s.ram {
                ui.label(r.name.as_str());
                ui.monospace(r.value.map_or("—".into(), |v| if v.fract() == 0.0 { format!("{v:.0}") } else { format!("{v:.2}") }));
                ui.label(RichText::new(r.unit.as_str()).weak());
                ui.end_row();
            }
        });
    }

    section(ui, "OUTPUT PINS");
    egui::Grid::new("pins").striped(true).num_columns(5).spacing([24.0, 2.0]).show(ui, |ui| {
        for h in ["pin", "level", "changes", "last high ms", "last low ms"] {
            ui.label(RichText::new(h).weak());
        }
        ui.end_row();
        for (pin, p) in &s.pins {
            ui.monospace(pin.as_str());
            ui.label(if p.high { RichText::new("high").color(OK) } else { RichText::new("low").weak() });
            ui.monospace(p.changes.to_string());
            ui.monospace(p.last_high_ms.map_or("—".into(), |x| format!("{x:.2}")));
            ui.monospace(p.last_low_ms.map_or("—".into(), |x| format!("{x:.2}")));
            ui.end_row();
        }
    });

    section(ui, "CAN (every controller; the diagnostic one is on the wire)");
    egui::Grid::new("can").striped(true).num_columns(6).spacing([20.0, 2.0]).show(ui, |ui| {
        for h in ["", "bus", "id", "count", "period ms", "last"] {
            ui.label(RichText::new(h).weak());
        }
        ui.end_row();
        let rows = s.can_sent.iter().map(|(k, v)| ("out", k, v)).chain(s.can_received.iter().map(|(k, v)| ("in", k, v)));
        for (dir, (bus, id), st) in rows {
            ui.label(if dir == "out" { RichText::new("→ sent").color(OK) } else { RichText::new("← received").color(WARN) });
            let wire = if *bus == rig.diagnostic_can { " (wire)" } else { "" };
            ui.label(format!("HCAN{bus}{wire}"));
            ui.monospace(format!("{id:03X}"));
            ui.monospace(st.count.to_string());
            ui.monospace(if st.count > 1 { format!("{:.1}", st.period_ms) } else { "—".into() });
            ui.monospace(patina_core::hex::spaced(&st.last));
            ui.end_row();
        }
    });
}

/// The vehicle's buses: who is on each, what each sends.
fn vehicle_view(ui: &mut Ui, name: &str, s: &Snapshot) {
    for b in &s.buses {
        section(ui, &format!("{} · BUS '{}'", name.to_uppercase(), b.name));
        let wire = if b.wire { " · the diagnostic connector (the wire)" } else { "" };
        ui.label(RichText::new(format!("{} (firmware) on HCAN{}{wire}", b.firmware, b.controller)).small());
        egui::Grid::new(format!("nodes-{}", b.name)).striped(true).num_columns(5).spacing([20.0, 2.0]).show(ui, |ui| {
            for h in ["node", "kind", "sent", "heard", "state"] {
                ui.label(RichText::new(h).weak());
            }
            ui.end_row();
            for n in &b.nodes {
                ui.label(RichText::new(n.name.as_str()).strong());
                ui.label(n.kind.as_str());
                ui.monospace(n.sent.to_string());
                ui.monospace(n.heard.to_string());
                ui.vertical(|ui| {
                    for l in &n.status {
                        ui.label(l.as_str());
                    }
                });
                ui.end_row();
            }
        });
        ui.add_space(6.0);
        egui::CollapsingHeader::new(format!("traffic on '{}' ({} identifiers)", b.name, b.traffic.len())).id_salt(format!("traffic-{}", b.name)).show(
            ui,
            |ui| {
                egui::Grid::new(format!("traffic-grid-{}", b.name)).striped(true).num_columns(5).spacing([20.0, 2.0]).show(ui, |ui| {
                    for h in ["id", "from", "count", "period ms", "last"] {
                        ui.label(RichText::new(h).weak());
                    }
                    ui.end_row();
                    for (id, t) in &b.traffic {
                        ui.monospace(format!("{id:03X}"));
                        ui.label(t.from.as_str());
                        ui.monospace(t.count.to_string());
                        ui.monospace(if t.count > 1 { format!("{:.1}", t.period_ms) } else { "—".into() });
                        ui.monospace(patina_core::hex::spaced(&t.last));
                        ui.end_row();
                    }
                });
            },
        );
    }
}

/// The wire: its URI, who is on the other end. True when the user asks to reconnect.
fn wire_panel(ui: &mut Ui, uri: &mut String, view: Option<&WireView>, error: Option<&str>, snap: &Snapshot) -> bool {
    section(ui, "DIAGNOSTIC WIRE");
    let on = snap.buses.iter().find(|b| b.wire);
    let text = match (on, &snap.vehicle) {
        (Some(b), Some(v)) => {
            let others: Vec<&str> = b.nodes.iter().map(|n| n.name.as_str()).collect();
            format!("{v}'s bus '{}' is on this wire — {} (HCAN{}) and {} — its only link to Patina.", b.name, b.firmware, b.controller, others.join(", "))
        }
        (Some(b), None) => format!("The ECM's HCAN{} (the diagnostic connector's CAN) is on this wire, its only link to Patina.", b.controller),
        _ if snap.j1850_sent > 0 || snap.j1850_received > 0 || snap.can_sent.is_empty() => {
            format!(
                "The controller's J1850 VPW data link is on this wire, its only link to Patina (frames out {}, in {}).",
                snap.j1850_sent, snap.j1850_received
            )
        }
        _ => "The diagnostic connector's CAN is on this wire.".into(),
    };
    ui.label(RichText::new(text).small());
    ui.add(egui::TextEdit::singleline(uri).desired_width(f32::INFINITY));
    let reconnect = ui.button("Reconnect").clicked();
    if let Some(e) = error {
        ui.label(RichText::new(e).color(BAD));
    }
    if let Some(v) = view {
        ui.label(RichText::new(v.describe.as_str()).small());
        if v.listen_only {
            ui.label(RichText::new("listen-only: the ECM's frames cannot go out (add mode=normal)").color(WARN));
        }
        if let Some(s) = &v.server {
            match s.client {
                Some(c) => {
                    let opened = match (s.client_open, s.client_bitrate) {
                        (Some(lo), Some(b)) => format!("open at {} kbit/s{}", b / 1000, if lo { ", listen-only" } else { "" }),
                        (Some(lo), None) => format!("open{}", if lo { ", listen-only" } else { "" }),
                        _ => "connected, channel not open".into(),
                    };
                    ui.label(RichText::new(format!("client {c}: {opened}")).color(OK));
                }
                None => {
                    ui.label(RichText::new("no client: nothing is listening").color(WARN));
                }
            }
            ui.label(format!("{} connection(s) · dropped {}", s.connections, s.dropped));
            for scheme in ["tcp:", "vpw:"] {
                if let Some(port) = v.describe.split(scheme).nth(1).and_then(|x| x.split_whitespace().next()) {
                    ui.add_space(4.0);
                    ui.label(RichText::new("In Patina:").small().weak());
                    ui.monospace(format!("{scheme}{port}?mode=normal"));
                }
            }
        }
        ui.label(format!("frames to the ECM {} · from it {}", v.frames_in, v.frames_out));
        if let Some(e) = &v.error {
            ui.label(RichText::new(e.as_str()).small().color(WARN));
        }
    }
    reconnect
}
