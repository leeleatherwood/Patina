//! The main window: menu, calibration tree, table editors, properties, history, status bar.

use std::{collections::HashMap, sync::Arc, time::Instant};

use egui_dock::DockState;
use patina_engine::{Engine, http::Running};
use patina_project::TableChange;
use patina_session::{Cells, ClientId, Op, Seq, Table};

use crate::{
    grid::TableTab,
    model::Model,
    project::{self, BuildReport},
    theme::{self, Palette},
};

mod actions;
mod bars;
mod dialogs;
mod flash;
mod log;
mod open;
mod pages;
mod panels;
mod scan;
mod tabs;
mod update;
mod versions;

use log::LogTab;
use pages::{Page, PageDialog};
use scan::ScanTab;

/// A pane in the dock: a table editor, a live scan tool, or a log played back.
pub enum Pane {
    Table(Box<TableTab>),
    Scan(Box<ScanTab>),
    Log(Box<LogTab>),
}

impl Pane {
    fn as_table(&self) -> Option<&TableTab> {
        match self {
            Pane::Table(t) => Some(t),
            _ => None,
        }
    }
    fn as_table_mut(&mut self) -> Option<&mut TableTab> {
        match self {
            Pane::Table(t) => Some(&mut **t),
            _ => None,
        }
    }
}

/// Something the person did, applied to the session after the frame is laid out.
pub enum Action {
    Edit {
        table: String,
        cells: Cells,
        op: Op,
    },
    Undo,
    Redo,
    Revert(Seq),
    Open {
        table: String,
        cells: Option<Cells>,
    },
    Select {
        table: String,
        cells: Option<Cells>,
    },
    Copy(String),
    Error(String),
    /// Save the draft as a new version, with this description.
    Save(String),
    /// Bring a version's values into the draft.
    Restore(String),
    /// Measure and show changes against this version (`None`: the latest save).
    CompareWith(Option<String>),
    /// Build and check a version's images.
    Build(String),
    SwitchVariant(String),
    NewVariant(String),
}

/// The Save version window.
struct SaveDialog {
    message: String,
    changes: Vec<TableChange>,
}

pub struct App {
    engine: Arc<Engine>,
    me: ClientId,
    model: Model,
    dock: DockState<Pane>,
    dark: bool,
    pal: Palette,
    search: String,
    status: Option<(String, bool, Instant)>,
    show_history: bool,
    show_props: bool,
    history_this_table: bool,
    shortcuts: bool,
    about: bool,
    mcp_url: Option<String>,
    _mcp: Option<Running>,
    mcp_args: Vec<String>,
    started: bool,
    project: Option<project::OpenProject>,
    save_dialog: Option<SaveDialog>,
    /// The version changes are shown against; `None` is the latest save.
    compare_with: Option<String>,
    builds: Option<Vec<BuildReport>>,
    new_variant: Option<String>,
    read_vehicle: Option<flash::ReadVehicle>,
    write_vehicle: Option<flash::WriteVehicle>,
    /// What Read and Write Vehicle offer.
    interfaces: patina_flash::Interfaces,
    /// Each interface's setting (port, folder), remembered between runs.
    interface_settings: HashMap<String, String>,
    last_interface: String,
    title: String,
    /// The pages; the one shown is `page`, and its tabs are `dock`.
    pages: Vec<Page>,
    page: usize,
    page_dialog: Option<PageDialog>,
    /// The project's engine's cylinders, for what follows from the readings.
    cylinders: Option<usize>,
}

/// The cylinders of `project`'s engine: its vehicle's engine; else a controller's (its own
/// definition's, or that of every library controller its stock image fits, when they agree:
/// an image read through a community definition names no engine).
fn cylinders(lib: &patina_defs::Library, project: &patina_project::Project) -> Option<usize> {
    let of = |engine: &str| lib.engine(engine)?.cylinders();
    let sim_engine = |c: &patina_defs::ControllerDef| c.sim.as_ref()?.get("engine")?.as_str().map(str::to_string);
    if let Some(v) = lib.vehicle(&project.manifest().vehicle) {
        return of(&v.engine);
    }
    project.slots().iter().find_map(|s| {
        if let Some(e) = project.definition(&s.slot).and_then(sim_engine) {
            return of(&e);
        }
        let image = std::fs::read(project.root().join(&s.slot).join("stock.bin")).ok()?;
        let counts: Vec<Option<usize>> = patina_cal::identify(lib, &image).into_iter().filter_map(sim_engine).map(|e| of(&e)).collect();
        match counts.as_slice() {
            [first, rest @ ..] if rest.iter().all(|c| c == first) => *first,
            _ => None,
        }
    })
}

