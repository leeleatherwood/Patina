//! The generic codec: everything a calibration map can describe in data.

use std::collections::BTreeMap;

use patina_core::Quantity;
use patina_defs::{AxisSource, CalibrationMap, Endian, MappedAxis, MappedTable, Order, Placement, StandardTable, Storage};
use patina_session::{Axis, Grid, Table};

/// Turns an image into standard tables and back. The generic codec covers every layout a
/// calibration map can describe; a family whose layout needs code (compressed or indirect
/// tables, non-linear encodings) gets its own, added to [`crate::Registry::new`].
pub trait Codec: Send + Sync {
    /// Every mapped table, as standard tables.
    fn decode(&self, standard: &BTreeMap<String, StandardTable>, map: &CalibrationMap, image: &[u8]) -> Result<Vec<Table>, String>;

    /// Write `tables` into `image` (checksums are fixed afterwards by the caller). Tables the
    /// map does not have are an error.
    fn encode(&self, map: &CalibrationMap, image: &mut [u8], tables: &[Table]) -> Result<(), String>;
}

pub struct Generic;

fn slice(image: &[u8], at: u64, len: u64) -> Result<&[u8], String> {
    let (a, b) = (at as usize, (at + len) as usize);
    image.get(a..b).ok_or_else(|| format!("bytes {at:#x}..{:#x} are past the end of the image", at + len))
}

/// The number stored at `at`.
fn read_raw(image: &[u8], at: u64, storage: Storage, endian: Endian) -> Result<f64, String> {
    let b = slice(image, at, storage.size())?;
    let word = |n: usize| -> u64 {
        let mut v = 0u64;
        for i in 0..n {
            let byte = match endian {
                Endian::Big => b[i],
                Endian::Little => b[n - 1 - i],
            };
            v = (v << 8) | byte as u64;
        }
        v
    };
    Ok(match storage {
        Storage::U8 => b[0] as f64,
        Storage::I8 => b[0] as i8 as f64,
        Storage::U16 => word(2) as u16 as f64,
        Storage::I16 => word(2) as u16 as i16 as f64,
        Storage::U32 => word(4) as u32 as f64,
        Storage::I32 => word(4) as u32 as i32 as f64,
        Storage::F32 => f32::from_bits(word(4) as u32) as f64,
    })
}

/// Store `raw` (already rounded for integer storage) at `at`.
fn write_raw(image: &mut [u8], at: u64, storage: Storage, endian: Endian, raw: f64) -> Result<(), String> {
    let (lo, hi) = storage.raw_range();
    if !(raw.is_finite() && raw >= lo && raw <= hi) {
        return Err(format!("{raw} does not fit in {storage:?}"));
    }
    let bits: u64 = match storage {
        Storage::U8 => raw as u8 as u64,
        Storage::I8 => raw as i8 as u8 as u64,
        Storage::U16 => raw as u16 as u64,
        Storage::I16 => raw as i16 as u16 as u64,
        Storage::U32 => raw as u32 as u64,
        Storage::I32 => raw as i32 as u32 as u64,
        Storage::F32 => (raw as f32).to_bits() as u64,
    };
    let n = storage.size() as usize;
    let (a, b) = (at as usize, at as usize + n);
    let out = image.get_mut(a..b).ok_or_else(|| format!("bytes {at:#x}.. are past the end of the image"))?;
    for i in 0..n {
        let byte = ((bits >> (8 * (n - 1 - i))) & 0xFF) as u8;
        match endian {
            Endian::Big => out[i] = byte,
            Endian::Little => out[n - 1 - i] = byte,
        }
    }
    Ok(())
}

/// The unsigned word of `n` bytes at `at`.
fn read_word(image: &[u8], at: u64, n: u64, endian: Endian) -> Result<u64, String> {
    let b = slice(image, at, n)?;
    let n = n as usize;
    Ok((0..n).fold(0u64, |v, i| {
        let byte = match endian {
            Endian::Big => b[i],
            Endian::Little => b[n - 1 - i],
        };
        (v << 8) | byte as u64
    }))
}

/// The raw number cell `i` of `p` holds: the whole stored number, or its masked bits.
fn read_cell(image: &[u8], p: &Placement, i: usize, endian: Endian) -> Result<f64, String> {
    let at = p.at + i as u64 * p.storage.size();
    match p.mask {
        None => read_raw(image, at, p.storage, endian),
        Some(m) => Ok(((read_word(image, at, p.storage.size(), endian)? & m) >> m.trailing_zeros()) as f64),
    }
}

/// The canonical value stored in cell `i`.
fn read_value(image: &[u8], p: &Placement, i: usize, endian: Endian) -> Result<f64, String> {
    Ok(p.scaling.to_canonical(read_cell(image, p, i, endian)?))
}

