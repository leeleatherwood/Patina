//! Live readings as big-number tiles: a label and unit along the top, the value large enough
//! to read at a glance, and its recent history as a line along the bottom. The scan tool shows
//! a wall of them; a table shows the readings that index it in a strip above its grid.

use std::{collections::VecDeque, sync::Arc};

use eframe::egui::{
    Align2, Color32, CornerRadius, FontId, Galley, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, pos2,
    text::{LayoutJob, TextWrapping},
    vec2,
};

use crate::theme::{self, Palette};

/// One tile's content.
pub struct Tile<'a> {
    pub label: &'a str,
    pub unit: &'a str,
    /// The value as text, already formatted ("—" when there is none yet).
    pub value: String,
    /// The colour of the value: the text colour, or `live` for the operating point.
    pub ink: Color32,
    /// Recent values, oldest first, drawn as a line along the bottom.
    pub history: Option<&'a VecDeque<f32>>,
}

/// Draw `tile` in a box of `size`.
pub fn tile(ui: &mut Ui, size: Vec2, pal: &Palette, tile: &Tile) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter_at(rect);
    p.rect(rect, CornerRadius::same(4), pal.surface, Stroke::new(1.0, pal.border), StrokeKind::Inside);
    let inner = rect.shrink2(vec2(10.0, 6.0));
    let small = theme::body(11.5);
    let unit = p.text(inner.right_top(), Align2::RIGHT_TOP, tile.unit, small.clone(), pal.text_weak);
    let label_room = (unit.left() - inner.left() - 8.0).max(20.0);
    p.galley(inner.left_top(), one_line(ui, tile.label, small, pal.text_weak, label_room), pal.text_weak);

    let spark_h = if tile.history.is_some() { (rect.height() * 0.2).clamp(10.0, 22.0) } else { 0.0 };
    let value_area = Rect::from_min_max(pos2(inner.left(), inner.top() + 14.0), pos2(inner.right(), inner.bottom() - spark_h));
    let size = (value_area.height() * 0.78).clamp(14.0, 40.0);
    p.text(value_area.right_center(), Align2::RIGHT_CENTER, &tile.value, theme::strong(size), tile.ink);

    if let Some(h) = tile.history {
        let line = Rect::from_min_max(pos2(inner.left(), inner.bottom() - spark_h + 2.0), inner.right_bottom());
        sparkline(ui, line, h, theme::lerp(pal.surface, pal.accent, 0.8), None);
    }
    resp
}

/// `text` on one line, cut with an ellipsis where it would pass `width`.
pub fn one_line(ui: &Ui, text: &str, font: FontId, ink: Color32, width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_string(), font, ink);
    job.wrap = TextWrapping::truncate_at_width(width);
    ui.painter().layout_job(job)
}

/// A value for a tile: `decimals` places, "—" when there is none.
pub fn value_text(v: f64, decimals: usize) -> String {
    if v.is_finite() { format!("{v:.decimals$}") } else { "—".into() }
}

/// Decimal places that suit a live reading of this size.
pub fn decimals_for(v: f64) -> usize {
    match v.abs() {
        x if x >= 100.0 => 0,
        x if x >= 10.0 => 1,
        _ => 2,
    }
}

/// Draw `hist` as a line inside `rect`, with an optional frame.
pub fn sparkline(ui: &Ui, rect: Rect, hist: &VecDeque<f32>, line: Color32, frame: Option<Color32>) {
    if let Some(f) = frame {
        ui.painter().rect_stroke(rect, CornerRadius::same(2), Stroke::new(1.0, f), StrokeKind::Inside);
    }
    if hist.len() < 2 {
        return;
    }
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for &v in hist {
        lo = lo.min(v);
        hi = hi.max(v);
    }
    let span = (hi - lo).max(1e-6);
    let n = hist.len();
    let pad = if frame.is_some() { 3.0 } else { 0.0 };
    let pts: Vec<Pos2> = hist
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let x = rect.left() + pad + (rect.width() - 2.0 * pad) * (i as f32 / (n - 1) as f32);
            let y = rect.bottom() - pad - (rect.height() - 2.0 * pad) * ((v - lo) / span);
            pos2(x, y)
        })
        .collect();
    ui.painter().add(Shape::line(pts, Stroke::new(1.25, line)));
}
