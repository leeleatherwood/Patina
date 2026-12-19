//! The table grid: a calibration table as an editable spreadsheet-like grid.
//!
//! Mouse: click, drag, Shift+click; click an axis header to take a whole row or column, the
//! corner to take everything. Keyboard (when the grid has focus): arrows move, Shift+arrows
//! extend, type a number and Enter to set the selection, + / − nudge by the step, H and V
//! interpolate across and down, S smooths, Ctrl+C / Ctrl+V copy and paste (tab-separated, so
//! spreadsheets work), Esc clears.

use std::f32::consts::FRAC_PI_2;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, Event, EventFilter, FontId, Key, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, epaint::TextShape, pos2, vec2,
};
use patina_session::{Cells, Direction, Op, Table};

use crate::{
    app::Action,
    model::{Model, decimals},
    theme::{self, Palette},
};

/// What the person is doing in one table's editor.
pub struct TableTab {
    pub id: String,
    pub sel: Option<Cells>,
    /// Where a selection started; Shift+click and Shift+arrows extend from here.
    pub anchor: Option<(usize, usize)>,
    /// The moving corner of the selection.
    pub cursor: Option<(usize, usize)>,
    drag: Drag,
    /// A number being typed into the grid.
    pub entry: String,
    pub value: String,
    pub step: String,
    pub pct: String,
    pub colour: bool,
    pub compare: bool,
    pub show_view: bool,
    pub view: crate::surface::View,
}

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    None,
    Cells,
    Rows,
    Cols,
}

impl TableTab {
    pub fn new(t: &Table) -> Self {
        Self {
            id: t.id.clone(),
            sel: None,
            anchor: None,
            cursor: None,
            drag: Drag::None,
            entry: String::new(),
            value: String::new(),
            step: fmt_num(crate::model::nice_step(t)),
            pct: "2".into(),
            colour: true,
            compare: false,
            show_view: true,
            view: crate::surface::View::default(),
        }
    }

    pub fn select(&mut self, cells: Option<Cells>) {
        self.sel = cells;
        self.anchor = cells.map(|c| (c.row, c.col));
        self.cursor = cells.map(|c| (c.row + c.rows - 1, c.col + c.cols - 1));
    }
}

