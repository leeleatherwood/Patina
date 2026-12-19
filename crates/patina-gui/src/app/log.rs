//! The log tab: a recorded drive played back. One lane per channel on a shared time axis, a
//! cursor through all of them with each channel's value at it, an overview of the whole log
//! along the bottom, and play / pause at a chosen speed.
//!
//! The cursor is the log's "now": while a log is open and no vehicle is streaming, tables show
//! the operating point at the cursor, as they do for a live vehicle.
//!
//! It reads MDF 4 logs (`.mf4`, the scan tool's and other tools'), each channel with its own
//! sample times and, in Patina's logs, the quantity it measures; and the scan tool's older CSV
//! logs: a `time_ms` column, then one column per PID named "Name (unit)". A channel without a
//! quantity whose name is a standard PID's is matched to the quantity that PID measures
//! (`patina_obd::pid::quantity`).

use std::{
    path::{Path, PathBuf},
    time::Instant,
};

use eframe::egui::{self, Align2, CornerRadius, Pos2, Rect, RichText, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2};

use crate::{
    gauge,
    model::Readings,
    theme::{self, Palette},
};

/// One recorded channel.
struct Channel {
    name: String,
    unit: String,
    /// What it measures: the log's own word, or a standard PID's by name.
    quantity: Option<&'static str>,
    /// Seconds from the log's first sample, rising.
    time: Vec<f64>,
    values: Vec<f64>,
    lo: f64,
    hi: f64,
    shown: bool,
}

pub struct LogTab {
    id: u64,
    path: PathBuf,
    channels: Vec<Channel>,
    /// The last sample's time.
    end: f64,
    cursor: f64,
    /// The span of time the lanes show.
    view: (f64, f64),
    playing: bool,
    speed: f64,
    last_frame: Option<Instant>,
}

/// Playback speeds offered.
const SPEEDS: [f64; 6] = [0.25, 0.5, 1.0, 2.0, 4.0, 8.0];

