//! The view beside a table's grid: a 3D surface for 2-D tables, a line graph for 1-D ones.
//! Both follow the grid's selection, and clicking a point selects its cell.

use eframe::egui::{Align2, Color32, CornerRadius, Mesh, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2};
use patina_session::{Cells, Table};

use crate::{
    grid::{TableTab, axis_title, fmt_num},
    model::{OperatingPoint, decimals, nice_ticks},
    theme::{self, Palette},
};

/// Camera for the 3D view.
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub yaw: f32,
    pub pitch: f32,
    pub zoom: f32,
}

impl Default for View {
    fn default() -> Self {
        Self { yaw: 0.55, pitch: 0.55, zoom: 1.0 }
    }
}

/// Show the right view for the table in `rect`, with the operating point when there is one.
pub fn show(ui: &mut Ui, rect: Rect, t: &Table, orig: Option<&[f64]>, tab: &mut TableTab, pal: &Palette, live: Option<OperatingPoint>) {
    if t.rows() >= 2 && t.cols() >= 2 {
        surface(ui, rect, t, orig.filter(|_| tab.compare), tab, pal, live);
    } else {
        graph(ui, rect, t, orig, tab, pal, live);
    }
}

/// The normalised (−1..1) position of a fractional breakpoint index.
fn norm_at(b: &[f64], i: f32) -> f32 {
    let (lo, hi) = (b[0], b[b.len() - 1]);
    if hi == lo {
        return 0.0;
    }
    let i0 = (i.floor() as usize).min(b.len() - 1);
    let i1 = (i0 + 1).min(b.len() - 1);
    let v = b[i0] + (b[i1] - b[i0]) * i.fract() as f64;
    (2.0 * (v - lo) / (hi - lo) - 1.0) as f32
}

fn frame(ui: &Ui, rect: Rect, pal: &Palette) {
    ui.painter().rect(rect, CornerRadius::same(4), pal.editor, Stroke::new(1.0, pal.border), StrokeKind::Inside);
}

