//! Calibration tables as the session sees them: values on one or two axes, with limits.
//!
//! These are standard tables: values and breakpoints in their quantity's canonical unit,
//! whatever controller they come from. Where the values live in a controller (address,
//! storage type, scaling) belongs to the definitions and `patina-cal`; the session edits
//! physical values, snapped to what the controller can store.

use serde::{Deserialize, Serialize};

/// A table axis: breakpoints, strictly increasing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Axis {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub unit: String,
    /// What the breakpoints measure (`engine_speed`), when known.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub quantity: String,
    pub breakpoints: Vec<f64>,
}

impl Axis {
    pub fn new(name: &str, unit: &str, breakpoints: &[f64]) -> Self {
        Self { name: name.into(), unit: unit.into(), quantity: String::new(), breakpoints: breakpoints.to_vec() }
    }

    /// Say what the breakpoints measure.
    pub fn quantity(mut self, q: &str) -> Self {
        self.quantity = q.into();
        self
    }

    pub fn len(&self) -> usize {
        self.breakpoints.len()
    }

    pub fn is_empty(&self) -> bool {
        self.breakpoints.is_empty()
    }

    fn validate(&self, what: &str) -> Result<(), String> {
        if self.breakpoints.is_empty() {
            return Err(format!("{what} axis '{}' has no breakpoints", self.name));
        }
        if self.breakpoints.iter().any(|b| !b.is_finite()) {
            return Err(format!("{what} axis '{}' has a non-finite breakpoint", self.name));
        }
        if self.breakpoints.windows(2).any(|w| w[1] <= w[0]) {
            return Err(format!("{what} axis '{}' breakpoints must strictly increase", self.name));
        }
        Ok(())
    }
}

/// A rectangle of cells: `rows` × `cols` starting at (`row`, `col`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cells {
    pub row: usize,
    pub col: usize,
    pub rows: usize,
    pub cols: usize,
}

impl Cells {
    pub fn rect(row: usize, col: usize, rows: usize, cols: usize) -> Self {
        Self { row, col, rows, cols }
    }

    pub fn cell(row: usize, col: usize) -> Self {
        Self::rect(row, col, 1, 1)
    }

    pub fn len(&self) -> usize {
        self.rows * self.cols
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Absolute (row, col) of every cell, row by row.
    pub fn indices(&self) -> impl Iterator<Item = (usize, usize)> + use<> {
        let s = *self;
        (s.row..s.row + s.rows).flat_map(move |r| (s.col..s.col + s.cols).map(move |c| (r, c)))
    }

    pub fn overlaps(&self, o: &Cells) -> bool {
        self.row < o.row + o.rows && o.row < self.row + self.rows && self.col < o.col + o.cols && o.col < self.col + self.cols
    }
}

/// How a table's values are stored in the controller: `value = raw × scale + offset` for an
/// integer `raw`, or `value = scale / raw + offset` when `reciprocal`. Values between two
/// steps cannot be flashed, so edits snap to the nearest.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grid {
    pub scale: f64,
    #[serde(default)]
    pub offset: f64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reciprocal: bool,
}

impl Grid {
    /// `value = raw × scale + offset`.
    pub fn linear(scale: f64, offset: f64) -> Self {
        Self { scale, offset, reciprocal: false }
    }

    /// The stored value nearest to `v` (for a reciprocal grid, the one whose raw number is
    /// nearest).
    pub fn snap(&self, v: f64) -> f64 {
        if self.reciprocal {
            let raw = (self.scale / (v - self.offset)).round();
            if !raw.is_finite() || raw == 0.0 {
                return v;
            }
            return self.scale / raw + self.offset;
        }
        ((v - self.offset) / self.scale).round() * self.scale + self.offset
    }

    /// The distance from `v` to the next stored value above or below it: the step of a
    /// linear grid, the local step of a reciprocal one.
    pub fn step_near(&self, v: f64) -> f64 {
        if !self.reciprocal {
            return self.scale.abs();
        }
        let raw = (self.scale / (v - self.offset)).round().abs().max(1.0);
        (self.scale / raw - self.scale / (raw + 1.0)).abs()
    }
}

