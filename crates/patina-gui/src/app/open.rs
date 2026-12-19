//! Opening things: a project (in a window of its own), calibration tables, a log, the scan tool,
//! and a table in the dock; which table is active.

use std::{collections::BTreeMap, path::PathBuf};

use eframe::egui;
use patina_session::{Cells, Table};

use super::{App, Pane, log::LogTab, scan::ScanTab, sentence};
use crate::grid::TableTab;

impl App {
    /// Open `dir` in its own window; this one closes if it has nothing open.
    pub(super) fn launch_project(&mut self, ctx: &egui::Context, dir: &std::path::Path) {
        let exe = match std::env::current_exe() {
            Ok(e) => e,
            Err(e) => return self.set_status(format!("Cannot start Patina again: {e}"), true),
        };
        match std::process::Command::new(exe).args(&self.mcp_args).arg("--project").arg(dir).spawn() {
            Ok(_) => {
                if self.project.is_none() && self.model.tables.is_empty() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                } else {
                    self.set_status(format!("Opened {} in a new window", dir.display()), false);
                }
            }
            Err(e) => self.set_status(format!("Cannot open the project: {e}"), true),
        }
    }

    pub(super) fn open_project_dialog(&mut self, ctx: &egui::Context) {
        if let Some(dir) = rfd::FileDialog::new().set_title("Load tune project").pick_folder() {
            if !dir.join(patina_project::MANIFEST).exists() {
                self.set_status(format!("{} is not a Patina project (no patina.toml)", dir.display()), true);
                return;
            }
            self.launch_project(ctx, &dir);
        }
    }

    /// Open a scan-tool log (CSV) in a tab, to play it back.
    pub(super) fn open_log(&mut self) {
        let Some(path) = rfd::FileDialog::new().set_title("Open log").add_filter("Logs", &["mf4", "mdf", "csv"]).pick_file() else {
            return;
        };
        match LogTab::open(&path) {
            Ok(l) => self.dock.push_to_focused_leaf(Pane::Log(Box::new(l))),
            Err(e) => self.set_status(sentence(&e), true),
        }
    }

    /// Open a new live scan-tool pane in the dock.
    pub(super) fn open_scan(&mut self) {
        self.dock.push_to_focused_leaf(Pane::Scan(Box::new(ScanTab::new(self.engine.clone(), self.me))));
    }

    pub(super) fn open(&mut self, id: &str, cells: Option<Cells>) {
        let Some(t) = self.model.tables.get(id) else { return };
        if self.dock.find_tab_from(|tab| tab.as_table().is_some_and(|t| t.id == id)).is_none() {
            self.dock.push_to_focused_leaf(Pane::Table(Box::new(TableTab::new(t))));
        }
        if let Some(path) = self.dock.find_tab_from(|tab| tab.as_table().is_some_and(|t| t.id == id)) {
            let _ = self.dock.set_active_tab(path);
            self.dock.set_focused_node_and_surface(path.node_path());
        }
        if cells.is_some() {
            if let Some((_, tab)) = self.dock.find_active_focused() {
                if let Some(t) = tab.as_table_mut() {
                    t.select(cells);
                }
            }
        }
    }

    pub(super) fn active(&mut self) -> Option<(String, Option<Cells>)> {
        self.dock
            .find_active_focused()
            .and_then(|(_, t)| t.as_table())
            .map(|t| (t.id.clone(), t.sel))
            .or_else(|| self.dock.iter_all_tabs().find_map(|(_, t)| t.as_table()).map(|t| (t.id.clone(), t.sel)))
    }

    pub(super) fn open_tables_file(&mut self) {
        let Some(path) = rfd::FileDialog::new().set_title("Open calibration tables").add_filter("Calibration tables (JSON)", &["json"]).pick_file() else {
            return;
        };
        self.load_file(path);
    }

    fn load_file(&mut self, path: PathBuf) {
        match self.engine.load_tables_file(&path) {
            Ok((loaded, kept)) => {
                let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
                let mut msg = format!("Opened {name}: {loaded} tables");
                if kept > 0 {
                    msg.push_str(&format!(", {kept} already open"));
                }
                self.set_status(msg, false);
            }
            Err(e) => self.set_status(sentence(&e), true),
        }
    }

    pub(super) fn first_table(&self) -> Option<String> {
        let mut by_cat: BTreeMap<&str, Vec<&Table>> = BTreeMap::new();
        for t in self.model.tables.values() {
            by_cat.entry(t.category.as_str()).or_default().push(t);
        }
        by_cat.values().next().and_then(|v| v.iter().min_by_key(|t| &t.name)).map(|t| t.id.clone())
    }
}