/// A number without trailing zeros.
pub fn fmt_num(v: f64) -> String {
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

pub fn parse_num(s: &str) -> Option<f64> {
    let s = s.trim().replace(',', ".");
    s.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn rect_of(a: (usize, usize), b: (usize, usize)) -> Cells {
    Cells::rect(a.0.min(b.0), a.1.min(b.1), a.0.abs_diff(b.0) + 1, a.1.abs_diff(b.1) + 1)
}

fn contains(c: &Cells, r: usize, col: usize) -> bool {
    r >= c.row && r < c.row + c.rows && col >= c.col && col < c.col + c.cols
}

pub fn axis_title(a: &patina_session::Axis) -> String {
    if a.unit.is_empty() { a.name.clone() } else { format!("{} ({})", a.name, a.unit) }
}

/// Sizes of the grid's parts.
pub struct Layout {
    /// How much larger than its natural size the grid is drawn, to fill its area.
    pub scale: f32,
    pub cell: Vec2,
    pub gutter: f32,
    pub yhead: f32,
    pub title: f32,
    pub rows: usize,
    pub cols: usize,
    pub decimals: usize,
    pub x_decimals: usize,
    pub y_decimals: usize,
}

impl Layout {
    /// The grid at its natural size (`scale` 1), or larger or a little smaller to fill an
    /// area (see [`Layout::fit`]).
    pub fn new(ui: &Ui, t: &Table, orig: Option<&[f64]>, scale: f32) -> Self {
        // Show cells at the table's own precision (its original values'); the tooltip and the
        // properties give exact values.
        let d = match orig {
            Some(o) => decimals(o.iter().copied(), 3),
            None => decimals(t.values.iter().copied(), 3),
        };
        let xd = decimals(t.x.breakpoints.iter().copied(), 2);
        let yd = t.y.as_ref().map_or(0, |y| decimals(y.breakpoints.iter().copied(), 2));
        let font = cell_font(1.0);
        let width = |s: String, f: &FontId| ui.painter().layout_no_wrap(s, f.clone(), Color32::WHITE).size().x;
        let mut w: f32 = 0.0;
        let lo = t.values.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = t.values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        for v in [lo, hi, -(hi - lo).abs()] {
            w = w.max(width(format!("{v:.d$}"), &font));
        }
        for b in &t.x.breakpoints {
            w = w.max(width(format!("{b:.xd$}"), &head_font(1.0)));
        }
        let mut yh: f32 = width(t.unit.clone(), &head_font(1.0));
        if let Some(y) = &t.y {
            for b in &y.breakpoints {
                yh = yh.max(width(format!("{b:.yd$}"), &head_font(1.0)));
            }
        }
        let s = scale;
        Self {
            scale: s,
            cell: vec2(((w + 18.0).max(52.0) * s).round(), (24.0 * s).round()),
            gutter: if t.y.is_some() { 22.0 } else { 0.0 },
            yhead: ((yh + 18.0).max(44.0) * s).round(),
            title: 22.0,
            rows: t.rows(),
            cols: t.cols(),
            decimals: d,
            x_decimals: xd,
            y_decimals: yd,
        }
    }

    pub fn size(&self) -> Vec2 {
        vec2(self.gutter + self.yhead + self.cols as f32 * self.cell.x + 1.0, self.title + (self.rows as f32 + 1.0) * self.cell.y + 1.0)
    }

    /// The scale that fills `area` without scrolling: up to half as large again, and down to
    /// 85 % before the grid scrolls instead.
    pub fn fit(ui: &Ui, t: &Table, orig: Option<&[f64]>, area: Vec2) -> f32 {
        let natural = Self::new(ui, t, orig, 1.0);
        let n = natural.size();
        // Titles and gutters do not grow with the cells; leave them out of the ratio.
        let fixed = vec2(natural.gutter, natural.title);
        let s = ((area.x - fixed.x) / (n.x - fixed.x)).min((area.y - fixed.y) / (n.y - fixed.y));
        if s < 0.85 { 1.0 } else { s.min(1.5) }
    }
}

/// Text in the cells and headers grows with the grid, but not as fast.
fn cell_font(scale: f32) -> FontId {
    theme::body(13.0 * (1.0 + (scale - 1.0) * 0.5))
}
fn head_font(scale: f32) -> FontId {
    theme::strong(12.0 * (1.0 + (scale - 1.0) * 0.5))
}

enum Hit {
    Cell(usize, usize),
    Row(usize),
    Col(usize),
    All,
}

/// Draw the grid and handle its input. Returns the area it took.
#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &mut Ui,
    t: &Table,
    model: &Model,
    tab: &mut TableTab,
    pal: &Palette,
    view: &View,
    me: patina_session::ClientId,
    actions: &mut Vec<Action>,
) -> Rect {
    let orig = model.original(&t.id);
    let lay = Layout::new(ui, t, orig, view.scale);
    let (cell_font, head_font) = (cell_font(lay.scale), head_font(lay.scale));
    let (rect, resp) = ui.allocate_exact_size(lay.size(), Sense::click_and_drag());
    let origin = rect.min.round();
    let cells0 = pos2(origin.x + lay.gutter + lay.yhead, origin.y + lay.title + lay.cell.y);
    let (nr, nc) = (lay.rows, lay.cols);
    let cell_rect =
        |r: usize, c: usize| Rect::from_min_size(pos2(cells0.x + c as f32 * lay.cell.x, cells0.y + r as f32 * lay.cell.y), lay.cell - vec2(1.0, 1.0));
    let hit = |p: Pos2| -> Option<Hit> {
        let col = ((p.x - cells0.x) / lay.cell.x).floor();
        let row = ((p.y - cells0.y) / lay.cell.y).floor();
        let in_cols = col >= 0.0 && (col as usize) < nc;
        let in_rows = row >= 0.0 && (row as usize) < nr;
        let head_row = p.y >= cells0.y - lay.cell.y && p.y < cells0.y;
        let head_col = p.x >= cells0.x - lay.yhead && p.x < cells0.x;
        match (in_rows, in_cols) {
            (true, true) => Some(Hit::Cell(row as usize, col as usize)),
            (false, true) if head_row => Some(Hit::Col(col as usize)),
            (true, false) if head_col => Some(Hit::Row(row as usize)),
            (false, false) if head_row && head_col => Some(Hit::All),
            _ => None,
        }
    };
    let clamp_cell = |p: Pos2| -> (usize, usize) {
        let c = ((p.x - cells0.x) / lay.cell.x).floor().clamp(0.0, (nc - 1) as f32) as usize;
        let r = ((p.y - cells0.y) / lay.cell.y).floor().clamp(0.0, (nr - 1) as f32) as usize;
        (r, c)
    };

    // ---- mouse
    let before = tab.sel;
    let pressed = ui.input(|i| i.pointer.primary_pressed());
    let shift = ui.input(|i| i.modifiers.shift);
    if pressed && resp.hovered() {
        if let Some(p) = resp.interact_pointer_pos().or_else(|| ui.input(|i| i.pointer.interact_pos())) {
            resp.request_focus();
            tab.entry.clear();
            match hit(p) {
                Some(Hit::Cell(r, c)) => {
                    if !(shift && tab.anchor.is_some()) {
                        tab.anchor = Some((r, c));
                    }
                    tab.cursor = Some((r, c));
                    tab.drag = Drag::Cells;
                }
                Some(Hit::Col(c)) => {
                    let a = if shift { tab.anchor.map_or(c, |a| a.1) } else { c };
                    tab.anchor = Some((0, a));
                    tab.cursor = Some((nr - 1, c));
                    tab.drag = Drag::Cols;
                }
                Some(Hit::Row(r)) => {
                    let a = if shift { tab.anchor.map_or(r, |a| a.0) } else { r };
                    tab.anchor = Some((a, 0));
                    tab.cursor = Some((r, nc - 1));
                    tab.drag = Drag::Rows;
                }
                Some(Hit::All) => {
                    tab.anchor = Some((0, 0));
                    tab.cursor = Some((nr - 1, nc - 1));
                    tab.drag = Drag::None;
                }
                None => tab.drag = Drag::None,
            }
            if let (Some(a), Some(c)) = (tab.anchor, tab.cursor) {
                tab.sel = Some(rect_of(a, c));
            }
        }
    }
    if tab.drag != Drag::None && ui.input(|i| i.pointer.primary_down()) {
        if let Some(p) = ui.input(|i| i.pointer.interact_pos()) {
            let (r, c) = clamp_cell(p);
            tab.cursor = Some(match tab.drag {
                Drag::Cells => (r, c),
                Drag::Cols => (nr - 1, c),
                Drag::Rows => (r, nc - 1),
                Drag::None => (r, c),
            });
            if let (Some(a), Some(cur)) = (tab.anchor, tab.cursor) {
                tab.sel = Some(rect_of(a, cur));
            }
        }
    }
    if !ui.input(|i| i.pointer.primary_down()) {
        tab.drag = Drag::None;
    }

    // ---- keyboard
    if resp.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, EventFilter { tab: false, horizontal_arrows: true, vertical_arrows: true, escape: true }));
        let events = ui.input(|i| i.events.clone());
        for ev in events {
            keyboard(&ev, t, &lay, tab, actions);
        }
    }
    if tab.sel != before {
        actions.push(Action::Select { table: t.id.clone(), cells: tab.sel });
    }

    // ---- paint
    let p = ui.painter_at(rect.expand(1.0));
    let full =
        Rect::from_min_max(pos2(cells0.x - lay.yhead, cells0.y - lay.cell.y), pos2(cells0.x + nc as f32 * lay.cell.x, cells0.y + nr as f32 * lay.cell.y));
    p.rect_filled(full.expand(0.0), CornerRadius::ZERO, pal.border);

    let hover = resp.hover_pos().and_then(hit);
    let (hover_r, hover_c) = match hover {
        Some(Hit::Cell(r, c)) => (Some(r), Some(c)),
        Some(Hit::Row(r)) => (Some(r), None),
        Some(Hit::Col(c)) => (None, Some(c)),
        _ => (None, None),
    };
    let sel = tab.sel;
    let in_sel_col = |c: usize| sel.is_some_and(|s| c >= s.col && c < s.col + s.cols);
    let in_sel_row = |r: usize| sel.is_some_and(|s| r >= s.row && r < s.row + s.rows);
    // How near each breakpoint is to the operating point: 1 on it, 0 a breakpoint away.
    let near = |i: usize, at: Option<f32>| at.map_or(0.0, |a| (1.0 - (i as f32 - a).abs()).max(0.0));
    let live_col = view.live.map(|p| p.col);
    let live_row = view.live.and_then(|p| p.row);

    // Axis titles.
    p.text(
        pos2(cells0.x + nc as f32 * lay.cell.x / 2.0, origin.y + lay.title / 2.0),
        Align2::CENTER_CENTER,
        axis_title(&t.x),
        theme::strong(12.0),
        pal.text_weak,
    );
    if let Some(y) = &t.y {
        let galley = p.layout_no_wrap(axis_title(y), theme::strong(12.0), pal.text_weak);
        let (w, h) = (galley.size().x, galley.size().y);
        let mid = cells0.y + nr as f32 * lay.cell.y / 2.0;
        let pos = pos2(origin.x + (lay.gutter - h) / 2.0, mid + w / 2.0);
        p.add(Shape::Text(TextShape::new(pos, galley, pal.text_weak).with_angle(-FRAC_PI_2)));
    }

    // Corner: the table's unit.
    let corner = Rect::from_min_size(pos2(cells0.x - lay.yhead, cells0.y - lay.cell.y), lay.cell * vec2(0.0, 1.0) + vec2(lay.yhead - 1.0, -1.0));
    p.rect_filled(corner, CornerRadius::ZERO, pal.surface);
    // A 2-D table's unit sits in the corner; a 1-D table's labels its only row.
    if t.y.is_some() {
        p.text(corner.center(), Align2::CENTER_CENTER, &t.unit, theme::body(11.5), pal.text_weak);
    }

    // Headers.
    for (c, x) in t.x.breakpoints.iter().enumerate().take(nc) {
        let r = Rect::from_min_size(pos2(cells0.x + c as f32 * lay.cell.x, cells0.y - lay.cell.y), lay.cell - vec2(1.0, 1.0));
        let (fill, ink) = header_colours(pal, in_sel_col(c), hover_c == Some(c), near(c, live_col));
        p.rect_filled(r, CornerRadius::ZERO, fill);
        p.text(r.center(), Align2::CENTER_CENTER, format!("{:.*}", lay.x_decimals, x), head_font.clone(), ink);
    }
    for r in 0..nr {
        let rr = Rect::from_min_size(pos2(cells0.x - lay.yhead, cells0.y + r as f32 * lay.cell.y), vec2(lay.yhead - 1.0, lay.cell.y - 1.0));
        let (fill, ink) = header_colours(pal, in_sel_row(r), hover_r == Some(r), near(r, live_row));
        p.rect_filled(rr, CornerRadius::ZERO, fill);
        let label = t.y.as_ref().map_or_else(|| t.unit.clone(), |y| format!("{:.*}", lay.y_decimals, y.breakpoints[r]));
        p.text(rr.right_center() - vec2(8.0, 0.0), Align2::RIGHT_CENTER, label, head_font.clone(), ink);
    }

    // Cells.
    let lo = t.values.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = t.values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let span = if hi - lo > 1e-12 { hi - lo } else { 1.0 };
    let max_delta = orig.map_or(0.0, |o| t.values.iter().zip(o).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max));
    let d = lay.decimals;
    let mut texts = Vec::with_capacity(nr * nc);
    for r in 0..nr {
        for c in 0..nc {
            let i = r * nc + c;
            let v = t.values[i];
            let o = orig.map(|o| o[i]);
            let delta = o.map_or(0.0, |o| v - o);
            let changed = delta.abs() > 1e-9;
            let cr = cell_rect(r, c);
            let (fill, text, ink) = if tab.compare && o.is_some() {
                let f = pal.change(if max_delta > 0.0 { (delta / max_delta) as f32 } else { 0.0 }).unwrap_or(pal.editor);
                if changed {
                    (f, format!("{}{:.d$}", if delta > 0.0 { "+" } else { "−" }, delta.abs()), pal.text)
                } else {
                    (f, format!("{v:.d$}"), pal.text_weak)
                }
            } else {
                let f = if tab.colour { pal.value(((v - lo) / span) as f32) } else { pal.editor };
                (f, format!("{v:.d$}"), pal.text)
            };
            let selected = sel.is_some_and(|s| contains(&s, r, c));
            let fill = if selected { theme::lerp(fill, pal.accent, if pal.dark { 0.55 } else { 0.35 }) } else { fill };
            let ink = if selected && pal.dark { Color32::WHITE } else { ink };
            p.rect_filled(cr, CornerRadius::ZERO, fill);
            texts.push((cr.center(), text, ink));
            if changed && !tab.compare {
                let a = cr.left_top();
                p.add(Shape::convex_polygon(vec![a, a + vec2(7.0, 0.0), a + vec2(0.0, 7.0)], pal.modified, Stroke::NONE));
            }
            if hover_r == Some(r) && hover_c == Some(c) && tab.drag == Drag::None {
                p.rect_stroke(cr, CornerRadius::ZERO, Stroke::new(1.0, pal.text_weak), StrokeKind::Inside);
            }
        }
    }

    // The operating point: a crosshair through the grid and a ring where the engine is, under
    // the values so they stay readable.
    if let Some(op) = view.live {
        let x = cells0.x + (op.col + 0.5) * lay.cell.x;
        let y = op.row.map_or(cells0.y + nr as f32 * lay.cell.y / 2.0, |r| cells0.y + (r + 0.5) * lay.cell.y);
        let cells = Rect::from_min_max(cells0, pos2(cells0.x + nc as f32 * lay.cell.x, cells0.y + nr as f32 * lay.cell.y));
        let under = Stroke::new(3.5, Color32::from_black_alpha(if pal.dark { 150 } else { 60 }));
        let line = Stroke::new(1.5, pal.text);
        for s in [under, line] {
            p.vline(x, cells.y_range(), s);
            if op.row.is_some() {
                p.hline(cells.x_range(), y, s);
            }
        }
        let r = lay.cell.y * 0.42;
        p.circle_stroke(pos2(x, y), r, Stroke::new(4.0, Color32::from_black_alpha(if pal.dark { 150 } else { 60 })));
        p.circle_stroke(pos2(x, y), r, Stroke::new(2.0, pal.text));
    }
    for (at, text, ink) in texts {
        p.text(at, Align2::CENTER_CENTER, text, cell_font.clone(), ink);
    }

    // Selection.
    if let Some(s) = sel {
        let a = cell_rect(s.row, s.col);
        let b = cell_rect(s.row + s.rows - 1, s.col + s.cols - 1);
        let sr = Rect::from_min_max(a.min, b.max);
        p.rect_stroke(sr.expand(0.5), CornerRadius::ZERO, Stroke::new(2.0, pal.accent), StrokeKind::Outside);
        if let Some((ar, ac)) = tab.anchor.filter(|(ar, ac)| contains(&s, *ar, *ac)) {
            if s.rows * s.cols > 1 {
                p.rect_stroke(cell_rect(ar, ac), CornerRadius::ZERO, Stroke::new(1.0, pal.accent), StrokeKind::Inside);
            }
        }
    }

    // A number being typed.
    if let (false, Some((ar, ac))) = (tab.entry.is_empty(), tab.anchor) {
        let cr = cell_rect(ar, ac).expand(2.0);
        p.rect_filled(cr, CornerRadius::same(2), pal.editor);
        p.rect_stroke(cr, CornerRadius::same(2), Stroke::new(2.0, pal.accent), StrokeKind::Inside);
        let txt = p.text(cr.center(), Align2::CENTER_CENTER, &tab.entry, cell_font, pal.text);
        p.vline(txt.right() + 1.5, cr.shrink(5.0).y_range(), Stroke::new(1.0, pal.text));
    }

    // Tooltip.
    if tab.drag == Drag::None {
        if let Some(Hit::Cell(r, c)) = hover {
            resp.on_hover_ui_at_pointer(|ui| cell_tooltip(ui, t, model, r, c, &lay, pal, me));
        }
    }
    rect
}

