//! The dock's tabs: a table editor (toolbar, live readings, grid, and the view beside it), a scan
//! tool, or a log.

use eframe::egui::{self, Frame, Key, Margin, RichText, ScrollArea, Sense, TextEdit, Ui, vec2};
use egui_dock::TabViewer;
use patina_session::{ClientId, Op, Table};

use super::{Action, Pane};
use crate::{
    gauge,
    grid::{self, TableTab, parse_num},
    model::{Model, OperatingPoint, Readings, operating_point},
    surface,
    theme::Palette,
};

/// One table editor tab: toolbar, grid, and the view beside it.
pub(super) struct Tabs<'a> {
    pub(super) model: &'a Model,
    pub(super) pal: &'a Palette,
    pub(super) me: ClientId,
    /// Live readings by quantity, from a connected vehicle.
    pub(super) live: &'a Readings,
    pub(super) actions: &'a mut Vec<Action>,
}

impl TabViewer for Tabs<'_> {
    type Tab = Pane;

    fn title(&mut self, tab: &mut Pane) -> egui::WidgetText {
        match tab {
            Pane::Table(tab) => self.model.tables.get(&tab.id).map_or(tab.id.clone(), |t| t.name.clone()).into(),
            Pane::Scan(_) => "Scan".into(),
            Pane::Log(l) => l.title().into(),
        }
    }

    fn id(&mut self, tab: &mut Pane) -> egui::Id {
        match tab {
            Pane::Table(tab) => egui::Id::unique(("table-tab", &tab.id)),
            Pane::Scan(s) => egui::Id::unique(("scan-tab", s.tab_id())),
            Pane::Log(l) => egui::Id::unique(("log-tab", l.tab_id())),
        }
    }

    fn ui(&mut self, ui: &mut Ui, tab: &mut Pane) {
        let pal = *self.pal;
        let tab = match tab {
            Pane::Scan(s) => {
                s.ui(ui, &pal);
                return;
            }
            Pane::Log(l) => {
                l.ui(ui, &pal);
                return;
            }
            Pane::Table(t) => t,
        };
        let Some(t) = self.model.tables.get(&tab.id) else {
            ui.label("This table is no longer in the draft.");
            return;
        };
        let orig = self.model.original(&t.id);
        let op = operating_point(t, self.live);
        Frame::new().inner_margin(Margin { left: 12, right: 12, top: 8, bottom: 8 }).show(ui, |ui| {
            toolbar(ui, t, tab, &pal, self.model.base(), self.actions);
            ui.add_space(6.0);
            if let Some(op) = op {
                live_strip(ui, t, &op, &pal);
                ui.add_space(6.0);
            }
            let avail = ui.available_size();
            // The view beside the grid needs this much room to be worth showing there.
            const VIEW_MIN: f32 = 420.0;
            let natural = grid::Layout::new(ui, t, orig, 1.0).size();
            if !tab.show_view {
                let view = grid::View { scale: grid::Layout::fit(ui, t, orig, avail - vec2(14.0, 14.0)), live: op };
                ScrollArea::both().id_salt("grid").auto_shrink([false, false]).show(ui, |ui| {
                    grid::show(ui, t, self.model, tab, &pal, &view, self.me, self.actions);
                });
            } else if avail.x >= natural.x * 0.85 + VIEW_MIN {
                // Side by side: the grid takes up to 60 % of the width, the view the rest.
                let room = vec2((avail.x - VIEW_MIN).min(avail.x * 0.6), avail.y) - vec2(14.0, 14.0);
                let view = grid::View { scale: grid::Layout::fit(ui, t, orig, room), live: op };
                let gw = grid::Layout::new(ui, t, orig, view.scale).size().x.min(room.x) + 14.0;
                ui.horizontal_top(|ui| {
                    ui.allocate_ui(vec2(gw, avail.y), |ui| {
                        ScrollArea::both().id_salt("grid").auto_shrink([true, false]).show(ui, |ui| {
                            grid::show(ui, t, self.model, tab, &pal, &view, self.me, self.actions);
                        });
                    });
                    ui.add_space(4.0);
                    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), avail.y), Sense::hover());
                    surface::show(ui, rect, t, orig, tab, &pal, op);
                });
            } else {
                // Stacked: the grid above, the view below.
                let room = vec2(avail.x, avail.y * 0.55) - vec2(14.0, 14.0);
                let view = grid::View { scale: grid::Layout::fit(ui, t, orig, room), live: op };
                let gh = grid::Layout::new(ui, t, orig, view.scale).size().y.min(room.y) + 14.0;
                ui.allocate_ui(vec2(avail.x, gh), |ui| {
                    ScrollArea::both().id_salt("grid").auto_shrink([false, true]).show(ui, |ui| {
                        grid::show(ui, t, self.model, tab, &pal, &view, self.me, self.actions);
                    });
                });
                ui.add_space(6.0);
                let h = ui.available_height().max(160.0);
                let (rect, _) = ui.allocate_exact_size(vec2(avail.x, h), Sense::hover());
                surface::show(ui, rect, t, orig, tab, &pal, op);
            }
        });
    }
}