/// The keys the app keeps between runs.
const KEEP_SETTINGS: &str = "interface-settings";
const KEEP_INTERFACE: &str = "interface";

pub struct Setup {
    pub engine: Arc<Engine>,
    pub me: ClientId,
    pub mcp: Option<Running>,
    /// Why the MCP server was asked for and did not start: shown as a warning.
    pub mcp_error: Option<String>,
    /// What opening did, the last shown in the status bar.
    pub notes: Vec<String>,
    pub project: Option<project::OpenProject>,
    /// How this window was told to serve MCP (`--port N`, `--no-mcp`), passed on to the
    /// window it opens a project in.
    pub mcp_args: Vec<String>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, setup: Setup) -> Self {
        theme::install_fonts(&cc.egui_ctx);
        // Dark by default: tables and surfaces read best on it. View › Dark theme switches.
        let dark = true;
        let pal = Palette::of(dark);
        theme::apply(&cc.egui_ctx, &pal);
        // Repaint when anything happens in the session (an AI's edit, another window).
        let rx = setup.engine.session().subscribe();
        let ctx = cc.egui_ctx.clone();
        std::thread::spawn(move || {
            for _ in rx {
                ctx.request_repaint();
            }
        });
        let mcp_url = setup.mcp.as_ref().map(|r| format!("http://{}/mcp", r.addr));
        let interfaces = patina_engine::host::interfaces();
        let status = match &setup.mcp_error {
            Some(e) => Some((e.clone(), true, Instant::now())),
            None => setup.notes.last().map(|n| (n.clone(), false, Instant::now())),
        };
        let cylinders = setup.project.as_ref().and_then(|p| cylinders(&setup.engine.library, &p.project));
        Self {
            cylinders,
            engine: setup.engine,
            me: setup.me,
            model: Model::default(),
            dock: DockState::new(Vec::new()),
            dark,
            pal,
            search: String::new(),
            status,
            show_history: true,
            show_props: true,
            history_this_table: false,
            shortcuts: false,
            about: false,
            mcp_url,
            _mcp: setup.mcp,
            mcp_args: setup.mcp_args,
            started: false,
            project: setup.project,
            save_dialog: None,
            compare_with: None,
            builds: None,
            new_variant: None,
            read_vehicle: None,
            write_vehicle: None,
            interfaces,
            interface_settings: cc.storage.and_then(|s| eframe::get_value(s, KEEP_SETTINGS)).unwrap_or_default(),
            last_interface: cc.storage.and_then(|s| eframe::get_value(s, KEEP_INTERFACE)).unwrap_or_default(),
            title: String::new(),
            pages: vec![Page::new("Main")],
            page: 0,
            page_dialog: None,
        }
    }

    fn set_status(&mut self, msg: impl Into<String>, error: bool) {
        self.status = Some((msg.into(), error, Instant::now()));
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.engine.session().disconnect(self.me);
    }
}

/// Error text as a sentence for the status bar.
fn sentence(e: &str) -> String {
    patina_core::capitalized(e)
}

/// A session time as local wall-clock time.
pub fn clock(at_ms: u64) -> String {
    chrono::DateTime::from_timestamp_millis(at_ms as i64).map(|d| d.with_timezone(&chrono::Local).format("%H:%M:%S").to_string()).unwrap_or_default()
}

/// "800–1600 rpm × 20–40 kPa"
pub fn describe(t: &Table, c: &Cells) -> String {
    let range = |a: &patina_session::Axis, from: usize, n: usize| {
        let d = crate::model::decimals(a.breakpoints.iter().copied(), 2);
        let (lo, hi) = (a.breakpoints[from], a.breakpoints[(from + n - 1).min(a.breakpoints.len() - 1)]);
        let u = if a.unit.is_empty() { String::new() } else { format!(" {}", a.unit) };
        if n == 1 { format!("{lo:.d$}{u}") } else { format!("{lo:.d$}–{hi:.d$}{u}") }
    };
    let mut s = range(&t.x, c.col, c.cols);
    if let Some(y) = &t.y {
        s = format!("{s} × {}", range(y, c.row, c.rows));
    }
    s
}