impl LogTab {
    /// Read a log: MDF 4 by its extension (`.mf4`, `.mdf`), CSV otherwise.
    pub fn open(path: &Path) -> Result<Self, String> {
        let mdf = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("mf4") || e.eq_ignore_ascii_case("mdf"));
        let mut channels = if mdf { Self::read_mdf(path)? } else { Self::read_csv(path)? };
        channels.retain(|c| !c.values.is_empty());
        for ch in &mut channels {
            ch.lo = ch.values.iter().copied().fold(f64::INFINITY, f64::min);
            ch.hi = ch.values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            if ch.quantity.is_none() {
                ch.quantity = patina_obd::pid::PIDS.iter().find(|p| p.name == ch.name).and_then(|p| patina_obd::pid::quantity(p.id)).map(|q| q.name());
            }
        }
        let end = channels.iter().filter_map(|c| c.time.last()).fold(0.0, |a: f64, &b| a.max(b));
        if channels.is_empty() || end <= 0.0 {
            return Err("the log has fewer than two samples".into());
        }
        // Show what places the engine on a table first, then the rest, six in all.
        let mut order: Vec<usize> = (0..channels.len()).collect();
        order.sort_by_key(|&i| channels[i].quantity.is_none());
        for &i in order.iter().take(6) {
            channels[i].shown = true;
        }
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        Ok(Self {
            id: COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            path: path.to_path_buf(),
            channels,
            end,
            cursor: 0.0,
            view: (0.0, end.min(30.0).max(end / 10.0)),
            playing: false,
            speed: 1.0,
            last_frame: None,
        })
    }

    fn channel(name: String, unit: String, quantity: Option<&'static str>, time: Vec<f64>, values: Vec<f64>) -> Channel {
        Channel { name, unit, quantity, time, values, lo: 0.0, hi: 0.0, shown: false }
    }

    fn read_mdf(path: &Path) -> Result<Vec<Channel>, String> {
        let series = patina_log::read_signals(path)?;
        Ok(series.into_iter().map(|s| Self::channel(s.name, s.unit, s.quantity.map(|q| q.name()), s.time, s.values)).collect())
    }

    fn read_csv(path: &Path) -> Result<Vec<Channel>, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let mut lines = text.lines().filter(|l| !l.trim().is_empty());
        let header: Vec<&str> = lines.next().ok_or("the log is empty")?.split(',').map(str::trim).collect();
        let ms = match header.first().map(|h| h.to_ascii_lowercase()) {
            Some(h) if h.starts_with("time") => h.contains("ms"),
            _ => return Err("the first column must be the time (time_ms or time_s)".into()),
        };
        let mut channels: Vec<Channel> = header[1..]
            .iter()
            .map(|h| {
                let (name, unit) = match h.rfind(" (") {
                    Some(i) if h.ends_with(')') => (h[..i].to_string(), h[i + 2..h.len() - 1].to_string()),
                    _ => (h.to_string(), String::new()),
                };
                Self::channel(name, unit, None, Vec::new(), Vec::new())
            })
            .collect();
        let mut t0 = None;
        for line in lines {
            let mut cells = line.split(',').map(str::trim);
            let Some(t) = cells.next().and_then(|t| t.parse::<f64>().ok()) else { continue };
            let t = if ms { t / 1000.0 } else { t };
            let t = t - *t0.get_or_insert(t);
            for ch in &mut channels {
                if let Some(v) = cells.next().and_then(|c| c.parse::<f64>().ok()).filter(|v| v.is_finite()) {
                    ch.time.push(t);
                    ch.values.push(v);
                }
            }
        }
        Ok(channels)
    }

    pub fn tab_id(&self) -> u64 {
        self.id
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn title(&self) -> String {
        self.path.file_name().map_or_else(|| "Log".into(), |n| n.to_string_lossy().into_owned())
    }

    fn end(&self) -> f64 {
        self.end
    }

    /// A channel's value at time `t`, interpolated between the samples around it.
    fn at(ch: &Channel, t: f64) -> f64 {
        let i = ch.time.partition_point(|&x| x <= t);
        if i == 0 {
            return ch.values[0];
        }
        if i >= ch.time.len() {
            return ch.values[ch.time.len() - 1];
        }
        let (t0, t1, v0, v1) = (ch.time[i - 1], ch.time[i], ch.values[i - 1], ch.values[i]);
        if t1 <= t0 {
            return v0;
        }
        v0 + (v1 - v0) * (t - t0) / (t1 - t0)
    }

    pub fn playing(&self) -> bool {
        self.playing
    }

    /// Add the values at the cursor to `into`, by quantity, where `into` has none yet.
    pub fn readings(&self, into: &mut Readings) {
        for ch in &self.channels {
            if let Some(q) = ch.quantity {
                let v = Self::at(ch, self.cursor);
                if v.is_finite() {
                    into.entry(q).or_insert(v);
                }
            }
        }
    }

    /// Move the cursor, keeping it in view.
    fn seek(&mut self, t: f64) {
        self.cursor = t.clamp(0.0, self.end());
        let span = self.view.1 - self.view.0;
        if self.cursor < self.view.0 || self.cursor > self.view.1 {
            let start = (self.cursor - span * 0.1).clamp(0.0, (self.end() - span).max(0.0));
            self.view = (start, start + span);
        }
    }

    /// Move the cursor on by the time since the last frame, while playing; called every frame
    /// for every log, shown or not, so the tables keep following. True while playing.
    pub fn tick(&mut self) -> bool {
        if !self.playing {
            self.last_frame = None;
            return false;
        }
        let now = Instant::now();
        if let Some(last) = self.last_frame {
            let t = self.cursor + now.duration_since(last).as_secs_f64() * self.speed;
            if t >= self.end() {
                self.playing = false;
            }
            self.seek(t);
        }
        self.last_frame = Some(now);
        self.playing
    }

    pub fn ui(&mut self, ui: &mut Ui, pal: &Palette) {
        egui::Frame::new().inner_margin(egui::Margin { left: 12, right: 12, top: 8, bottom: 8 }).show(ui, |ui| {
            self.transport(ui, pal);
            ui.add_space(6.0);
            let avail = ui.available_size();
            let overview_h = 46.0;
            let (lanes, _) = ui.allocate_exact_size(vec2(avail.x, (avail.y - overview_h - 8.0).max(80.0)), Sense::hover());
            self.lanes(ui, lanes, pal);
            ui.add_space(8.0);
            let (overview, _) = ui.allocate_exact_size(vec2(avail.x, overview_h), Sense::hover());
            self.overview(ui, overview, pal);
        });
    }

    fn transport(&mut self, ui: &mut Ui, pal: &Palette) {
        ui.horizontal(|ui| {
            if ui.button(if self.playing { "Pause" } else { "Play" }).on_hover_text("Space").clicked() {
                self.toggle_play();
            }
            if ui.button("Start").on_hover_text("Back to the start").clicked() {
                self.seek(0.0);
            }
            egui::ComboBox::from_id_salt(("log-speed", self.id)).width(70.0).selected_text(format!("{}×", self.speed)).show_ui(ui, |ui| {
                for s in SPEEDS {
                    ui.selectable_value(&mut self.speed, s, format!("{s}×"));
                }
            });
            ui.label(RichText::new(format!("{:.2} / {:.2} s", self.cursor, self.end())).monospace().color(pal.text));
            ui.separator();
            ui.menu_button("Channels…", |ui| {
                for ch in &mut self.channels {
                    let label = if ch.unit.is_empty() { ch.name.clone() } else { format!("{} ({})", ch.name, ch.unit) };
                    ui.checkbox(&mut ch.shown, label);
                }
            });
            ui.label(RichText::new("Click to move the cursor · scroll to zoom · drag the overview to move").color(pal.text_weak));
        });
        if ui.input(|i| i.key_pressed(egui::Key::Space)) && ui.memory(|m| m.focused().is_none()) {
            self.toggle_play();
        }
    }

    fn toggle_play(&mut self) {
        if !self.playing && self.cursor >= self.end() {
            self.seek(0.0);
        }
        self.playing = !self.playing;
    }

    /// The x of time `t` in `plot`, for the span `view`.
    fn x_of(plot: Rect, view: (f64, f64), t: f64) -> f32 {
        plot.left() + ((t - view.0) / (view.1 - view.0).max(1e-9)) as f32 * plot.width()
    }

    fn lanes(&mut self, ui: &mut Ui, rect: Rect, pal: &Palette) {
        let shown: Vec<usize> = (0..self.channels.len()).filter(|&i| self.channels[i].shown).collect();
        if shown.is_empty() {
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, "No channel shown: pick some under Channels…", theme::body(13.0), pal.text_weak);
            return;
        }
        let label_w = 170.0;
        let plot = Rect::from_min_max(pos2(rect.left() + label_w, rect.top()), pos2(rect.right(), rect.bottom() - 18.0));
        let resp = ui.interact(plot, ui.scope_id().with(("log-lanes", self.id)), Sense::click_and_drag());
        // Scroll to zoom around the pointer, click or drag to move the cursor.
        if let Some(m) = resp.hover_pos() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                let at = self.view.0 + (m.x - plot.left()) as f64 / plot.width() as f64 * (self.view.1 - self.view.0);
                let k = (1.0 - scroll as f64 * 0.002).clamp(0.5, 2.0);
                let span = ((self.view.1 - self.view.0) * k).clamp(0.5, self.end().max(0.5));
                let start = (at - (at - self.view.0) * span / (self.view.1 - self.view.0)).clamp(0.0, (self.end() - span).max(0.0));
                self.view = (start, start + span);
            }
        }
        if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.clicked() || resp.dragged()) {
            let t = self.view.0 + ((p.x - plot.left()) / plot.width()).clamp(0.0, 1.0) as f64 * (self.view.1 - self.view.0);
            self.cursor = t.clamp(0.0, self.end());
        }

        let painter = ui.painter_at(rect);
        let gap = 4.0;
        let h = (plot.height() - gap * (shown.len() as f32 - 1.0)) / shown.len() as f32;
        for (k, &i) in shown.iter().enumerate() {
            let top = plot.top() + k as f32 * (h + gap);
            let lane = Rect::from_min_max(pos2(plot.left(), top), pos2(plot.right(), top + h));
            let label = Rect::from_min_max(pos2(rect.left(), top), pos2(plot.left() - 6.0, top + h));
            painter.rect(lane, CornerRadius::same(3), pal.editor, Stroke::new(1.0, pal.border), StrokeKind::Inside);
            painter.rect(label, CornerRadius::same(3), pal.surface, Stroke::new(1.0, pal.border), StrokeKind::Inside);
            let ch = &self.channels[i];
            let name = gauge::one_line(ui, &ch.name, theme::body(11.5), pal.text_weak, label.width() - 16.0);
            painter.galley(label.left_top() + vec2(8.0, 5.0), name, pal.text_weak);
            let v = Self::at(ch, self.cursor);
            let d = gauge::decimals_for(v).min(crate::model::decimals(ch.values.iter().copied().take(200), 2));
            let size = (h * 0.38).clamp(12.0, 24.0);
            let value = painter.text(label.right_bottom() - vec2(8.0, 5.0), Align2::RIGHT_BOTTOM, gauge::value_text(v, d), theme::strong(size), pal.text);
            if !ch.unit.is_empty() && h >= 40.0 {
                painter.text(pos2(value.left() - 6.0, value.bottom() - 2.0), Align2::RIGHT_BOTTOM, &ch.unit, theme::body(11.0), pal.text_weak);
            }
            Self::trace(&painter, lane.shrink2(vec2(0.0, 4.0)), ch, self.view, pal.accent);
        }

        // Time ticks along the bottom.
        let ticks = crate::model::nice_ticks(self.view.0, self.view.1, 8);
        let td = crate::model::decimals(ticks.iter().copied(), 2);
        for t in ticks.iter().filter(|t| **t >= self.view.0 && **t <= self.view.1) {
            let x = Self::x_of(plot, self.view, *t);
            painter.vline(x, plot.y_range(), Stroke::new(1.0, theme::lerp(pal.editor, pal.border, 0.6)));
            // A label that would run off the right edge ends there instead.
            let align = if x > plot.right() - 16.0 { Align2::RIGHT_TOP } else { Align2::CENTER_TOP };
            painter.text(pos2(x, plot.bottom() + 3.0), align, format!("{t:.td$}"), theme::body(11.0), pal.text_weak);
        }
        // The cursor through every lane.
        let x = Self::x_of(plot, self.view, self.cursor);
        if plot.x_range().contains(x) {
            painter.vline(x, plot.y_range(), Stroke::new(1.5, pal.text));
        }
    }

    /// A channel's line inside `rect` over `view`: the lowest and highest value in each pixel
    /// column, so a long log draws quickly and loses no spike.
    fn trace(painter: &egui::Painter, rect: Rect, ch: &Channel, view: (f64, f64), ink: egui::Color32) {
        let span = if ch.hi - ch.lo > 1e-12 { ch.hi - ch.lo } else { 1.0 };
        let y = |v: f64| rect.bottom() - ((v - ch.lo) / span) as f32 * rect.height();
        let from = ch.time.partition_point(|&t| t < view.0).saturating_sub(1);
        let to = (ch.time.partition_point(|&t| t <= view.1) + 1).min(ch.time.len());
        let cols = rect.width().max(1.0) as usize;
        let mut pts: Vec<Pos2> = Vec::with_capacity(cols * 2);
        let mut bucket: Option<(usize, f64, f64)> = None;
        for i in from..to {
            let v = ch.values[i];
            let x = Self::x_of(rect, view, ch.time[i]);
            let col = ((x - rect.left()).max(0.0) as usize).min(cols);
            match &mut bucket {
                Some((c, lo, hi)) if *c == col => {
                    *lo = lo.min(v);
                    *hi = hi.max(v);
                }
                _ => {
                    if let Some((c, lo, hi)) = bucket.take() {
                        let bx = rect.left() + c as f32;
                        pts.push(pos2(bx, y(lo)));
                        if hi > lo {
                            pts.push(pos2(bx, y(hi)));
                        }
                    }
                    bucket = Some((col, v, v));
                }
            }
        }
        if let Some((c, lo, hi)) = bucket {
            let bx = rect.left() + c as f32;
            pts.push(pos2(bx, y(lo)));
            if hi > lo {
                pts.push(pos2(bx, y(hi)));
            }
        }
        if pts.len() >= 2 {
            painter.add(Shape::line(pts, Stroke::new(1.25, ink)));
        }
    }

    /// The whole log at a glance, with the span the lanes show and the cursor. Click or drag
    /// to move there.
    fn overview(&mut self, ui: &mut Ui, rect: Rect, pal: &Palette) {
        let resp = ui.interact(rect, ui.scope_id().with(("log-overview", self.id)), Sense::click_and_drag());
        if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.clicked() || resp.dragged()) {
            let t = ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0) as f64 * self.end();
            let span = self.view.1 - self.view.0;
            let start = (t - span / 2.0).clamp(0.0, (self.end() - span).max(0.0));
            self.view = (start, start + span);
            self.cursor = t;
        }
        let painter = ui.painter_at(rect);
        painter.rect(rect, CornerRadius::same(3), pal.surface, Stroke::new(1.0, pal.border), StrokeKind::Inside);
        let all = (0.0, self.end());
        if let Some(ch) = self.channels.iter().find(|c| c.shown) {
            Self::trace(&painter, rect.shrink2(vec2(0.0, 5.0)), ch, all, pal.text_weak);
        }
        let window = Rect::from_min_max(pos2(Self::x_of(rect, all, self.view.0), rect.top()), pos2(Self::x_of(rect, all, self.view.1), rect.bottom()));
        painter.rect(window, CornerRadius::same(2), pal.accent_fill, Stroke::new(1.0, pal.accent), StrokeKind::Inside);
        painter.vline(Self::x_of(rect, all, self.cursor), rect.y_range(), Stroke::new(1.5, pal.text));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_scan_tool_log_and_interpolates_at_the_cursor() {
        let dir = std::env::temp_dir().join(format!("patina-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("drive.csv");
        std::fs::write(&path, "time_ms,Engine speed (rpm),Coolant temp (°C)\n1000,800.0,80\n2000,1600.0,\n3000,2400.0,82\n").unwrap();
        let mut log = LogTab::open(&path).unwrap();
        assert_eq!(log.channels[0].time, [0.0, 1.0, 2.0]);
        assert_eq!(log.channels[0].quantity, Some("engine_speed"));
        assert_eq!(log.channels[1].quantity, None);
        log.seek(1.5);
        let mut r = Readings::new();
        log.readings(&mut r);
        assert_eq!(r.get("engine_speed"), Some(&2000.0));
        // The empty cell is no sample: coolant runs straight from 80 to 82.
        assert_eq!(log.channels[1].time, [0.0, 2.0]);
        assert_eq!(LogTab::at(&log.channels[1], 1.0), 81.0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn reads_an_mdf_log_with_its_quantities() {
        use patina_log::{Group, Layout, Signal, Writer};
        let dir = std::env::temp_dir().join(format!("patina-mf4-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("drive.mf4");
        let groups = vec![
            Group { name: "Engine speed".into(), signals: vec![Signal::of("Engine speed", patina_core::Quantity::EngineSpeed)] },
            Group { name: "Fuel pressure".into(), signals: vec![Signal::in_unit("Fuel pressure", "kPa")] },
        ];
        let file = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
        let mut w = Writer::new(file, std::time::SystemTime::now(), &Layout { can: false, groups }).unwrap();
        for i in 0..20 {
            // Each PID read at its own moment, as the scan tool reads them.
            w.record(0, i as f64 * 0.1, &[800.0 + 100.0 * i as f64]).unwrap();
            w.record(1, i as f64 * 0.1 + 0.05, &[300.0]).unwrap();
        }
        w.finish().unwrap();

        let mut log = LogTab::open(&path).unwrap();
        assert_eq!(log.channels.len(), 2);
        assert_eq!(log.channels[0].quantity, Some("engine_speed"));
        assert_eq!(log.channels[1].time[0], 0.05);
        assert!((log.end - 1.95).abs() < 1e-9);
        log.seek(0.25);
        let mut r = Readings::new();
        log.readings(&mut r);
        assert!((r["engine_speed"] - 1050.0).abs() < 1e-9);
        let _ = std::fs::remove_dir_all(dir);
    }
}