/// A header cell's fill and text: selected, hovered, and how near the operating point it is.
fn header_colours(pal: &Palette, selected: bool, hovered: bool, live: f32) -> (Color32, Color32) {
    let fill = if selected {
        theme::lerp(pal.surface, pal.accent, 0.28)
    } else if hovered {
        pal.surface_hi
    } else {
        pal.surface
    };
    let fill = if live > 0.0 { theme::lerp(fill, pal.text, 0.18 * live) } else { fill };
    (fill, pal.text)
}

/// How the grid is drawn this frame, beyond the table and the person's selection.
pub struct View {
    /// From [`Layout::fit`].
    pub scale: f32,
    /// Where the engine is now, when a vehicle is connected.
    pub live: Option<crate::model::OperatingPoint>,
}

#[allow(clippy::too_many_arguments)]
fn cell_tooltip(ui: &mut Ui, t: &Table, model: &Model, r: usize, c: usize, lay: &Layout, pal: &Palette, me: patina_session::ClientId) {
    let i = r * t.cols() + c;
    let d = lay.decimals;
    let unit = |u: &str| if u.is_empty() { String::new() } else { format!(" {u}") };
    egui::Grid::new("cell-tip").num_columns(2).spacing([12.0, 2.0]).show(ui, |ui| {
        ui.label(egui::RichText::new(&t.x.name).color(pal.text_weak));
        ui.label(format!("{:.*}{}", lay.x_decimals, t.x.breakpoints[c], unit(&t.x.unit)));
        ui.end_row();
        if let Some(y) = &t.y {
            ui.label(egui::RichText::new(&y.name).color(pal.text_weak));
            ui.label(format!("{:.*}{}", lay.y_decimals, y.breakpoints[r], unit(&y.unit)));
            ui.end_row();
        }
        ui.label(egui::RichText::new("Value").color(pal.text_weak));
        ui.label(egui::RichText::new(format!("{}{}", fmt_num(t.values[i]), unit(&t.unit))).strong());
        ui.end_row();
        if let Some(o) = model.original(&t.id).map(|o| o[i]) {
            if (t.values[i] - o).abs() > 1e-9 {
                ui.label(egui::RichText::new(model.base()).color(pal.text_weak));
                ui.label(format!("{o:.d$}  ({:+.d$})", t.values[i] - o));
                ui.end_row();
            }
        }
        if let Some(seq) = model.last_change.get(&(t.id.clone(), i)) {
            if let Some(h) = model.history.iter().find(|h| h.rec.seq == *seq) {
                ui.label(egui::RichText::new("Changed by").color(pal.text_weak));
                ui.label(format!("{}, {}", model.who(h.rec.client, me), crate::app::clock(h.at_ms)));
                ui.end_row();
            }
        }
    });
}