/// The raw number to store for canonical value `v`.
fn to_raw(p: &Placement, v: f64) -> f64 {
    let raw = p.scaling.to_raw(v);
    if p.storage.is_float() { raw } else { raw.round() }
}

fn write_value(image: &mut [u8], p: &Placement, i: usize, endian: Endian, v: f64) -> Result<(), String> {
    let at = p.at + i as u64 * p.storage.size();
    let raw = to_raw(p, v);
    let (lo, hi) = p.raw_range();
    if !(raw.is_finite() && raw >= lo && raw <= hi) {
        return Err(format!("{raw} does not fit (raw {lo}..={hi})"));
    }
    match p.mask {
        None => write_raw(image, at, p.storage, endian, raw),
        Some(m) => {
            // Keep the bits that belong to something else.
            let old = read_word(image, at, p.storage.size(), endian)?;
            let word = (old & !m) | (((raw as u64) << m.trailing_zeros()) & m);
            write_raw(image, at, p.storage, endian, word as f64)
        }
    }
}

/// "engine_speed" → "Engine speed".
fn title(q: Quantity) -> String {
    patina_core::capitalized(&q.name().replace('_', " "))
}

fn breakpoints(image: &[u8], a: &MappedAxis, endian: Endian) -> Result<Vec<f64>, String> {
    match &a.source {
        AxisSource::Fixed(b) => Ok(b.clone()),
        AxisSource::Stored { place, count } => (0..*count).map(|i| read_value(image, place, i, endian)).collect(),
    }
}

fn axis(image: &[u8], a: &MappedAxis, endian: Endian) -> Result<Axis, String> {
    let q = a.quantity;
    let name = a.name.clone().unwrap_or_else(|| title(q));
    Ok(Axis::new(&name, q.canonical().symbol, &breakpoints(image, a, endian)?).quantity(q.name()))
}

/// Index in the image of cell (`r`, `c`).
fn cell(t: &MappedTable, r: usize, c: usize) -> usize {
    match t.order {
        Order::Rows => r * t.cols() + c,
        Order::Columns => c * t.rows() + r,
    }
}

/// One mapped table as a standard table.
fn decode_table(std: &StandardTable, t: &MappedTable, image: &[u8], endian: Endian) -> Result<Table, String> {
    let x = axis(image, &t.x, endian)?;
    let y = t.y.as_ref().map(|y| axis(image, y, endian)).transpose()?;
    let mut values = Vec::with_capacity(t.rows() * t.cols());
    for r in 0..t.rows() {
        for c in 0..t.cols() {
            values.push(read_value(image, &t.values, cell(t, r, c), endian)?);
        }
    }
    let unit = t.quantity.canonical().symbol;
    let mut table = Table::new(&t.table, t.name.as_deref().unwrap_or(&std.name), unit, x, y, values);
    table.category = std.category.clone();
    table.quantity = t.quantity.name().into();
    table.note = std.note.clone();
    let p = &t.values;
    // What the storage can hold, intersected with the limits a person set; widened to the
    // stock values, which are the controller's own.
    let (rlo, rhi) = p.raw_range();
    let (a, b) = (p.scaling.to_canonical(rlo), p.scaling.to_canonical(rhi));
    let (mut lo, mut hi) = (a.min(b), a.max(b));
    if !p.storage.is_float() {
        let (scale, offset, reciprocal) = p.scaling.grid();
        let grid = Grid { scale, offset, reciprocal };
        // One representation per stored number: the grid's, as edits produce.
        table.values.iter_mut().for_each(|v| *v = grid.snap(*v));
        table.grid = Some(grid);
    }
    if let Some(m) = t.min {
        lo = lo.max(m);
    }
    if let Some(m) = t.max {
        hi = hi.min(m);
    }
    for v in &table.values {
        lo = lo.min(*v);
        hi = hi.max(*v);
    }
    table.min = Some(lo);
    table.max = Some(hi);
    table.validate().map_err(|e| format!("{}: {e}", t.table))?;
    Ok(table)
}

