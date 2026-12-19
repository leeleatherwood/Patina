//! The side and bottom panels: the calibration tree, a table's properties, and the history of
//! changes.

use std::collections::BTreeMap;

use eframe::egui::{self, Color32, CornerRadius, Frame, Margin, RichText, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui, vec2};
use patina_session::Table;

use super::{Action, App, clock, describe};
use crate::{
    gauge,
    grid::{self, fmt_num},
    theme::{self, Palette},
};

impl App {
    pub(super) fn tree(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let pal = self.pal;
        let active = self.active().map(|a| a.0);
        egui::Panel::left("tree")
            .resizable(true)
            .default_size(240.0)
            .size_range(180.0..=380.0)
            .frame(Frame::new().fill(pal.panel).inner_margin(Margin { left: 10, right: 6, top: 10, bottom: 6 }))
            .show(ui, |ui| {
                self.versions_panel(ui, actions);
                ui.label(RichText::new("CALIBRATION").font(theme::strong(11.0)).color(pal.text_weak));
                ui.add_space(6.0);
                ui.add(TextEdit::singleline(&mut self.search).hint_text("Search tables").desired_width(f32::INFINITY));
                ui.add_space(6.0);
                let q = self.search.trim().to_lowercase();
                let mut groups: BTreeMap<String, Vec<&Table>> = BTreeMap::new();
                for t in self.model.tables.values() {
                    let hay = format!("{} {} {}", t.name, t.id, t.category).to_lowercase();
                    if q.is_empty() || hay.contains(&q) {
                        let cat = if t.category.is_empty() { "Other".to_string() } else { t.category.clone() };
                        groups.entry(cat).or_default().push(t);
                    }
                }
                ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    if groups.is_empty() {
                        ui.label(RichText::new(if q.is_empty() { "No tables loaded." } else { "No table matches." }).color(pal.text_weak));
                    }
                    for (cat, mut tables) in groups {
                        tables.sort_by(|a, b| a.name.cmp(&b.name));
                        let header = egui::CollapsingHeader::new(RichText::new(&cat).font(theme::strong(13.0)))
                            .id_salt(("cat", &cat))
                            .default_open(true)
                            .open(if q.is_empty() { None } else { Some(true) });
                        header.show(ui, |ui| {
                            for t in tables {
                                let modified = self.model.modified_cells(t);
                                if tree_row(ui, &pal, t, active.as_deref() == Some(t.id.as_str()), modified, self.model.base()).clicked() {
                                    actions.push(Action::Open { table: t.id.clone(), cells: None });
                                }
                            }
                        });
                    }
                });
            });
    }

    pub(super) fn properties(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        let active = self.active();
        egui::Panel::right("props")
            .resizable(true)
            .default_size(250.0)
            .size_range(200.0..=360.0)
            .frame(Frame::new().fill(pal.panel).inner_margin(Margin { left: 12, right: 10, top: 10, bottom: 6 }))
            .show(ui, |ui| {
                ui.label(RichText::new("PROPERTIES").font(theme::strong(11.0)).color(pal.text_weak));
                ui.add_space(8.0);
                let Some((id, sel)) = active else {
                    ui.label(RichText::new("No table open.").color(pal.text_weak));
                    return;
                };
                let Some(t) = self.model.tables.get(&id) else { return };
                ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.label(RichText::new(&t.name).font(theme::strong(15.0)).color(pal.text));
                    ui.label(RichText::new(&t.id).monospace().color(pal.text_weak));
                    ui.add_space(8.0);
                    let lo = t.values.iter().copied().fold(f64::INFINITY, f64::min);
                    let hi = t.values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                    let mean = t.values.iter().sum::<f64>() / t.values.len().max(1) as f64;
                    let d = crate::model::decimals(t.values.iter().copied(), 2);
                    let limits = match (t.min, t.max) {
                        (None, None) => "none".to_string(),
                        (a, b) => format!("{} to {}", a.map_or("−∞".into(), fmt_num), b.map_or("∞".into(), fmt_num)),
                    };
                    let axis = |a: &patina_session::Axis| {
                        format!(
                            "{} · {} points · {}–{}",
                            grid::axis_title(a),
                            a.breakpoints.len(),
                            fmt_num(a.breakpoints[0]),
                            fmt_num(a.breakpoints[a.breakpoints.len() - 1])
                        )
                    };
                    props(
                        ui,
                        &pal,
                        &[
                            ("Category", if t.category.is_empty() { "—".into() } else { t.category.clone() }),
                            ("Unit", if t.unit.is_empty() { "—".into() } else { t.unit.clone() }),
                            ("Size", format!("{} × {}", t.rows(), t.cols())),
                            ("Columns", axis(&t.x)),
                            ("Rows", t.y.as_ref().map_or("—".into(), axis)),
                            ("Limits", limits),
                            ("Range", format!("{lo:.d$} to {hi:.d$} (mean {mean:.d$})")),
                            (
                                if self.project.is_some() { "Differs" } else { "Changed" },
                                format!("{} of {} cells vs {}", self.model.modified_cells(t), t.values.len(), self.model.base()),
                            ),
                        ],
                    );
                    if !t.note.is_empty() {
                        ui.add_space(8.0);
                        ui.label(RichText::new("Notes").font(theme::strong(12.5)).color(pal.text));
                        ui.label(RichText::new(&t.note).color(pal.text_weak));
                    }
                    if let Some(s) = sel {
                        ui.add_space(12.0);
                        ui.separator();
                        ui.label(RichText::new("Selection").font(theme::strong(12.5)).color(pal.text));
                        let vals = t.read(s);
                        let slo = vals.iter().copied().fold(f64::INFINITY, f64::min);
                        let shi = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                        let smean = vals.iter().sum::<f64>() / vals.len().max(1) as f64;
                        let vs = format!("vs {}", self.model.base());
                        let mut rows = vec![
                            ("Cells", format!("{} ({})", s.len(), describe(t, &s))),
                            ("Values", if vals.len() == 1 { fmt_num(vals[0]) } else { format!("{slo:.d$} to {shi:.d$}, mean {smean:.d$}") }),
                        ];
                        if let Some(o) = self.model.original(&t.id) {
                            let delta: Vec<f64> = s.indices().map(|(r, c)| t.values[r * t.cols() + c] - o[r * t.cols() + c]).collect();
                            let n = delta.iter().filter(|x| x.abs() > 1e-9).count();
                            if n > 0 {
                                let dlo = delta.iter().copied().fold(f64::INFINITY, f64::min);
                                let dhi = delta.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                                rows.push((vs.as_str(), format!("{n} changed, {dlo:+.d$} to {dhi:+.d$}")));
                            }
                        }
                        props(ui, &pal, &rows);
                    }
                });
            });
    }

    pub(super) fn history(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let pal = self.pal;
        let active = self.active().map(|a| a.0);
        // Nothing changed yet: one line, so the tables keep the room.
        if self.model.history.is_empty() {
            egui::Panel::bottom("history-empty").exact_size(28.0).frame(Frame::new().fill(pal.panel).inner_margin(Margin::symmetric(10, 4))).show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(RichText::new("HISTORY").font(theme::strong(11.0)).color(pal.text_weak));
                    ui.add_space(12.0);
                    ui.label(
                        RichText::new("No changes yet. Every change to the draft, yours or an AI's, is listed here and can be undone.").color(pal.text_weak),
                    );
                });
            });
            return;
        }
        egui::Panel::bottom("history")
            .resizable(true)
            .default_size(170.0)
            .size_range(110.0..=420.0)
            .frame(Frame::new().fill(pal.panel).inner_margin(Margin { left: 10, right: 10, top: 6, bottom: 4 }))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("HISTORY").font(theme::strong(11.0)).color(pal.text_weak));
                    ui.add_space(12.0);
                    ui.checkbox(&mut self.history_this_table, "This table only");
                });
                ui.add_space(2.0);
                let items: Vec<_> = self
                    .model
                    .history
                    .iter()
                    .rev()
                    .filter(|h| !self.history_this_table || active.as_deref() == Some(h.rec.change.table.as_str()))
                    .take(500)
                    .collect();
                if items.is_empty() {
                    ui.label(
                        RichText::new("No changes yet. Every change to the draft, yours or an AI's, is listed here and can be undone.").color(pal.text_weak),
                    );
                    return;
                }
                ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    egui::Grid::new("history").num_columns(7).striped(true).spacing([14.0, 4.0]).min_col_width(0.0).show(ui, |ui| {
                        for h in &items {
                            let undone = h.rec.reverted_by.is_some();
                            let ink = if undone { pal.text_weak } else { pal.text };
                            let t = self.model.tables.get(&h.rec.change.table);
                            ui.label(RichText::new(clock(h.at_ms)).color(pal.text_weak));
                            let who = self.model.who(h.rec.client, self.me);
                            let mut who_txt = RichText::new(&who).color(ink);
                            if self.model.is_automated(h.rec.client) {
                                who_txt = RichText::new(format!("{who} (AI)")).color(ink);
                            }
                            ui.label(who_txt);
                            let name = t.map_or(h.rec.change.table.clone(), |t| t.name.clone());
                            if ui.link(RichText::new(name).color(ink)).clicked() {
                                actions.push(Action::Open { table: h.rec.change.table.clone(), cells: Some(h.rec.change.cells) });
                            }
                            let what = match (&h.op, h.rec.reverts) {
                                (Some(op), _) => patina_core::capitalized(&op.to_string()),
                                (None, Some(_)) if self.model.is_undo(h.rec.seq) => "Undo".into(),
                                (None, Some(_)) => "Redo".into(),
                                (None, None) => "Change".into(),
                            };
                            let what = if undone { format!("{what} (undone)") } else { what };
                            ui.label(RichText::new(what).color(ink));
                            ui.label(RichText::new(t.map_or(String::new(), |t| describe(t, &h.rec.change.cells))).color(pal.text_weak));
                            let reason = match (&h.rec.rationale, &h.rec.prediction) {
                                _ if h.op.is_none() => String::new(),
                                (r, Some(p)) if !r.is_empty() => format!("{r} — expects: {p}"),
                                (r, _) => r.clone(),
                            };
                            let short: String = reason.chars().take(110).collect();
                            let l = ui.label(RichText::new(if short.len() < reason.len() { format!("{short}…") } else { short }).color(pal.text_weak));
                            if reason.chars().count() > 110 {
                                l.on_hover_text(&reason);
                            }
                            if !undone && !self.model.is_undo(h.rec.seq) {
                                if ui.small_button("Undo").on_hover_text("Put these cells back as they were before this change").clicked() {
                                    actions.push(Action::Revert(h.rec.seq));
                                }
                            } else {
                                ui.label("");
                            }
                            ui.end_row();
                        }
                    });
                });
            });
    }
}

