//! What the app shows, copied from the session when it changes (not every frame).

use std::collections::{BTreeMap, HashMap};

use patina_session::{ChangeRecord, ClientId, ClientInfo, ClientKind, EventKind, Op, Seq, Session, Table};

/// One entry in the history list.
#[derive(Clone, Debug)]
pub struct HistoryItem {
    pub rec: ChangeRecord,
    pub at_ms: u64,
    /// The operation, for edits (reverts have none).
    pub op: Option<Op>,
}

#[derive(Default)]
pub struct Model {
    pub seq: Seq,
    pub tables: BTreeMap<String, Table>,
    /// Values as loaded, per table: what "modified" and "compare" are measured against.
    pub original: HashMap<String, Vec<f64>>,
    /// What `original` is, for labels: "Stock", "Version 2", "Saved (version 3)".
    pub base_label: String,
    pub clients: BTreeMap<ClientId, ClientInfo>,
    pub history: Vec<HistoryItem>,
    /// Last change per table cell: (table, cell index) -> change seq.
    pub last_change: HashMap<(String, usize), Seq>,
}

impl Model {
    /// Bring the model up to date with the session; true if anything changed.
    pub fn refresh(&mut self, s: &Session) -> bool {
        let st = s.state();
        if st.last_seq == self.seq && self.seq != 0 {
            return false;
        }
        let new_events = s.events_since(self.seq);
        for e in new_events {
            match &e.kind {
                EventKind::TableLoaded { table } => {
                    self.original.entry(table.id.clone()).or_insert_with(|| table.values.clone());
                }
                EventKind::Edited { op, change, .. } => {
                    self.note_change(e.seq, e.at_ms, Some(op.clone()), change, st);
                }
                EventKind::Reverted { change, .. } => {
                    self.note_change(e.seq, e.at_ms, None, change, st);
                }
                _ => {}
            }
        }
        // Reverted-by links change after the fact: refresh the records.
        for h in &mut self.history {
            if let Some(r) = st.changes.get(&h.rec.seq) {
                h.rec = r.clone();
            }
        }
        self.tables = st.tables.clone();
        self.clients = st.clients.clone();
        self.seq = st.last_seq;
        true
    }

    fn note_change(&mut self, seq: Seq, at_ms: u64, op: Option<Op>, change: &patina_session::Change, st: &patina_session::State) {
        if let Some(t) = st.tables.get(&change.table) {
            for (r, c) in change.cells.indices() {
                self.last_change.insert((change.table.clone(), r * t.cols() + c), seq);
            }
        }
        if let Some(rec) = st.changes.get(&seq) {
            self.history.push(HistoryItem { rec: rec.clone(), at_ms, op });
        }
    }

    /// Measure "changed" and "compare" against these values from now on (the latest saved
    /// version of a project).
    pub fn set_baseline(&mut self, values: &HashMap<String, Vec<f64>>, label: &str) {
        for (id, v) in values {
            self.original.insert(id.clone(), v.clone());
        }
        self.base_label = label.to_string();
    }

    /// The baseline's name, or "Original" for loaded tables.
    pub fn base(&self) -> &str {
        if self.base_label.is_empty() { "Original" } else { &self.base_label }
    }

    pub fn original(&self, id: &str) -> Option<&[f64]> {
        self.original.get(id).map(Vec::as_slice)
    }

    /// Cells that differ from the loaded values.
    pub fn modified_cells(&self, t: &Table) -> usize {
        match self.original(&t.id) {
            Some(o) => t.values.iter().zip(o).filter(|(a, b)| (*a - *b).abs() > 1e-9).count(),
            None => 0,
        }
    }

    pub fn who(&self, id: ClientId, me: ClientId) -> String {
        if id == me {
            return "You".into();
        }
        match self.clients.get(&id) {
            Some(c) if c.kind == ClientKind::Engine => "Patina".into(),
            Some(c) => c.label.clone(),
            None => format!("client {}", id.0),
        }
    }

    pub fn is_automated(&self, id: ClientId) -> bool {
        self.clients.get(&id).is_some_and(|c| c.kind.is_automated())
    }

    /// AI and script clients connected now.
    pub fn connected_ai(&self) -> usize {
        self.clients.values().filter(|c| c.connected && c.kind.is_automated()).count()
    }

    /// Is this history entry an undo (a revert of a change), rather than a change or a redo?
    pub fn is_undo(&self, seq: Seq) -> bool {
        let mut undo = false;
        let mut at = self.history.iter().find(|h| h.rec.seq == seq).map(|h| &h.rec);
        while let Some(r) = at {
            match r.reverts {
                Some(of) => {
                    undo = !undo;
                    at = self.history.iter().find(|h| h.rec.seq == of).map(|h| &h.rec);
                }
                None => break,
            }
        }
        undo
    }
}

