//! Pages: named layouts of tabs (tables, the scan tool, logs), one per job ("Main", "Idle",
//! "Boost"), switched from a strip above the work area. Every page keeps its tabs while
//! another is shown, so a scan tool on one page keeps streaming.
//!
//! The pages are saved in the active project's state folder (`pages.json` in `.patina/`):
//! which tabs each holds and how they are arranged, not the tabs' contents.

use std::path::PathBuf;

use eframe::egui::{self, Frame, Key, Margin, RichText, TextEdit, Ui};
use egui_dock::DockState;
use serde::{Deserialize, Serialize};

use super::{App, Pane, log::LogTab, scan::ScanTab};
use crate::grid::TableTab;

/// The file the pages are kept in, in the state folder.
const FILE: &str = "pages.json";

/// One page.
pub struct Page {
    pub name: String,
    /// Its tabs; empty for the page shown, whose tabs are the app's `dock`.
    pub dock: DockState<Pane>,
}

impl Page {
    pub fn new(name: &str) -> Self {
        Self { name: name.into(), dock: DockState::new(Vec::new()) }
    }
}

/// What a tab is, as saved.
#[derive(Serialize, Deserialize)]
enum Spec {
    Table(String),
    Scan,
    Log(PathBuf),
}

#[derive(Serialize, Deserialize)]
struct Saved {
    pages: Vec<SavedPage>,
    shown: usize,
}

#[derive(Serialize, Deserialize)]
struct SavedPage {
    name: String,
    layout: DockState<Spec>,
}

/// A page being named: a new one, or one being renamed.
pub struct PageDialog {
    pub page: Option<usize>,
    pub name: String,
}

impl App {
    fn pages_file(&self) -> PathBuf {
        self.engine.state_dir().join(FILE)
    }

    /// Bring back the pages saved for this project, if any.
    pub(super) fn load_pages(&mut self) {
        let Ok(text) = std::fs::read_to_string(self.pages_file()) else { return };
        let saved: Saved = match serde_json::from_str(&text) {
            Ok(s) => s,
            Err(e) => return self.set_status(format!("Cannot read the saved pages: {e}"), true),
        };
        if saved.pages.is_empty() {
            return;
        }
        let (engine, me) = (self.engine.clone(), self.me);
        let tables = &self.model.tables;
        self.pages = saved
            .pages
            .into_iter()
            .map(|p| {
                // A table no longer loaded, or a log since moved, is left out.
                let dock = p.layout.filter_map_tabs(|s| match s {
                    Spec::Table(id) => tables.get(id).map(|t| Pane::Table(Box::new(TableTab::new(t)))),
                    Spec::Scan => Some(Pane::Scan(Box::new(ScanTab::new(engine.clone(), me)))),
                    Spec::Log(path) => LogTab::open(path).ok().map(|l| Pane::Log(Box::new(l))),
                });
                let dock = if dock.iter_all_tabs().next().is_some() { dock } else { DockState::new(Vec::new()) };
                Page { name: p.name, dock }
            })
            .collect();
        self.page = saved.shown.min(self.pages.len() - 1);
        self.dock = std::mem::replace(&mut self.pages[self.page].dock, DockState::new(Vec::new()));
    }

    /// Save the pages for the next run.
    pub(super) fn save_pages(&self) {
        let spec = |p: &Pane| match p {
            Pane::Table(t) => Spec::Table(t.id.clone()),
            Pane::Scan(_) => Spec::Scan,
            Pane::Log(l) => Spec::Log(l.path().to_path_buf()),
        };
        let pages = self
            .pages
            .iter()
            .enumerate()
            .map(|(i, p)| SavedPage { name: p.name.clone(), layout: if i == self.page { &self.dock } else { &p.dock }.map_tabs(spec) })
            .collect();
        let saved = Saved { pages, shown: self.page };
        let file = self.pages_file();
        let written = serde_json::to_string_pretty(&saved)
            .map_err(|e| e.to_string())
            .and_then(|text| std::fs::create_dir_all(self.engine.state_dir()).and_then(|()| std::fs::write(&file, text)).map_err(|e| e.to_string()));
        if let Err(e) = written {
            eprintln!("cannot save the pages to {}: {e}", file.display());
        }
    }