/// A calibration table. One-dimensional tables have no `y` axis (one row).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Table {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub unit: String,
    /// Where the table sits in a calibration's tree, e.g. "Spark" or "Transmission / Shift".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub category: String,
    /// What the values measure (`spark_advance`), when known.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub quantity: String,
    /// The controller's storage steps, when known; edits snap to them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid: Option<Grid>,
    /// Columns.
    pub x: Axis,
    /// Rows; `None` for a one-dimensional table.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<Axis>,
    /// Row by row: `rows() * cols()` values.
    pub values: Vec<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

impl Table {
    pub fn new(id: &str, name: &str, unit: &str, x: Axis, y: Option<Axis>, values: Vec<f64>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            unit: unit.into(),
            category: String::new(),
            quantity: String::new(),
            grid: None,
            x,
            y,
            values,
            min: None,
            max: None,
            note: String::new(),
        }
    }

    /// Set the allowed value range.
    pub fn limits(mut self, min: f64, max: f64) -> Self {
        self.min = Some(min);
        self.max = Some(max);
        self
    }

    /// The value the controller would store for `v`.
    pub fn snap(&self, v: f64) -> f64 {
        self.grid.map_or(v, |g| g.snap(v))
    }

    pub fn cols(&self) -> usize {
        self.x.len()
    }

    pub fn rows(&self) -> usize {
        self.y.as_ref().map_or(1, Axis::len)
    }

    pub fn all(&self) -> Cells {
        Cells::rect(0, 0, self.rows(), self.cols())
    }

    pub fn get(&self, row: usize, col: usize) -> f64 {
        self.values[row * self.cols() + col]
    }

    /// The values of `cells`, row by row. Call [`Table::check_cells`] first.
    pub fn read(&self, cells: Cells) -> Vec<f64> {
        cells.indices().map(|(r, c)| self.get(r, c)).collect()
    }

    pub(crate) fn write(&mut self, cells: Cells, values: &[f64]) {
        let cols = self.cols();
        for ((r, c), v) in cells.indices().zip(values) {
            self.values[r * cols + c] = *v;
        }
    }

    pub fn check_cells(&self, cells: Cells) -> Result<(), String> {
        if cells.is_empty() {
            return Err("no cells selected".into());
        }
        if cells.row + cells.rows > self.rows() || cells.col + cells.cols > self.cols() {
            return Err(format!(
                "cells {}x{} at ({}, {}) fall outside {} ({}x{})",
                cells.rows,
                cells.cols,
                cells.row,
                cells.col,
                self.id,
                self.rows(),
                self.cols()
            ));
        }
        Ok(())
    }

    /// A value is acceptable if finite and within the table's limits.
    pub fn check_value(&self, v: f64) -> Result<(), String> {
        if !v.is_finite() {
            return Err(format!("{}: value {v} is not a number", self.id));
        }
        if self.min.is_some_and(|m| v < m) || self.max.is_some_and(|m| v > m) {
            return Err(format!(
                "{}: {v} is outside the limits {} to {} {}",
                self.id,
                self.min.map_or("-inf".into(), |m| m.to_string()),
                self.max.map_or("+inf".into(), |m| m.to_string()),
                self.unit
            ));
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.id.trim().is_empty() {
            return Err("table id is empty".into());
        }
        self.x.validate("x")?;
        if let Some(y) = &self.y {
            y.validate("y")?;
        }
        if self.values.len() != self.rows() * self.cols() {
            return Err(format!("{}: {} values for {} rows x {} columns", self.id, self.values.len(), self.rows(), self.cols()));
        }
        if self.min.into_iter().chain(self.max).any(|l| !l.is_finite()) {
            return Err(format!("{}: limits must be numbers", self.id));
        }
        if let (Some(lo), Some(hi)) = (self.min, self.max) {
            if lo > hi {
                return Err(format!("{}: min {lo} is above max {hi}", self.id));
            }
        }
        if let Some(g) = self.grid {
            if !(g.scale.is_finite() && g.scale != 0.0 && g.offset.is_finite()) {
                return Err(format!("{}: storage grid needs a finite, non-zero scale", self.id));
            }
        }
        self.values.iter().try_for_each(|v| self.check_value(*v))
    }
}