/// Decimal places that show every value in `values` exactly, up to `max`.
pub fn decimals(values: impl IntoIterator<Item = f64>, max: usize) -> usize {
    let mut d = 0;
    for v in values {
        while d < max && ((v * 10f64.powi(d as i32)).round() - v * 10f64.powi(d as i32)).abs() > 1e-6 {
            d += 1;
        }
        if d == max {
            break;
        }
    }
    d
}

/// A round step for nudging values: about 1 % of the table's limits (or values).
pub fn nice_step(t: &Table) -> f64 {
    let lo = t.min.unwrap_or_else(|| t.values.iter().copied().fold(f64::INFINITY, f64::min));
    let hi = t.max.unwrap_or_else(|| t.values.iter().copied().fold(f64::NEG_INFINITY, f64::max));
    let raw = ((hi - lo) / 100.0).abs();
    let raw = if raw > 0.0 && raw.is_finite() { raw } else { 0.1 };
    let p = 10f64.powf(raw.log10().floor());
    let m = raw / p;
    let k = if m < 1.5 {
        1.0
    } else if m < 3.5 {
        2.0
    } else if m < 7.5 {
        5.0
    } else {
        10.0
    };
    k * p
}

/// Round tick values covering lo..=hi, about `n` of them.
pub fn nice_ticks(mut lo: f64, mut hi: f64, n: usize) -> Vec<f64> {
    if (hi - lo).abs() < 1e-12 {
        lo -= 1.0;
        hi += 1.0;
    }
    let raw = (hi - lo) / (n.max(2) - 1) as f64;
    let p = 10f64.powf(raw.log10().floor());
    let m = raw / p;
    let step = if m <= 1.0 {
        1.0
    } else if m <= 2.0 {
        2.0
    } else if m <= 2.5 {
        2.5
    } else if m <= 5.0 {
        5.0
    } else {
        10.0
    } * p;
    let mut out = Vec::new();
    let mut v = (lo / step).floor() * step;
    while v <= hi + step * 0.5 {
        out.push((v / step).round() * step);
        v += step;
    }
    if out.last().is_some_and(|l| *l < hi) {
        out.push(out.last().unwrap_or(&0.0) + step);
    }
    out
}

/// Live readings from a connected vehicle, by quantity (`engine_speed`), each in the
/// quantity's canonical unit: what a table axis that names its quantity is indexed by.
pub type Readings = BTreeMap<&'static str, f64>;

/// Add what follows from the readings and is not among them: air mass per cylinder from the
/// air flow and engine speed, for an engine of `cylinders` (a four-stroke takes in once a
/// cylinder every two turns: mg/cyl = g/s × 1000 × 120 / (rpm × cylinders) [D]).
pub fn derive(r: &mut Readings, cylinders: Option<usize>) {
    if let (Some(cyl), Some(&flow), Some(&rpm)) = (cylinders, r.get("air_flow"), r.get("engine_speed")) {
        if rpm > 1.0 {
            r.entry("air_mass").or_insert(flow * 1000.0 * 120.0 / (rpm * cyl as f64));
        }
    }
}

/// Where the engine is on a table now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OperatingPoint {
    /// Fractional column (0 = first breakpoint), clamped to the table.
    pub col: f32,
    /// Fractional row, for a 2-D table.
    pub row: Option<f32>,
    /// The live values that index it.
    pub x: f64,
    pub y: Option<f64>,
    /// The table's value there, interpolated between the four (or two) cells around it.
    pub output: f64,
}

/// The operating point, when every axis of `t` names a quantity that `live` has.
pub fn operating_point(t: &Table, live: &Readings) -> Option<OperatingPoint> {
    let reading = |a: &patina_session::Axis| live.get(a.quantity.as_str()).copied().filter(|v| v.is_finite() && !a.quantity.is_empty());
    let x = reading(&t.x)?;
    let col = frac_index(&t.x.breakpoints, x)?;
    let (y, row) = match &t.y {
        Some(a) => {
            let y = reading(a)?;
            (Some(y), Some(frac_index(&a.breakpoints, y)?))
        }
        None => (None, None),
    };
    let nc = t.cols();
    let at = |r: usize, c: usize| t.values[r * nc + c];
    let lerp = |a: f64, b: f64, f: f32| a + (b - a) * f as f64;
    let (c0, fc) = (col.floor() as usize, col.fract());
    let c1 = (c0 + 1).min(nc - 1);
    let output = match row {
        Some(row) => {
            let (r0, fr) = (row.floor() as usize, row.fract());
            let r1 = (r0 + 1).min(t.rows() - 1);
            lerp(lerp(at(r0, c0), at(r0, c1), fc), lerp(at(r1, c0), at(r1, c1), fc), fr)
        }
        None => lerp(at(0, c0), at(0, c1), fc),
    };
    Some(OperatingPoint { col, row, x, y, output })
}