fn keyboard(ev: &Event, t: &Table, lay: &Layout, tab: &mut TableTab, actions: &mut Vec<Action>) {
    let (nr, nc) = (lay.rows, lay.cols);
    let edit = |tab: &TableTab, actions: &mut Vec<Action>, op: Op| {
        if let Some(cells) = tab.sel {
            actions.push(Action::Edit { table: t.id.clone(), cells, op });
        }
    };
    match ev {
        Event::Key { key, pressed: true, modifiers, .. } => {
            let mv = match key {
                Key::ArrowUp => Some((-1i32, 0i32)),
                Key::ArrowDown => Some((1, 0)),
                Key::ArrowLeft => Some((0, -1)),
                Key::ArrowRight => Some((0, 1)),
                _ => None,
            };
            if let Some((dr, dc)) = mv {
                tab.entry.clear();
                let cur = tab.cursor.unwrap_or((0, 0));
                let next = ((cur.0 as i32 + dr).clamp(0, nr as i32 - 1) as usize, (cur.1 as i32 + dc).clamp(0, nc as i32 - 1) as usize);
                if tab.sel.is_none() {
                    tab.select(Some(Cells::cell(0, 0)));
                } else if modifiers.shift {
                    tab.cursor = Some(next);
                    tab.sel = Some(rect_of(tab.anchor.unwrap_or(next), next));
                } else {
                    tab.select(Some(Cells::cell(next.0, next.1)));
                }
                return;
            }
            match key {
                Key::Enter => {
                    if !tab.entry.is_empty() {
                        match parse_num(&tab.entry) {
                            Some(v) => edit(tab, actions, Op::Fill { value: v }),
                            None => actions.push(Action::Error(format!("'{}' is not a number", tab.entry))),
                        }
                        tab.entry.clear();
                    }
                }
                Key::Escape => {
                    if tab.entry.is_empty() {
                        tab.select(None);
                    } else {
                        tab.entry.clear();
                    }
                }
                Key::Backspace => {
                    tab.entry.pop();
                }
                Key::A if modifiers.command => {
                    tab.anchor = Some((0, 0));
                    tab.cursor = Some((nr - 1, nc - 1));
                    tab.sel = Some(Cells::rect(0, 0, nr, nc));
                }
                _ => {}
            }
        }
        Event::Text(s) => {
            for ch in s.chars() {
                let typing = !tab.entry.is_empty();
                match ch {
                    '0'..='9' | '.' | ',' => tab.entry.push(if ch == ',' { '.' } else { ch }),
                    '+' | '=' if !typing => {
                        if let Some(s) = parse_num(&tab.step) {
                            edit(tab, actions, Op::Add { delta: s });
                        }
                    }
                    '-' if !typing => {
                        if let Some(s) = parse_num(&tab.step) {
                            edit(tab, actions, Op::Add { delta: -s });
                        }
                    }
                    'h' | 'H' if !typing => edit(tab, actions, Op::Interpolate { direction: Direction::Horizontal }),
                    'v' | 'V' if !typing => edit(tab, actions, Op::Interpolate { direction: Direction::Vertical }),
                    's' | 'S' if !typing => edit(tab, actions, Op::Smooth { passes: 1 }),
                    _ => {}
                }
            }
        }
        Event::Copy => {
            if let Some(s) = tab.sel {
                let d = lay.decimals.max(1);
                let rows: Vec<String> = (s.row..s.row + s.rows)
                    .map(|r| (s.col..s.col + s.cols).map(|c| format!("{:.*}", d, t.values[r * nc + c])).collect::<Vec<_>>().join("\t"))
                    .collect();
                actions.push(Action::Copy(rows.join("\n")));
            }
        }
        Event::Paste(text) => paste(text, t, tab, actions),
        _ => {}
    }
}

