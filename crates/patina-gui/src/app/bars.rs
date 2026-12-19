//! The menu bar and the status bar.

use eframe::egui::{self, Align, Frame, Layout, Margin, RichText, Ui};

use super::{Action, App};
use crate::theme::{self, Palette};

impl App {
    pub(super) fn menu(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let pal = self.pal;
        egui::Panel::top("menu").frame(Frame::new().fill(pal.panel).inner_margin(Margin::symmetric(6, 3))).show(ui, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                ui.menu_button("File", |ui| {
                    if ui.add(egui::Button::new("Load project…").shortcut_text("Ctrl+O")).clicked() {
                        self.open_project_dialog(ui.ctx());
                    }
                    ui.separator();
                    let has_project = self.project.is_some();
                    if ui.add_enabled(has_project, egui::Button::new("Save version…").shortcut_text("Ctrl+S")).clicked() {
                        self.open_save_dialog();
                    }
                    if ui.add_enabled(has_project, egui::Button::new("New variant…")).clicked() {
                        self.new_variant = Some(String::new());
                    }
                    if let Some(p) = &self.project {
                        if ui.button("Show project folder").clicked() {
                            let _ = std::process::Command::new(if cfg!(windows) {
                                "explorer"
                            } else if cfg!(target_os = "macos") {
                                "open"
                            } else {
                                "xdg-open"
                            })
                            .arg(p.root())
                            .spawn();
                        }
                    }
                    ui.separator();
                    if ui.add_enabled(!has_project, egui::Button::new("Load tables (JSON)…")).clicked() {
                        self.open_tables_file();
                    }
                    if ui.button("Open log…").on_hover_text("Play back a scan-tool log (CSV)").clicked() {
                        self.open_log();
                    }
                    ui.separator();
                    if ui.button("Exit").clicked() {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
                ui.menu_button("Flash", |ui| {
                    if ui.button("Read Vehicle…").on_hover_text("Read a controller through an interface and start a project from it").clicked() {
                        self.start_read();
                    }
                    if ui
                        .add_enabled(self.project.is_some(), egui::Button::new("Write Vehicle…"))
                        .on_hover_text("Build a saved version and write it through an interface")
                        .clicked()
                    {
                        self.start_write(None);
                    }
                });
                ui.menu_button("Diagnostics", |ui| {
                    if ui.button("Scan tool…").on_hover_text("Read a live OBD-II data stream from a vehicle or the simulator").clicked() {
                        self.open_scan();
                    }
                });
                ui.menu_button("Edit", |ui| {
                    if ui.add(egui::Button::new("Undo").shortcut_text("Ctrl+Z")).clicked() {
                        actions.push(Action::Undo);
                    }
                    if ui.add(egui::Button::new("Redo").shortcut_text("Ctrl+Y")).clicked() {
                        actions.push(Action::Redo);
                    }
                });
                ui.menu_button("View", |ui| {
                    ui.checkbox(&mut self.show_history, "History");
                    ui.checkbox(&mut self.show_props, "Properties");
                    ui.separator();
                    if ui.checkbox(&mut self.dark, "Dark theme").changed() {
                        self.pal = Palette::of(self.dark);
                        theme::apply(ui.ctx(), &self.pal);
                    }
                });
                ui.menu_button("Help", |ui| {
                    if ui.button("Keyboard shortcuts").clicked() {
                        self.shortcuts = true;
                    }
                    if ui.button("About Patina").clicked() {
                        self.about = true;
                    }
                });
            });
        });
    }

    pub(super) fn status_bar(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        let changed: usize = self.model.tables.values().map(|t| self.model.modified_cells(t)).sum();
        egui::Panel::bottom("status").exact_size(24.0).frame(Frame::new().fill(pal.surface).inner_margin(Margin::symmetric(10, 3))).show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                match &self.status {
                    Some((msg, true, _)) => {
                        ui.label(RichText::new(format!("⚠ {msg}")).color(pal.error));
                    }
                    Some((msg, false, at)) if at.elapsed().as_secs() < 8 => {
                        ui.label(RichText::new(msg).color(pal.text));
                    }
                    _ => {
                        ui.label(RichText::new("Ready").color(pal.text_weak));
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let ai = self.model.connected_ai();
                    match &self.mcp_url {
                        Some(url) => {
                            let txt = if ai == 0 { format!("AI clients: none · {url}") } else { format!("AI clients: {ai} · {url}") };
                            ui.label(RichText::new(txt).color(pal.text_weak))
                                .on_hover_text("AI clients connect to this session over MCP, e.g.\nclaude mcp add --transport http patina ".to_string() + url);
                        }
                        None => {
                            ui.label(RichText::new("MCP off").color(pal.text_weak));
                        }
                    }
                    ui.separator();
                    let journal = self.engine.journal.as_ref().map_or("not saved".into(), |j| j.display().to_string());
                    ui.label(RichText::new(format!("Session: {journal}")).color(pal.text_weak));
                    ui.separator();
                    let tables = self.model.tables.len();
                    let txt = match &self.project {
                        Some(p) => {
                            let unsaved: usize = self.model.tables.values().map(|t| p.unsaved_cells(t)).sum();
                            if self.compare_with.is_some() {
                                format!("{tables} tables · {unsaved} cells unsaved · {changed} differ from {}", self.model.base())
                            } else {
                                format!("{tables} tables · {unsaved} cells unsaved")
                            }
                        }
                        None => format!("{tables} tables · {changed} cells changed"),
                    };
                    ui.label(RichText::new(txt).color(pal.text_weak));
                });
            });
        });
    }
}
