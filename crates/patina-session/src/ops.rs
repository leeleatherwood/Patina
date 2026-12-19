//! Edit operations. The GUI toolbar and the MCP tools use exactly these: the AI has no
//! operation a human lacks.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::table::{Cells, Table};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// Along each row, between the first and last selected column.
    Horizontal,
    /// Along each column, between the first and last selected row.
    Vertical,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Op {
    /// Replace with these values, row by row.
    Set { values: Vec<f64> },
    /// Set every cell to one value.
    Fill { value: f64 },
    /// Add a constant.
    Add { delta: f64 },
    /// Multiply (1.04 = +4 %).
    Scale { factor: f64 },
    /// Linear between the edge cells, by axis breakpoints.
    Interpolate { direction: Direction },
    /// Average each cell with its four neighbours, `passes` times (1–10).
    Smooth { passes: u32 },
}

impl fmt::Display for Op {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Op::Set { values } => write!(f, "set {} values", values.len()),
            Op::Fill { value } => write!(f, "fill {value}"),
            Op::Add { delta } => write!(f, "add {delta:+}"),
            Op::Scale { factor } => write!(f, "scale {:+.1} %", (factor - 1.0) * 100.0),
            Op::Interpolate { direction: Direction::Horizontal } => write!(f, "interpolate horizontally"),
            Op::Interpolate { direction: Direction::Vertical } => write!(f, "interpolate vertically"),
            Op::Smooth { passes } => write!(f, "smooth x{passes}"),
        }
    }
}

impl Op {
    /// The new values for `cells`, row by row, snapped to the table's storage grid. Refuses
    /// (never clamps) values outside the table's limits.
    pub fn apply(&self, table: &Table, cells: Cells) -> Result<Vec<f64>, String> {
        table.check_cells(cells)?;
        let before = table.read(cells);
        let after: Vec<f64> = match self {
            Op::Set { values } => {
                if values.len() != cells.len() {
                    return Err(format!("set: {} values for {} cells", values.len(), cells.len()));
                }
                values.clone()
            }
            Op::Fill { value } => vec![*value; cells.len()],
            Op::Add { delta } => before.iter().map(|v| v + delta).collect(),
            Op::Scale { factor } => before.iter().map(|v| v * factor).collect(),
            Op::Interpolate { direction } => interpolate(table, cells, *direction),
            Op::Smooth { passes } => smooth(table, cells, *passes)?,
        };
        let after: Vec<f64> = after.into_iter().map(|v| table.snap(v)).collect();
        for v in &after {
            table.check_value(*v)?;
        }
        Ok(after)
    }
}

fn interpolate(t: &Table, c: Cells, d: Direction) -> Vec<f64> {
    let mut out = t.read(c);
    match d {
        Direction::Horizontal => {
            let (c0, c1) = (c.col, c.col + c.cols - 1);
            if c1 == c0 {
                return out;
            }
            let bp = &t.x.breakpoints;
            for r in 0..c.rows {
                let row = c.row + r;
                let (v0, v1) = (t.get(row, c0), t.get(row, c1));
                for k in 0..c.cols {
                    let x = bp[c.col + k];
                    out[r * c.cols + k] = v0 + (v1 - v0) * (x - bp[c0]) / (bp[c1] - bp[c0]);
                }
            }
        }
        Direction::Vertical => {
            let Some(y) = &t.y else { return out };
            let (r0, r1) = (c.row, c.row + c.rows - 1);
            if r1 == r0 {
                return out;
            }
            let bp = &y.breakpoints;
            for k in 0..c.cols {
                let col = c.col + k;
                let (v0, v1) = (t.get(r0, col), t.get(r1, col));
                for r in 0..c.rows {
                    let yv = bp[c.row + r];
                    out[r * c.cols + k] = v0 + (v1 - v0) * (yv - bp[r0]) / (bp[r1] - bp[r0]);
                }
            }
        }
    }
    out
}

fn smooth(t: &Table, c: Cells, passes: u32) -> Result<Vec<f64>, String> {
    if !(1..=10).contains(&passes) {
        return Err(format!("smooth: passes must be 1 to 10, not {passes}"));
    }
    let (rows, cols) = (t.rows(), t.cols());
    let mut grid = t.values.clone();
    for _ in 0..passes {
        let prev = grid.clone();
        for (r, col) in c.indices() {
            let mut sum = prev[r * cols + col];
            let mut n = 1.0;
            for (dr, dc) in [(-1isize, 0isize), (1, 0), (0, -1), (0, 1)] {
                if let (Some(nr), Some(nc)) = (r.checked_add_signed(dr), col.checked_add_signed(dc))
                    && nr < rows
                    && nc < cols
                {
                    sum += prev[nr * cols + nc];
                    n += 1.0;
                }
            }
            grid[r * cols + col] = sum / n;
        }
    }
    Ok(c.indices().map(|(r, col)| grid[r * cols + col]).collect())
}

/// A concrete change to one table: the cells, and their values before and after.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub table: String,
    pub cells: Cells,
    pub before: Vec<f64>,
    pub after: Vec<f64>,
}

impl Change {
    pub fn compute(table: &Table, cells: Cells, op: &Op) -> Result<Self, String> {
        let after = op.apply(table, cells)?;
        Ok(Self { table: table.id.clone(), cells, before: table.read(cells), after })
    }

    pub fn inverse(&self) -> Self {
        Self { table: self.table.clone(), cells: self.cells, before: self.after.clone(), after: self.before.clone() }
    }

    /// Number of cells whose value actually changes.
    pub fn changed_cells(&self) -> usize {
        self.before.iter().zip(&self.after).filter(|(b, a)| b.to_bits() != a.to_bits()).count()
    }
}