/// With `diff` (the compared version's values), quads are coloured by the change at their
/// corners instead of by height: unchanged ones grey.
fn surface(ui: &mut Ui, rect: Rect, t: &Table, diff: Option<&[f64]>, tab: &mut TableTab, pal: &Palette, live: Option<OperatingPoint>) {
    let resp = ui.interact(rect, ui.scope_id().with(("surface", &t.id)), Sense::click_and_drag());
    frame(ui, rect, pal);
    let v = &mut tab.view;
    if resp.dragged() {
        let d = resp.drag_delta();
        v.yaw -= d.x * 0.01;
        v.pitch = (v.pitch + d.y * 0.01).clamp(0.08, 1.45);
    }
    if resp.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll != 0.0 {
            v.zoom = (v.zoom * (1.0 + scroll * 0.0015)).clamp(0.4, 3.0);
        }
    }
    if resp.double_clicked() {
        *v = View::default();
    }
    let view = *v;
    let Some(y_axis) = &t.y else { return };
    let (nr, nc) = (t.rows(), t.cols());
    let norm = |b: &[f64], i: usize| {
        let (lo, hi) = (b[0], b[b.len() - 1]);
        if hi > lo { (2.0 * (b[i] - lo) / (hi - lo) - 1.0) as f32 } else { 0.0 }
    };
    let lo = t.values.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = t.values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    // The height scale runs over round numbers that cover the values.
    let ticks = nice_ticks(lo, hi, 5);
    let (z0, z1) = (ticks[0], ticks[ticks.len() - 1]);
    let zspan = if z1 - z0 > 1e-12 { z1 - z0 } else { 1.0 };
    let height = 1.2_f32;
    let zof = |val: f64| ((val - z0) / zspan) as f32 * height;
    let (sy, cy) = view.yaw.sin_cos();
    let (sp, cp) = view.pitch.sin_cos();
    // World: x across the columns, y along the rows (away from the viewer at yaw 0), z up.
    // `unit` gives (right, up, depth) before scaling; larger depth is farther away.
    let unit = |x: f32, y: f32, z: f32| -> (f32, f32, f32) {
        let x1 = x * cy - y * sy;
        let y1 = x * sy + y * cy;
        let zc = z - height / 2.0;
        (x1, zc * cp + y1 * sp, y1 * cp - zc * sp)
    };
    // Fit the box (with room for the labels around its floor) to the frame.
    let (mut x0, mut x1, mut u0, mut u1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
    for (x, y, z) in [
        (-1.5, -1.5, 0.0),
        (1.5, -1.5, 0.0),
        (1.5, 1.5, 0.0),
        (-1.5, 1.5, 0.0),
        (-1.0, -1.0, height),
        (1.0, -1.0, height),
        (1.0, 1.0, height),
        (-1.0, 1.0, height),
    ] {
        let (r, u, _) = unit(x, y, z);
        (x0, x1, u0, u1) = (x0.min(r), x1.max(r), u0.min(u), u1.max(u));
    }
    let plot = rect.shrink2(vec2(48.0, 30.0));
    let scale = (plot.width() / (x1 - x0)).min(plot.height() / (u1 - u0)) * view.zoom;
    let centre = plot.center() - vec2((x0 + x1) / 2.0, -(u0 + u1) / 2.0) * scale;
    let project = |x: f32, y: f32, z: f32| -> (Pos2, f32) {
        let (r, u, d) = unit(x, y, z);
        (pos2(centre.x + r * scale, centre.y - u * scale), d)
    };
    let world = |r: usize, c: usize| [norm(&t.x.breakpoints, c), norm(&y_axis.breakpoints, r), zof(t.values[r * nc + c])];
    let pt = |r: usize, c: usize| {
        let [x, y, z] = world(r, c);
        project(x, y, z)
    };
    let painter = ui.painter_at(rect);
    let faint = Stroke::new(1.0, theme::lerp(pal.editor, pal.border, 0.7));
    let wall_fill = theme::lerp(pal.editor, pal.surface, 0.45);

    // The two back walls and the floor, with the height scale drawn on the walls.
    let depth_at = |x: f32, y: f32| project(x, y, 0.0).1;
    let xw = if depth_at(1.0, 0.0) > depth_at(-1.0, 0.0) { 1.0 } else { -1.0 };
    let yw = if depth_at(0.0, 1.0) > depth_at(0.0, -1.0) { 1.0 } else { -1.0 };
    let quad = |a: [f32; 3], b: [f32; 3], c: [f32; 3], d: [f32; 3]| [a, b, c, d].map(|p| project(p[0], p[1], p[2]).0).to_vec();
    let floor = quad([-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [1.0, 1.0, 0.0], [-1.0, 1.0, 0.0]);
    painter.add(Shape::convex_polygon(floor, wall_fill, faint));
    painter.add(Shape::convex_polygon(quad([xw, -1.0, 0.0], [xw, 1.0, 0.0], [xw, 1.0, height], [xw, -1.0, height]), wall_fill, faint));
    painter.add(Shape::convex_polygon(quad([-1.0, yw, 0.0], [1.0, yw, 0.0], [1.0, yw, height], [-1.0, yw, height]), wall_fill, faint));
    for i in 1..4 {
        let f = i as f32 / 4.0 * 2.0 - 1.0;
        painter.line_segment([project(f, -1.0, 0.0).0, project(f, 1.0, 0.0).0], faint);
        painter.line_segment([project(-1.0, f, 0.0).0, project(1.0, f, 0.0).0], faint);
    }
    // Height labels go on whichever outer edge of the back walls is further left on screen.
    let edges = [(xw, -yw), (-xw, yw)];
    let (ex, ey) = if project(edges[0].0, edges[0].1, 0.0).0.x < project(edges[1].0, edges[1].1, 0.0).0.x { edges[0] } else { edges[1] };
    let td = decimals(ticks.iter().copied(), 2);
    for tv in &ticks {
        let z = zof(*tv);
        painter.add(Shape::line(vec![project(ex, ey, z).0, project(xw, yw, z).0, project(-ex, -ey, z).0], faint));
        let at = project(ex, ey, z).0;
        painter.text(at - vec2(10.0, 0.0), Align2::RIGHT_CENTER, format!("{tv:.td$}"), theme::body(11.0), pal.text_weak);
    }

    // Quads, back to front, shaded by height and by how they face the light.
    let mut quads: Vec<(f32, usize, usize)> = Vec::with_capacity((nr - 1) * (nc - 1));
    for r in 0..nr - 1 {
        for c in 0..nc - 1 {
            let d = [pt(r, c), pt(r, c + 1), pt(r + 1, c + 1), pt(r + 1, c)].iter().map(|p| p.1).sum::<f32>() / 4.0;
            quads.push((d, r, c));
        }
    }
    quads.sort_by(|a, b| b.0.total_cmp(&a.0));
    let light = {
        let l = [-0.35_f32, -0.55, 0.76];
        let n = (l[0] * l[0] + l[1] * l[1] + l[2] * l[2]).sqrt();
        l.map(|x| x / n)
    };
    let deep = theme::lerp(pal.accent, Color32::BLACK, if pal.dark { 0.62 } else { 0.35 });
    let bright = theme::lerp(pal.accent, Color32::WHITE, if pal.dark { 0.38 } else { 0.25 });
    let edge = Stroke::new(0.8, if pal.dark { Color32::from_black_alpha(110) } else { Color32::from_white_alpha(170) });
    let max_delta = diff.map_or(0.0, |o| t.values.iter().zip(o).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max));
    let neutral = theme::lerp(pal.editor, pal.text_weak, 0.35);
    for (_, r, c) in quads {
        let w = [world(r, c), world(r, c + 1), world(r + 1, c + 1), world(r + 1, c)];
        let corners: Vec<Pos2> = w.iter().map(|p| project(p[0], p[1], p[2]).0).collect();
        let a = [w[2][0] - w[0][0], w[2][1] - w[0][1], w[2][2] - w[0][2]];
        let b = [w[3][0] - w[1][0], w[3][1] - w[1][1], w[3][2] - w[1][2]];
        let mut n = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        if n[2] < 0.0 {
            n = n.map(|x| -x);
        }
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-6);
        let lit = ((n[0] * light[0] + n[1] * light[1] + n[2] * light[2]) / len).max(0.0);
        let level = (w.iter().map(|p| p[2]).sum::<f32>() / 4.0 / height).clamp(0.0, 1.0);
        let base = match diff {
            Some(o) => {
                let cells = [(r, c), (r, c + 1), (r + 1, c + 1), (r + 1, c)];
                let deltas: Vec<f64> = cells.iter().map(|(r, c)| t.values[r * nc + c] - o[r * nc + c]).collect();
                // The largest change at any corner, so a single changed cell shows.
                let d = deltas.iter().copied().fold(0.0, |m: f64, x| if x.abs() > m.abs() { x } else { m });
                if max_delta > 0.0 && d.abs() > 1e-9 { pal.change((d / max_delta) as f32).unwrap_or(neutral) } else { neutral }
            }
            None => theme::lerp(deep, bright, level),
        };
        let shade = 0.62 + 0.38 * lit;
        let colour = Color32::from_rgb((base.r() as f32 * shade) as u8, (base.g() as f32 * shade) as u8, (base.b() as f32 * shade) as u8);
        let mut mesh = Mesh::default();
        for p in &corners {
            mesh.colored_vertex(*p, colour);
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        painter.add(Shape::mesh(mesh));
        painter.add(Shape::closed_line(corners, edge));
    }

    // Selected cells as points on the surface.
    if let Some(s) = tab.sel {
        for r in s.row..s.row + s.rows {
            for c in s.col..s.col + s.cols {
                painter.circle(pt(r, c).0, 3.5, pal.accent, Stroke::new(1.5, pal.editor));
            }
        }
    }

    // The operating point: a drop line from the floor and a marker on the surface.
    if let Some(op) = live {
        let row = op.row.unwrap_or(0.0);
        let (x, y) = (norm_at(&t.x.breakpoints, op.col), norm_at(&y_axis.breakpoints, row));
        let (floor, _) = project(x, y, 0.0);
        let (top, _) = project(x, y, zof(op.output));
        painter.line_segment([floor, top], Stroke::new(1.5, pal.text));
        painter.circle_filled(floor, 2.5, pal.text);
        painter.circle(top, 5.5, pal.text, Stroke::new(1.5, Color32::from_black_alpha(200)));
    }

    // Breakpoint labels and axis titles along the two front edges.
    let every = |n: usize| (n as f32 / 5.0).ceil().max(1.0) as usize;
    let xd = decimals(t.x.breakpoints.iter().copied(), 2);
    let yd = decimals(y_axis.breakpoints.iter().copied(), 2);
    let k = every(nc);
    for c in (0..nc).filter(|c| c % k == 0 || *c == nc - 1) {
        let p = project(norm(&t.x.breakpoints, c), -yw * 1.12, 0.0).0;
        painter.text(p, Align2::CENTER_CENTER, format!("{:.xd$}", t.x.breakpoints[c]), theme::body(11.0), pal.text_weak);
    }
    let k = every(nr);
    for r in (0..nr).filter(|r| r % k == 0 || *r == nr - 1) {
        let p = project(-xw * 1.12, norm(&y_axis.breakpoints, r), 0.0).0;
        painter.text(p, Align2::CENTER_CENTER, format!("{:.yd$}", y_axis.breakpoints[r]), theme::body(11.0), pal.text_weak);
    }
    painter.text(project(0.0, -yw * 1.5, 0.0).0, Align2::CENTER_CENTER, axis_title(&t.x), theme::strong(11.5), pal.text_weak);
    painter.text(project(-xw * 1.5, 0.0, 0.0).0, Align2::CENTER_CENTER, axis_title(y_axis), theme::strong(11.5), pal.text_weak);
    let d = decimals(t.values.iter().copied(), 2);
    painter.text(
        rect.left_top() + vec2(10.0, 8.0),
        Align2::LEFT_TOP,
        format!("{} ({}) · {lo:.d$} to {hi:.d$}", t.name, t.unit),
        theme::body(11.5),
        pal.text_weak,
    );
    painter.text(
        rect.left_bottom() + vec2(10.0, -8.0),
        Align2::LEFT_BOTTOM,
        "Drag to turn · scroll to zoom · double-click to reset",
        theme::body(11.0),
        pal.text_weak,
    );

    // Hover and click on the nearest point.
    if let Some(m) = resp.hover_pos() {
        let mut best: Option<(f32, usize, usize)> = None;
        for r in 0..nr {
            for c in 0..nc {
                let dist = pt(r, c).0.distance(m);
                if dist < 12.0 && best.is_none_or(|b| dist < b.0) {
                    best = Some((dist, r, c));
                }
            }
        }
        if let Some((_, r, c)) = best {
            painter.circle_stroke(pt(r, c).0, 5.5, Stroke::new(1.5, pal.text));
            if resp.clicked() {
                tab.select(Some(Cells::cell(r, c)));
            }
            resp.on_hover_text_at_pointer(format!(
                "{} {:.xd$} {}\n{} {:.yd$} {}\n{} {}",
                t.x.name,
                t.x.breakpoints[c],
                t.x.unit,
                y_axis.name,
                y_axis.breakpoints[r],
                y_axis.unit,
                fmt_num(t.values[r * nc + c]),
                t.unit
            ));
        }
    }
}