fn tree_row(ui: &mut Ui, pal: &Palette, t: &Table, active: bool, modified: usize, base: &str) -> egui::Response {
    let h = 26.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
    let fill = if active {
        theme::lerp(pal.panel, pal.accent, 0.22)
    } else if resp.hovered() {
        pal.surface
    } else {
        Color32::TRANSPARENT
    };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(4), fill);
    if active {
        p.rect_stroke(rect, CornerRadius::same(4), Stroke::new(1.0, theme::lerp(pal.panel, pal.accent, 0.5)), StrokeKind::Inside);
    }
    let dims = format!("{}×{}", t.rows(), t.cols());
    let right = p.text(rect.right_center() - vec2(8.0, 0.0), egui::Align2::RIGHT_CENTER, dims, theme::body(11.5), pal.text_weak);
    // The name stops short of the size (and the changed mark), cut with an ellipsis.
    let room = right.left() - rect.left() - 8.0 - if modified > 0 { 20.0 } else { 8.0 };
    let name = gauge::one_line(ui, &t.name, theme::body(13.0), pal.text, room.max(10.0));
    p.galley(egui::pos2(rect.left() + 8.0, rect.center().y - name.size().y / 2.0), name, pal.text);
    if modified > 0 {
        p.circle_filled(egui::pos2(right.left() - 10.0, rect.center().y), 3.5, pal.modified);
    }
    let who = format!("{}\n{}", t.name, t.id);
    resp.on_hover_text(if modified > 0 { format!("{who}\n{modified} cells differ from {base}") } else { who })
}

pub(super) fn props(ui: &mut Ui, pal: &Palette, rows: &[(&str, String)]) {
    egui::Grid::new(ui.next_auto_id()).num_columns(2).spacing([12.0, 5.0]).show(ui, |ui| {
        for (k, v) in rows {
            ui.label(RichText::new(*k).color(pal.text_weak));
            ui.add(egui::Label::new(RichText::new(v).color(pal.text)).wrap());
            ui.end_row();
        }
    });
}
