//! The project section of the left panel: the variant, saving, and the versions.

use eframe::egui::{self, Align, Frame, Layout, Margin, RichText, ScrollArea, Ui};

use super::{Action, App};
use crate::theme;

impl App {
    /// The project section at the bottom of the left panel: variant, save, versions.
    pub(super) fn versions_panel(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let pal = self.pal;
        let Some(p) = &self.project else { return };
        let unsaved: usize = self.model.tables.values().map(|t| p.unsaved_cells(t)).sum();
        let (mut want_save, mut want_variant) = (false, false);
        egui::Panel::bottom("versions")
            .resizable(true)
            .default_size(300.0)
            .size_range(150.0..=640.0)
            .frame(Frame::new().fill(pal.panel).inner_margin(Margin { left: 0, right: 0, top: 8, bottom: 2 }))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("PROJECT").font(theme::strong(11.0)).color(pal.text_weak));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        egui::ComboBox::from_id_salt("variant").selected_text(format!("Variant: {}", p.variant)).show_ui(ui, |ui| {
                            for v in &p.variants {
                                if ui.selectable_label(*v == p.variant, v).clicked() && *v != p.variant {
                                    actions.push(Action::SwitchVariant(v.clone()));
                                }
                            }
                            ui.separator();
                            if ui.button("New variant…").clicked() {
                                want_variant = true;
                            }
                        });
                    });
                });
                ui.label(RichText::new(p.name()).font(theme::strong(14.0)).color(pal.text));
                if !p.project.manifest().vehicle.is_empty() {
                    ui.label(RichText::new(&p.project.manifest().vehicle).color(pal.text_weak));
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let save = ui.add_enabled(unsaved > 0, egui::Button::new("Save version…"));
                    if save.on_hover_text("Ctrl+S").clicked() {
                        want_save = true;
                    }
                    let (txt, ink) = if unsaved > 0 {
                        (format!("{unsaved} unsaved cell{}", if unsaved == 1 { "" } else { "s" }), pal.modified)
                    } else {
                        ("All changes saved".into(), pal.text_weak)
                    };
                    ui.label(RichText::new(txt).color(ink));
                });
                ui.add_space(8.0);
                ui.label(RichText::new("VERSIONS").font(theme::strong(11.0)).color(pal.text_weak));
                ui.add_space(2.0);
                {
                    let chosen = self.compare_with.as_ref().and_then(|id| p.versions.iter().find(|v| &v.id == id));
                    let shown = chosen.map_or("Latest save".to_string(), version_label);
                    egui::ComboBox::from_id_salt("compare-with")
                        .selected_text(format!("Compare with: {shown}"))
                        .show_ui(ui, |ui| {
                            if ui.selectable_label(self.compare_with.is_none(), "Latest save").clicked() {
                                actions.push(Action::CompareWith(None));
                            }
                            for v in &p.versions {
                                let label = if v.number == 0 { version_label(v) } else { format!("{} · {}", version_label(v), v.summary) };
                                if ui.selectable_label(self.compare_with.as_ref() == Some(&v.id), label).clicked() {
                                    actions.push(Action::CompareWith(Some(v.id.clone())));
                                }
                            }
                        })
                        .response
                        .on_hover_text("Cells that differ from this version are marked in every table; turn on Compare in a table to see the differences");
                }
                ui.add_space(2.0);
                ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    for (i, v) in p.versions.iter().enumerate() {
                        let flashed = p.flashed(&v.id);
                        // Right-hand parts first, so the description gets what is left.
                        ui.horizontal(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.menu_button("⋯", |ui| {
                                    if ui.button("Restore into the draft").clicked() {
                                        actions.push(Action::Restore(v.id.clone()));
                                    }
                                    if ui.button("Compare with the draft").clicked() {
                                        actions.push(Action::CompareWith(Some(v.id.clone())));
                                    }
                                    if ui.button("Build image…").clicked() {
                                        actions.push(Action::Build(v.id.clone()));
                                    }
                                });
                                ui.label(RichText::new(short_time(&v.when)).small().color(pal.text_weak));
                                for f in flashed {
                                    ui.label(RichText::new(format!("in {}", f.slot.to_uppercase())).small().color(pal.accent)).on_hover_text(format!(
                                        "Flashed {} · image {}",
                                        f.when,
                                        &f.sha256[..f.sha256.len().min(12)]
                                    ));
                                }
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.label(RichText::new(format!("{:>2}", v.number)).monospace().color(pal.text_weak));
                                    let mut title = RichText::new(&v.summary).color(pal.text);
                                    if i == 0 {
                                        title = title.strong();
                                    }
                                    let is_base = match &self.compare_with {
                                        Some(id) => *id == v.id,
                                        None => i == 0,
                                    };
                                    if is_base {
                                        ui.label(RichText::new("◆").color(pal.accent)).on_hover_text("Changes are shown against this version");
                                    }
                                    ui.add(egui::Label::new(title).truncate()).on_hover_text(format!("{}\n\n{} · {}", v.message, v.when, v.short()));
                                });
                            });
                        });
                    }
                });
            });
        if want_save {
            self.open_save_dialog();
        }
        if want_variant {
            self.new_variant = Some(String::new());
        }
    }
}

/// "Stock" or "Version 3".
pub(super) fn version_label(v: &patina_project::Version) -> String {
    if v.number == 0 { "Stock".into() } else { format!("Version {}", v.number) }
}

/// "2026-12-15 14:02:11 +0000" → "Dec 15 14:02".
fn short_time(when: &str) -> String {
    let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let m: usize = when.get(5..7).and_then(|m| m.parse().ok()).unwrap_or(0);
    match (months.get(m.wrapping_sub(1)), when.get(8..10), when.get(11..16)) {
        (Some(mon), Some(day), Some(hm)) => format!("{mon} {} {hm}", day.trim_start_matches('0')),
        _ => when.to_string(),
    }
}