/// The readings that place the engine on this table, and the table's value there: the axes'
/// live values and the interpolated output.
fn live_strip(ui: &mut Ui, t: &Table, op: &OperatingPoint, pal: &Palette) {
    let size = vec2(168.0, 58.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let axis = |ui: &mut Ui, a: &patina_session::Axis, v: f64| {
            let tile = gauge::Tile { label: &a.name, unit: &a.unit, value: gauge::value_text(v, gauge::decimals_for(v)), ink: pal.text, history: None };
            gauge::tile(ui, size, pal, &tile);
        };
        axis(ui, &t.x, op.x);
        if let (Some(a), Some(v)) = (&t.y, op.y) {
            axis(ui, a, v);
        }
        let d = crate::model::decimals(t.values.iter().copied(), 3).max(1);
        let out = gauge::Tile { label: "Table output", unit: &t.unit, value: gauge::value_text(op.output, d), ink: pal.text, history: None };
        gauge::tile(ui, size, pal, &out).on_hover_text("The table's value at the operating point, interpolated between the cells around it");
    });
}

fn toolbar(ui: &mut Ui, t: &Table, tab: &mut TableTab, pal: &Palette, base: &str, actions: &mut Vec<Action>) {
    let has_sel = tab.sel.is_some();
    let edit = |actions: &mut Vec<Action>, tab: &TableTab, op: Op| {
        if let Some(cells) = tab.sel {
            actions.push(Action::Edit { table: t.id.clone(), cells, op });
        }
    };
    let field =
        |ui: &mut Ui, s: &mut String, w: f32, hint: &str| ui.add(TextEdit::singleline(s).desired_width(w).hint_text(hint).align(egui::Align2::RIGHT_CENTER));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let r = field(ui, &mut tab.value, 64.0, "value");
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if ui.add_enabled(has_sel, egui::Button::new("Set")).on_hover_text("Set the selected cells to this value").clicked() || (enter && has_sel) {
            match parse_num(&tab.value) {
                Some(v) => edit(actions, tab, Op::Fill { value: v }),
                None => actions.push(Action::Error("enter a value to set".into())),
            }
        }
        ui.add_space(8.0);
        ui.separator();
        ui.label(RichText::new("Step").color(pal.text_weak));
        field(ui, &mut tab.step, 52.0, "step");
        let step = parse_num(&tab.step);
        if ui.add_enabled(has_sel, egui::Button::new(" − ")).on_hover_text("Subtract the step (−)").clicked() {
            if let Some(s) = step {
                edit(actions, tab, Op::Add { delta: -s })
            }
        }
        if ui.add_enabled(has_sel, egui::Button::new(" + ")).on_hover_text("Add the step (+)").clicked() {
            if let Some(s) = step {
                edit(actions, tab, Op::Add { delta: s })
            }
        }
        ui.add_space(8.0);
        ui.separator();
        field(ui, &mut tab.pct, 36.0, "%");
        ui.label(RichText::new("%").color(pal.text_weak));
        let pct = parse_num(&tab.pct);
        if ui.add_enabled(has_sel, egui::Button::new("−%")).on_hover_text("Scale down by this percentage").clicked() {
            if let Some(p) = pct {
                edit(actions, tab, Op::Scale { factor: 1.0 - p / 100.0 })
            }
        }
        if ui.add_enabled(has_sel, egui::Button::new("+%")).on_hover_text("Scale up by this percentage").clicked() {
            if let Some(p) = pct {
                edit(actions, tab, Op::Scale { factor: 1.0 + p / 100.0 })
            }
        }
        ui.add_space(8.0);
        ui.separator();
        let wide = tab.sel.is_some_and(|s| s.cols >= 3);
        let tall = tab.sel.is_some_and(|s| s.rows >= 3);
        if ui.add_enabled(wide, egui::Button::new("Interpolate ↔")).on_hover_text("Straight line across each row of the selection (H)").clicked() {
            edit(actions, tab, Op::Interpolate { direction: patina_session::Direction::Horizontal });
        }
        if t.y.is_some()
            && ui.add_enabled(tall, egui::Button::new("Interpolate ↕")).on_hover_text("Straight line down each column of the selection (V)").clicked()
        {
            edit(actions, tab, Op::Interpolate { direction: patina_session::Direction::Vertical });
        }
        if ui.add_enabled(has_sel, egui::Button::new("Smooth")).on_hover_text("Average each cell with its neighbours (S)").clicked() {
            edit(actions, tab, Op::Smooth { passes: 1 });
        }
        ui.add_space(8.0);
        ui.separator();
        toggle(ui, &mut tab.colour, "Colour").on_hover_text("Shade cells by value");
        toggle(ui, &mut tab.compare, "Compare").on_hover_text(format!("Colour and label cells by their change from {base}"));
        let view = if t.y.is_some() { "3D" } else { "Graph" };
        toggle(ui, &mut tab.show_view, view).on_hover_text("Show the table as a surface or graph beside the grid");
        // What typing will do.
        if !tab.entry.is_empty() {
            ui.add_space(8.0);
            let n = tab.sel.map_or(0, |s| s.len());
            ui.label(RichText::new(format!("Enter sets {n} cell{} to {} · Esc cancels", if n == 1 { "" } else { "s" }, tab.entry)).color(pal.accent));
        }
    });
}

/// An on/off button that looks like a button either way.
fn toggle(ui: &mut Ui, on: &mut bool, text: &str) -> egui::Response {
    let r = ui.add(egui::Button::new(text).selected(*on));
    if r.clicked() {
        *on = !*on;
    }
    r
}