fn graph(ui: &mut Ui, rect: Rect, t: &Table, orig: Option<&[f64]>, tab: &mut TableTab, pal: &Palette, live: Option<OperatingPoint>) {
    let resp = ui.interact(rect, ui.scope_id().with(("graph", &t.id)), Sense::click());
    frame(ui, rect, pal);
    let painter = ui.painter_at(rect);
    let xs = &t.x.breakpoints;
    let n = xs.len().min(t.values.len());
    if n == 0 {
        return;
    }
    let changed = orig.is_some_and(|o| o.iter().zip(&t.values).any(|(a, b)| (a - b).abs() > 1e-9));
    let mut all: Vec<f64> = t.values.clone();
    if changed {
        all.extend(orig.unwrap_or_default());
    }
    let lo = all.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = all.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let ticks = nice_ticks(lo, hi, 5);
    let (y0, y1) = (ticks[0], ticks[ticks.len() - 1]);
    let tick_d = decimals(ticks.iter().copied(), 2);
    let plot = Rect::from_min_max(rect.min + vec2(62.0, 30.0), rect.max - vec2(18.0, 40.0));
    let (x0, x1) = (xs[0], xs[n - 1]);
    let px = |x: f64| plot.left() + if x1 > x0 { ((x - x0) / (x1 - x0)) as f32 * plot.width() } else { plot.width() / 2.0 };
    let py = |v: f64| plot.bottom() - if y1 > y0 { ((v - y0) / (y1 - y0)) as f32 * plot.height() } else { plot.height() / 2.0 };

    for v in &ticks {
        painter.hline(plot.x_range(), py(*v), Stroke::new(1.0, pal.border));
        painter.text(pos2(plot.left() - 8.0, py(*v)), Align2::RIGHT_CENTER, format!("{v:.tick_d$}"), theme::body(11.5), pal.text_weak);
    }
    let xd = decimals(xs.iter().copied(), 2);
    for x in &xs[..n] {
        painter.text(pos2(px(*x), plot.bottom() + 6.0), Align2::CENTER_TOP, format!("{x:.xd$}"), theme::body(11.5), pal.text_weak);
    }
    painter.text(pos2(plot.center().x, rect.bottom() - 8.0), Align2::CENTER_BOTTOM, axis_title(&t.x), theme::body(11.5), pal.text_weak);
    painter.text(rect.left_top() + vec2(10.0, 8.0), Align2::LEFT_TOP, format!("{} ({})", t.name, t.unit), theme::body(11.5), pal.text_weak);

    if changed {
        if let Some(o) = orig {
            let pts: Vec<Pos2> = (0..n).map(|i| pos2(px(xs[i]), py(o[i]))).collect();
            painter.extend(Shape::dashed_line(&pts, Stroke::new(1.5, pal.text_weak), 5.0, 4.0));
        }
        // Key, top right.
        let k = pos2(rect.right() - 160.0, rect.top() + 14.0);
        painter.line_segment([k, k + vec2(18.0, 0.0)], Stroke::new(2.0, pal.accent));
        painter.text(k + vec2(24.0, 0.0), Align2::LEFT_CENTER, "Current", theme::body(11.5), pal.text);
        let k2 = k + vec2(84.0, 0.0);
        painter.extend(Shape::dashed_line(&[k2, k2 + vec2(18.0, 0.0)], Stroke::new(1.5, pal.text_weak), 5.0, 4.0));
        painter.text(k2 + vec2(24.0, 0.0), Align2::LEFT_CENTER, "Original", theme::body(11.5), pal.text);
    }
    let pts: Vec<Pos2> = (0..n).map(|i| pos2(px(xs[i]), py(t.values[i]))).collect();
    painter.add(Shape::line(pts.clone(), Stroke::new(2.0, pal.accent)));
    let sel_col = |c: usize| tab.sel.is_some_and(|s| c >= s.col && c < s.col + s.cols);
    for (i, p) in pts.iter().enumerate() {
        if sel_col(i) {
            painter.circle(*p, 5.0, pal.accent, Stroke::new(2.0, pal.editor));
        } else {
            painter.circle(*p, 3.5, pal.editor, Stroke::new(2.0, pal.accent));
        }
    }

    if let Some(op) = live {
        let x = plot.left() + (norm_at(&xs[..n], op.col) + 1.0) / 2.0 * plot.width();
        painter.vline(x, plot.y_range(), Stroke::new(1.5, pal.text));
        painter.circle(pos2(x, py(op.output)), 5.5, pal.text, Stroke::new(1.5, Color32::from_black_alpha(200)));
    }

    if let Some(m) = resp.hover_pos() {
        let i = (0..n).min_by(|a, b| (pts[*a].x - m.x).abs().total_cmp(&(pts[*b].x - m.x).abs())).unwrap_or(0);
        painter.vline(pts[i].x, plot.y_range(), Stroke::new(1.0, pal.text_weak));
        if resp.clicked() {
            tab.select(Some(Cells::cell(0, i)));
        }
        let mut s = format!("{} {:.xd$} {}\n{} {}", t.x.name, xs[i], t.x.unit, fmt_num(t.values[i]), t.unit);
        if let Some(o) = orig.filter(|_| changed) {
            s.push_str(&format!("\nOriginal {} {}", fmt_num(o[i]), t.unit));
        }
        resp.on_hover_text_at_pointer(s);
    }
}