    fn show_page(&mut self, i: usize) {
        if i == self.page || i >= self.pages.len() {
            return;
        }
        std::mem::swap(&mut self.dock, &mut self.pages[self.page].dock);
        self.page = i;
        std::mem::swap(&mut self.dock, &mut self.pages[self.page].dock);
    }

    /// Every page's tabs, the shown page's included.
    pub(super) fn all_panes(&self) -> impl Iterator<Item = &Pane> {
        self.dock.iter_all_tabs().chain(self.pages.iter().flat_map(|p| p.dock.iter_all_tabs())).map(|(_, t)| t)
    }

    /// The strip of pages above the work area.
    pub(super) fn page_strip(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        let mut show = None;
        let mut delete = None;
        egui::Panel::top("pages").frame(Frame::new().fill(pal.panel).inner_margin(Margin::symmetric(8, 4))).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.label(RichText::new("PAGES").font(crate::theme::strong(11.0)).color(pal.text_weak));
                ui.add_space(6.0);
                for (i, p) in self.pages.iter().enumerate() {
                    let r = ui.add(egui::Button::selectable(i == self.page, &p.name)).on_hover_text("Right-click to rename or delete");
                    if r.clicked() {
                        show = Some(i);
                    }
                    r.context_menu(|ui| {
                        if ui.button("Rename…").clicked() {
                            self.page_dialog = Some(PageDialog { page: Some(i), name: p.name.clone() });
                        }
                        if ui.add_enabled(self.pages.len() > 1, egui::Button::new("Delete")).clicked() {
                            delete = Some(i);
                        }
                    });
                }
                ui.add_space(4.0);
                if ui.button("+ New page").on_hover_text("A page of its own tabs: a table, the scan tool, a log").clicked() {
                    self.page_dialog = Some(PageDialog { page: None, name: format!("Page {}", self.pages.len() + 1) });
                }
            });
        });
        if let Some(i) = show {
            self.show_page(i);
        }
        if let Some(i) = delete {
            self.delete_page(i);
        }
    }

    fn delete_page(&mut self, i: usize) {
        if self.pages.len() < 2 || i >= self.pages.len() {
            return;
        }
        if i == self.page {
            self.show_page(if i == 0 { 1 } else { i - 1 });
        }
        // Dropping its tabs stops a scan tool on it.
        self.pages.remove(i);
        if self.page > i {
            self.page -= 1;
        }
        self.save_pages();
    }

    /// The window that names a new page or renames one.
    pub(super) fn page_window(&mut self, ctx: &egui::Context) {
        let Some(d) = &mut self.page_dialog else { return };
        let (mut done, mut cancel) = (false, false);
        let title = if d.page.is_some() { "Rename page" } else { "New page" };
        egui::Window::new(title).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.add(TextEdit::singleline(&mut d.name).hint_text("Name, e.g. Boost").desired_width(260.0)).request_focus();
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let ok = !d.name.trim().is_empty();
                if ui.add_enabled(ok, egui::Button::new(if d.page.is_some() { "Rename" } else { "Create" })).clicked()
                    || (ok && ui.input(|i| i.key_pressed(Key::Enter)))
                {
                    done = true;
                }
                if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                    cancel = true;
                }
            });
        });
        if done {
            let Some(d) = self.page_dialog.take() else { return };
            let name = d.name.trim().to_string();
            match d.page {
                Some(i) => {
                    if let Some(p) = self.pages.get_mut(i) {
                        p.name = name;
                    }
                }
                None => {
                    self.pages.push(Page::new(&name));
                    self.show_page(self.pages.len() - 1);
                }
            }
            self.save_pages();
        } else if cancel {
            self.page_dialog = None;
        }
    }
}
