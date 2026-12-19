//! How a standard table is written in a project: TOML, one row per line, so a change to one
//! cell is a change to one line.

use patina_session::Table;
use serde::Deserialize;

/// Decimals that identify any value on `step`'s grid exactly once snapped back.
fn decimals(step: f64) -> usize {
    ((-step.abs().log10()).ceil() + 2.0).clamp(0.0, 12.0) as usize
}

fn num(v: f64, decimals: Option<usize>) -> String {
    let s = match decimals {
        Some(d) => {
            let s = format!("{v:.d$}");
            if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
        }
        None => format!("{v}"),
    };
    if s == "-0" { "0".into() } else { s }
}

fn list(values: &[f64], decimals: Option<usize>) -> String {
    let parts: Vec<String> = values.iter().map(|v| num(*v, decimals)).collect();
    format!("[{}]", parts.join(", "))
}

fn axis_label(a: &patina_session::Axis) -> String {
    if a.unit.is_empty() { a.name.to_lowercase() } else { format!("{} ({})", a.name.to_lowercase(), a.unit) }
}

/// The file for `t`, whose id is the standard table id.
pub(crate) fn write(t: &Table) -> String {
    // The finest step among the values (a reciprocal grid's steps differ from value to value).
    let d = t.grid.map(|g| decimals(t.values.iter().map(|v| g.step_near(*v)).fold(g.scale.abs(), f64::min)));
    let cells: Vec<String> = t.values.iter().map(|v| num(*v, d)).collect();
    let width = cells.iter().map(String::len).max().unwrap_or(1);
    let mut out = String::new();
    out.push_str(&format!("# {} ({})\n", t.name, t.unit));
    match &t.y {
        Some(y) => out.push_str(&format!("# Rows: {}. Columns: {}.\n", axis_label(y), axis_label(&t.x))),
        None => out.push_str(&format!("# Columns: {}.\n", axis_label(&t.x))),
    }
    out.push_str(&format!("table = \"{}\"\n", t.id));
    out.push_str(&format!("unit = \"{}\"\n", t.unit));
    out.push_str(&format!("x = {}\n", list(&t.x.breakpoints, Some(6))));
    if let Some(y) = &t.y {
        out.push_str(&format!("y = {}\n", list(&y.breakpoints, Some(6))));
    }
    out.push_str("values = [\n");
    for r in 0..t.rows() {
        let row: Vec<String> = (0..t.cols()).map(|c| format!("{:>width$}", cells[r * t.cols() + c])).collect();
        out.push_str(&format!("  [{}],\n", row.join(", ")));
    }
    out.push_str("]\n");
    out
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    table: String,
    unit: String,
    x: Vec<f64>,
    y: Option<Vec<f64>>,
    values: Vec<Vec<f64>>,
}

fn same_axis(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-6 * x.abs().max(y.abs()).max(1.0))
}

/// Read a table file onto `base` (the stock table, which supplies everything but the values).
pub(crate) fn read(text: &str, base: &Table) -> Result<Table, String> {
    let raw: RawFile = toml::from_str(text).map_err(|e| e.to_string().trim_end().to_string())?;
    if raw.table != base.id {
        return Err(format!("the file holds {}, not {}", raw.table, base.id));
    }
    if raw.unit != base.unit {
        return Err(format!("{}: values are in {}, expected {}", base.id, raw.unit, base.unit));
    }
    let y_ok = match (&raw.y, &base.y) {
        (Some(a), Some(b)) => same_axis(a, &b.breakpoints),
        (None, None) => true,
        _ => false,
    };
    if !same_axis(&raw.x, &base.x.breakpoints) || !y_ok {
        return Err(format!("{}: the breakpoints differ from the controller's", base.id));
    }
    if raw.values.len() != base.rows() || raw.values.iter().any(|r| r.len() != base.cols()) {
        return Err(format!("{}: expected {} rows of {} values", base.id, base.rows(), base.cols()));
    }
    let mut t = base.clone();
    t.values = raw.values.into_iter().flatten().map(|v| t.snap(v)).collect();
    Ok(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!(decimals(0.1), 3);
        assert_eq!(decimals(1.0), 2);
        assert_eq!(num(1.70000000001, Some(3)), "1.7");
        assert_eq!(num(1700.0, Some(2)), "1700");
        assert_eq!(num(-0.0001, Some(3)), "0");
        assert_eq!(num(0.1 / 14.7 * 122.0, Some(decimals(0.1 / 14.7))), "0.82993");
    }
}
