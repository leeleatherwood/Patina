//! The windows over the main one: Save version, Build image, New variant, Keyboard shortcuts
//! and About.

use eframe::egui::{self, Key, RichText, TextEdit};
use patina_project::describe_changes;

use super::{Action, App, SaveDialog, panels::props, sentence};
use crate::theme;

impl App {
    pub(super) fn open_save_dialog(&mut self) {
        let Some(p) = &self.project else {
            self.set_status("Saving versions needs a project: Flash › Read Vehicle…", true);
            return;
        };
        match p.changes(&self.engine, None) {
            Ok(changes) if changes.is_empty() => self.set_status("Nothing to save: the draft is the latest version", false),
            Ok(changes) => {
                self.save_dialog = Some(SaveDialog { message: describe_changes(&changes).lines().next().unwrap_or("").to_string(), changes });
            }
            Err(e) => self.set_status(sentence(&e), true),
        }
    }

    pub(super) fn windows(&mut self, ctx: &egui::Context) {
        let pal = self.pal;
        egui::Window::new("Keyboard shortcuts").open(&mut self.shortcuts).collapsible(false).resizable(false).show(ctx, |ui| {
            props(
                ui,
                &pal,
                &[
                    ("Click, drag", "select cells".into()),
                    ("Shift+click, Shift+arrows", "extend the selection".into()),
                    ("Axis header", "select a whole row or column".into()),
                    ("Type a number, Enter", "set the selected cells".into()),
                    ("+  /  −", "add or subtract the step".into()),
                    ("H  /  V", "interpolate across / down".into()),
                    ("S", "smooth".into()),
                    ("Ctrl+C  /  Ctrl+V", "copy / paste (works with spreadsheets)".into()),
                    ("Ctrl+A", "select the whole table".into()),
                    ("Ctrl+Z  /  Ctrl+Y", "undo / redo your changes".into()),
                    ("Ctrl+S", "save a version of the project".into()),
                    ("Ctrl+O", "open a project".into()),
                    ("Esc", "cancel typing, then clear the selection".into()),
                ],
            );
        });
        egui::Window::new("About Patina").open(&mut self.about).collapsible(false).resizable(false).show(ctx, |ui| {
            ui.label(RichText::new("Patina").font(theme::strong(18.0)));
            ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
            ui.add_space(6.0);
            ui.label("Open powertrain tuning and integration. GPL-3.0-or-later.");
        });
    }

    pub(super) fn project_windows(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let pal = self.pal;
        // Save version.
        let mut close = false;
        if let Some(d) = &mut self.save_dialog {
            let base = self.project.as_ref().and_then(|p| p.versions.first()).map_or(0, |v| v.number);
            egui::Window::new("Save version").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.label(RichText::new("Description").color(pal.text_weak));
                let r = ui.add(TextEdit::singleline(&mut d.message).desired_width(380.0));
                r.request_focus();
                ui.add_space(8.0);
                ui.label(RichText::new(format!("Changes since version {base}")).color(pal.text_weak));
                egui::Grid::new("save-changes").num_columns(2).spacing([16.0, 3.0]).show(ui, |ui| {
                    for c in &d.changes {
                        ui.label(&c.name);
                        ui.label(RichText::new(format!("{} cell{}", c.cells, if c.cells == 1 { "" } else { "s" })).color(pal.text_weak));
                        ui.end_row();
                    }
                });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let enter = ui.input(|i| i.key_pressed(Key::Enter));
                    if ui.button("Save").clicked() || enter {
                        actions.push(Action::Save(d.message.clone()));
                        close = true;
                    }
                    if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                        close = true;
                    }
                });
            });
        }
        if close {
            self.save_dialog = None;
        }

        // Build.
        let mut open = self.builds.is_some();
        let mut write: Option<String> = None;
        if let Some(reports) = &self.builds {
            egui::Window::new("Build image").open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(
                ctx,
                |ui| {
                    for r in reports {
                        ui.label(
                            RichText::new(format!("{} · version {} · {}", r.slot.to_uppercase(), r.version.number, r.version.summary))
                                .font(theme::strong(13.0)),
                        );
                        match &r.result {
                            Ok(b) => {
                                let tables = if b.changed.is_empty() {
                                    "none (stock)".to_string()
                                } else {
                                    b.changed.iter().map(|(t, n)| format!("{t} ({n})")).collect::<Vec<_>>().join(", ")
                                };
                                props(
                                    ui,
                                    &pal,
                                    &[
                                        ("Image", format!("{} bytes", b.image.len())),
                                        ("Differs from stock", format!("{} bytes", b.bytes_changed)),
                                        ("Tables changed", tables),
                                        ("Checks", "round trip, values as shown, nothing else moved, checksums valid".into()),
                                        ("SHA-256", b.sha256[..16].to_string() + "…"),
                                    ],
                                );
                                if ui.button("Write…").on_hover_text("Flash › Write Vehicle with this version").clicked() {
                                    write = Some(r.version.id.clone());
                                }
                            }
                            Err(e) => {
                                ui.label(RichText::new(format!("Cannot build: {}", sentence(e))).color(pal.error));
                            }
                        }
                        ui.add_space(8.0);
                    }
                },
            );
        }
        if !open {
            self.builds = None;
        }
        if let Some(version) = write {
            self.builds = None;
            self.start_write(Some(version));
        }

        // New variant.
        let mut close = false;
        if let Some(name) = &mut self.new_variant {
            egui::Window::new("New variant").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.label(
                    RichText::new("A variant starts from the latest version (summer and E85 fuel, say). Saves go to it until you switch back.")
                        .color(pal.text_weak),
                );
                ui.add_space(6.0);
                ui.add(TextEdit::singleline(name).hint_text("Name, e.g. e85").desired_width(260.0)).request_focus();
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.add_enabled(!name.trim().is_empty(), egui::Button::new("Create")).clicked()
                        || (ui.input(|i| i.key_pressed(Key::Enter)) && !name.trim().is_empty())
                    {
                        actions.push(Action::NewVariant(name.trim().to_string()));
                        close = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
            });
        }
        if close {
            self.new_variant = None;
        }

        self.read_vehicle_window(ctx);
        self.write_vehicle_window(ctx);
    }
}