fn same(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

impl Codec for Generic {
    fn decode(&self, standard: &BTreeMap<String, StandardTable>, map: &CalibrationMap, image: &[u8]) -> Result<Vec<Table>, String> {
        map.tables
            .iter()
            .map(|t| {
                let std = standard.get(&t.table).ok_or_else(|| format!("{}: not a standard table", t.table))?;
                decode_table(std, t, image, map.endian)
            })
            .collect()
    }

    fn encode(&self, map: &CalibrationMap, image: &mut [u8], tables: &[Table]) -> Result<(), String> {
        for table in tables {
            let t = map.table(&table.id).ok_or_else(|| format!("{}: this controller has no such table", table.id))?;
            if table.rows() != t.rows() || table.cols() != t.cols() {
                return Err(format!("{}: {}×{} cells, the controller has {}×{}", table.id, table.rows(), table.cols(), t.rows(), t.cols()));
            }
            // Breakpoints cannot be edited yet: they must be what the image holds.
            let check_axis = |a: &MappedAxis, have: &Axis, which: &str| -> Result<(), String> {
                let want = breakpoints(image, a, map.endian)?;
                if want.len() != have.breakpoints.len() || want.iter().zip(&have.breakpoints).any(|(w, h)| !same(*w, *h)) {
                    return Err(format!("{}: the {which} breakpoints differ from the controller's", table.id));
                }
                Ok(())
            };
            check_axis(&t.x, &table.x, "x")?;
            if let (Some(a), Some(h)) = (&t.y, &table.y) {
                check_axis(a, h, "y")?;
            }
            for r in 0..t.rows() {
                for c in 0..t.cols() {
                    let v = table.get(r, c);
                    write_value(image, &t.values, cell(t, r, c), map.endian, v).map_err(|e| format!("{} ({r}, {c}): {v}: {e}", table.id))?;
                }
            }
        }
        Ok(())
    }
}

/// Write the breakpoints of `tables` into the axes the map stores in the image. Used to
/// compose images (tests, demos); editing breakpoints is not supported yet.
pub fn write_axes(map: &CalibrationMap, image: &mut [u8], tables: &[Table]) -> Result<(), String> {
    for table in tables {
        let t = map.table(&table.id).ok_or_else(|| format!("{}: this controller has no such table", table.id))?;
        let mut axes = vec![(&t.x, &table.x)];
        if let (Some(a), Some(h)) = (&t.y, &table.y) {
            axes.push((a, h));
        }
        for (a, have) in axes {
            if let AxisSource::Stored { place, count } = &a.source {
                if have.breakpoints.len() != *count {
                    return Err(format!("{}: {} breakpoints, the controller has {count}", table.id, have.breakpoints.len()));
                }
                for (i, v) in have.breakpoints.iter().enumerate() {
                    write_value(image, place, i, map.endian, *v).map_err(|e| format!("{} axis: {e}", table.id))?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_round_trip_in_both_byte_orders() {
        let mut img = vec![0u8; 8];
        for endian in [Endian::Big, Endian::Little] {
            for (s, v) in [
                (Storage::U8, 200.0),
                (Storage::I8, -100.0),
                (Storage::U16, 51_000.0),
                (Storage::I16, -12_345.0),
                (Storage::U32, 4_000_000_000.0),
                (Storage::I32, -2_000_000_000.0),
                (Storage::F32, 1.5),
            ] {
                write_raw(&mut img, 2, s, endian, v).unwrap();
                assert_eq!(read_raw(&img, 2, s, endian).unwrap(), v, "{s:?} {endian:?}");
            }
        }
        write_raw(&mut img, 0, Storage::U16, Endian::Big, 0x1234 as f64).unwrap();
        assert_eq!(&img[..2], &[0x12, 0x34]);
        assert!(write_raw(&mut img, 0, Storage::U8, Endian::Big, 256.0).is_err());
        assert!(write_raw(&mut img, 7, Storage::U16, Endian::Big, 1.0).is_err());
    }

    #[test]
    fn masked_cells_keep_the_other_bits() {
        use patina_defs::Scaling;
        let p = Placement { at: 0, storage: Storage::U8, scaling: Scaling::linear(1.0, -64.0, Quantity::SparkAdvance.canonical()), mask: Some(0x7F) };
        let mut img = vec![0x80 | 70, 0x00];
        assert_eq!(read_value(&img, &p, 0, Endian::Big).unwrap(), 6.0, "low 7 bits: 70 - 64");
        write_value(&mut img, &p, 0, Endian::Big, 10.0).unwrap();
        assert_eq!(img[0], 0x80 | 74, "the top bit is kept");
        assert!(write_value(&mut img, &p, 0, Endian::Big, 64.0).is_err(), "128 does not fit in 7 bits");
        let flag = Placement { mask: Some(0x80), scaling: Scaling::linear(1.0, 0.0, Quantity::Count.canonical()), ..p };
        assert_eq!(read_value(&img, &flag, 0, Endian::Big).unwrap(), 1.0);
        write_value(&mut img, &flag, 0, Endian::Big, 0.0).unwrap();
        assert_eq!(img[0], 74);
    }

    #[test]
    fn titles() {
        assert_eq!(title(Quantity::EngineSpeed), "Engine speed");
    }
}