/// One pasted line's fields: tab-separated (spreadsheets), else semicolons, else commas or
/// spaces.
fn split_row(l: &str) -> Vec<&str> {
    let parts: Vec<&str> = if l.contains('\t') {
        l.split('\t').collect()
    } else if l.contains(';') {
        l.split(';').collect()
    } else {
        l.split(|c: char| c == ',' || c.is_whitespace()).collect()
    };
    parts.into_iter().map(str::trim).filter(|x| !x.is_empty()).collect()
}

/// Paste rows of numbers (tab, comma or space separated). Fills the selection when the shapes
/// match; otherwise pastes from the selection's top-left cell.
fn paste(text: &str, t: &Table, tab: &mut TableTab, actions: &mut Vec<Action>) {
    let rows: Vec<Vec<f64>> = match text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| split_row(l).into_iter().map(|x| parse_num(x).ok_or(x.to_string())).collect::<Result<Vec<f64>, String>>())
        .collect::<Result<Vec<_>, String>>()
    {
        Ok(r) => r,
        Err(bad) => {
            actions.push(Action::Error(format!("cannot paste: '{bad}' is not a number")));
            return;
        }
    };
    let Some(sel) = tab.sel else {
        actions.push(Action::Error("select where to paste first".into()));
        return;
    };
    let (h, w) = (rows.len(), rows.first().map_or(0, Vec::len));
    if h == 0 || w == 0 || rows.iter().any(|r| r.len() != w) {
        actions.push(Action::Error("cannot paste: rows of different lengths".into()));
        return;
    }
    let cells = if (h, w) == (1, 1) {
        // One value: set the whole selection.
        actions.push(Action::Edit { table: t.id.clone(), cells: sel, op: Op::Fill { value: rows[0][0] } });
        return;
    } else {
        Cells::rect(sel.row, sel.col, h, w)
    };
    if cells.row + h > t.rows() || cells.col + w > t.cols() {
        actions.push(Action::Error(format!("cannot paste {h}×{w} values here: the table ends first")));
        return;
    }
    tab.select(Some(cells));
    actions.push(Action::Edit { table: t.id.clone(), cells, op: Op::Set { values: rows.into_iter().flatten().collect() } });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!(fmt_num(0.5), "0.5");
        assert_eq!(fmt_num(50.0), "50");
        assert_eq!(fmt_num(-0.0), "0");
        assert_eq!(parse_num(" 12,5 "), Some(12.5));
        assert_eq!(parse_num("x"), None);
    }

    #[test]
    fn pasted_rows() {
        assert_eq!(split_row("1.5\t2\t3"), ["1.5", "2", "3"]);
        assert_eq!(split_row("1,5;2"), ["1,5", "2"]);
        assert_eq!(split_row("1, 2 3"), ["1", "2", "3"]);
    }

    #[test]
    fn selection_rect() {
        let c = rect_of((3, 4), (1, 2));
        assert_eq!((c.row, c.col, c.rows, c.cols), (1, 2, 3, 3));
        assert!(contains(&c, 2, 3) && !contains(&c, 0, 3));
    }
}