/// Where `v` falls among `bp` (rising or falling), as a fractional index clamped to the ends.
pub fn frac_index(bp: &[f64], v: f64) -> Option<f32> {
    let n = bp.len();
    if n == 0 || !v.is_finite() {
        return None;
    }
    if n == 1 {
        return Some(0.0);
    }
    let rising = bp[n - 1] >= bp[0];
    let key = |x: f64| if rising { x } else { -x };
    let v = key(v);
    if v <= key(bp[0]) {
        return Some(0.0);
    }
    if v >= key(bp[n - 1]) {
        return Some((n - 1) as f32);
    }
    let i = (0..n - 1).find(|&i| v <= key(bp[i + 1]))?;
    let (a, b) = (key(bp[i]), key(bp[i + 1]));
    Some(i as f32 + if b > a { ((v - a) / (b - a)) as f32 } else { 0.0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimals_and_steps() {
        assert_eq!(decimals([1.0, 2.0], 3), 0);
        assert_eq!(decimals([1.5, 2.0], 3), 1);
        assert_eq!(decimals([1.25, 0.1], 3), 2);
        assert_eq!(decimals([1.0 / 3.0], 2), 2);
        let t = Table::new("t", "t", "", patina_session::Axis::new("x", "", &[0.0, 1.0]), None, vec![0.0, 1.0]);
        let mut t = t;
        t.min = Some(-10.0);
        t.max = Some(50.0);
        assert_eq!(nice_step(&t), 0.5);
        t.min = Some(1000.0);
        t.max = Some(6200.0);
        assert_eq!(nice_step(&t), 50.0);
    }

    #[test]
    fn air_mass_follows_from_air_flow_and_speed() {
        // A V8 at 600 rpm taking in 6 g/s: 10 turns a second, 40 intakes, 150 mg each.
        let mut r = Readings::from([("air_flow", 6.0), ("engine_speed", 600.0)]);
        derive(&mut r, Some(8));
        assert_eq!(r["air_mass"], 150.0);
        // A reading of it is kept; without the cylinders or a turning engine, none.
        let mut given = Readings::from([("air_flow", 6.0), ("engine_speed", 600.0), ("air_mass", 99.0)]);
        derive(&mut given, Some(8));
        assert_eq!(given["air_mass"], 99.0);
        let mut stopped = Readings::from([("air_flow", 0.0), ("engine_speed", 0.0)]);
        derive(&mut stopped, Some(8));
        derive(&mut r, None);
        assert!(!stopped.contains_key("air_mass"));
    }

    #[test]
    fn operating_point_interpolates() {
        use patina_session::Axis;
        assert_eq!(frac_index(&[800.0, 1600.0, 2400.0], 2000.0), Some(1.5));
        assert_eq!(frac_index(&[800.0, 1600.0], 100.0), Some(0.0));
        assert_eq!(frac_index(&[800.0, 1600.0], 9000.0), Some(1.0));
        assert_eq!(frac_index(&[100.0, 50.0, 0.0], 75.0), Some(0.5));
        let x = Axis::new("Engine speed", "rpm", &[1000.0, 2000.0]).quantity("engine_speed");
        let y = Axis::new("Manifold pressure", "kPa", &[20.0, 100.0]).quantity("manifold_pressure");
        let t = Table::new("t", "t", "", x, Some(y), vec![0.0, 10.0, 20.0, 30.0]);
        let mut live = Readings::new();
        live.insert("engine_speed", 1500.0);
        assert_eq!(operating_point(&t, &live), None, "needs both axes");
        live.insert("manifold_pressure", 60.0);
        let p = operating_point(&t, &live).unwrap();
        assert_eq!((p.col, p.row, p.output), (0.5, Some(0.5), 15.0));
    }

    #[test]
    fn ticks_are_round_and_cover() {
        let t = nice_ticks(1388.0, 5912.0, 5);
        assert!(t[0] <= 1388.0 && *t.last().unwrap() >= 5912.0, "{t:?}");
        assert!(t.iter().all(|v| (v / 500.0).fract().abs() < 1e-9 || (v / 1000.0).fract().abs() < 1e-9), "{t:?}");
    }
}
