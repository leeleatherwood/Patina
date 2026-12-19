//! One RomRaider table as Patina maps it: to a standard table when one fits, else to a vendor
//! table; its scaling, storage and axes.

use patina_cal::import::expr::{self, Form};
use patina_cal::import::{Axis, AxisSrc, CatEntry, MappedTable, axis_name, slug};
use patina_core::Quantity;
use patina_defs::Storage;

use crate::convert::{Definitions, Standard};
use crate::xml::{self, XScaling, XTable};
use patina_cal::import::units::{Inferred, infer, lambda_form};

impl Definitions {
    fn scaling(&self, s: &Option<XScaling>) -> Result<(Form, String), String> {
        let (units, expr) = match s {
            None => return Err("it has no scaling".into()),
            Some(XScaling::Inline { units, expression }) => (units.clone(), expression.clone()),
            Some(XScaling::Base(b)) => {
                let d = self.scalings.get(b).ok_or_else(|| format!("its scaling '{b}' is not in the definitions"))?;
                (d.units.clone(), d.expression.clone())
            }
        };
        Ok((expr::classify(&expr)?, units))
    }

    /// A table as Patina maps it: to a standard table when `std` says so and the shape fits,
    /// else to a vendor table.
    pub(crate) fn table(&self, t: &XTable, prefix: &str, size: u64, little: bool, std: &[Standard]) -> Result<Mapped, String> {
        if let Some(std) = std.iter().find(|s| s.import.name == t.name) {
            if let Ok(m) = self.table_as(t, prefix, size, little, Some(std)) {
                return Ok(m);
            }
        }
        self.table_vendor(t, prefix, size, little)
    }

    pub(crate) fn table_vendor(&self, t: &XTable, prefix: &str, size: u64, little: bool) -> Result<Mapped, String> {
        self.table_as(t, prefix, size, little, None)
    }

    fn table_as(&self, t: &XTable, prefix: &str, size: u64, little: bool, std: Option<&Standard>) -> Result<Mapped, String> {
        let kind = t.kind.to_ascii_lowercase();
        let dims = match kind.as_str() {
            "1d" => 1,
            "2d" => 2,
            "3d" => 3,
            "" => return Err("its type is not given".into()),
            other => return Err(format!("{other} tables are not supported yet")),
        };
        for f in ["flipx", "flipy"] {
            if t.attr(f).is_some_and(truthy) {
                return Err("flipped tables are not supported yet".into());
            }
        }
        if let Some(e) = t.attr("endian") {
            if e.eq_ignore_ascii_case("little") != little {
                return Err("its byte order differs from the image's".into());
            }
        }
        let at = t.attr("storageaddress").and_then(xml::hex).ok_or("its address is not a number")?;
        let storage = storage(t.attr("storagetype").ok_or("its storage type is not given")?)?;
        let mask = match t.attr("mask") {
            Some(m) => Some(xml::hex(m).filter(|m| *m != 0).ok_or("its mask is not a number")?),
            None => None,
        };
        let (mut form, units) = self.scaling(&t.scaling)?;
        let category = t.attr("category").unwrap_or("").replace("//", " / ");
        let (mut quantity, unit) = equivalence(infer(&units, &category), &mut form);
        if matches!(form, Form::Reciprocal { .. }) && (storage.is_signed() || storage.is_float()) {
            return Err("reciprocal scaling of signed numbers is not supported".into());
        }
        let swap = t.attr("swapxy").is_some_and(truthy);

        let axis_of = |which: char| t.children.iter().find(|c| xml::axis_direction(&c.kind) == Some(which));
        let (x, y, cols, rows) = match dims {
            1 => (Axis { quantity: Quantity::Count, unit: None, name: "Single value".into(), src: AxisSrc::Fixed(vec![0.0]) }, None, 1, 1),
            2 => {
                let a = t.children.iter().find(|c| xml::axis_direction(&c.kind).is_some()).ok_or("it has no axis")?;
                let n = count(&[t.attr("sizex"), t.attr("sizey"), a.attr("sizex"), a.attr("sizey")], a)?;
                (self.axis(a, n, &category, size)?, None, n, 1)
            }
            _ => {
                let (ax, ay) = (axis_of('x').ok_or("it has no X axis")?, axis_of('y').ok_or("it has no Y axis")?);
                let nx = count(&[t.attr("sizex"), ax.attr("sizex")], ax)?;
                let ny = count(&[t.attr("sizey"), ay.attr("sizey")], ay)?;
                (self.axis(ax, nx, &category, size)?, Some(self.axis(ay, ny, &category, size)?), nx, ny)
            }
        };
        // RomRaider stores 3D tables row after row (x varying fastest) unless swapped.
        let (mut x, mut y, mut columns) = (x, y, swap);
        let (id, name, standard) = match std {
            Some(Standard { id, import: s }) => {
                let Some(sy) = s.y.filter(|_| dims == 3 && quantity == s.values) else {
                    return Err("its shape does not fit the standard table".into());
                };
                // RomRaider's axes may be the standard table's either way round.
                let fit = |a: &Axis, b: &Axis| Some((a.clone().retag(s.x)?, b.clone().retag(sy)?));
                let ya = y.clone().expect("3D");
                let (nx, ny) = match fit(&x, &ya) {
                    Some(p) => p,
                    None => {
                        columns = !columns;
                        fit(&ya, &x).ok_or("its axes do not fit the standard table")?
                    }
                };
                x = nx;
                y = Some(ny);
                quantity = s.values;
                (id.to_string(), Some(t.name.clone()), true)
            }
            None => (format!("{prefix}.{}", slug(&t.name)), None, false),
        };
        let n = (rows * cols) as u64;
        let width = storage.size();
        if at + n * width > size {
            return Err("it lies past the end of the image".into());
        }
        if let Some(m) = mask {
            if width < 8 && m >> (width * 8) != 0 {
                return Err("its mask is wider than its storage".into());
            }
        }
        let shown_unit = units.trim();
        let mut cat_name = t.name.clone();
        if quantity == Quantity::Number && !shown_unit.is_empty() && shown_unit != "-" && !t.name.contains(shown_unit) {
            cat_name = format!("{} ({shown_unit})", t.name);
        }
        let mut note = t.description.split_whitespace().collect::<Vec<_>>().join(" ");
        if note.len() > 600 {
            let cut = (0..=600).rev().find(|i| note.is_char_boundary(*i)).unwrap_or(0);
            note.truncate(cut);
            note.push('…');
        }
        let cat = CatEntry {
            id: id.clone(),
            name: cat_name,
            category: if category.is_empty() { "Imported".into() } else { category },
            values: quantity,
            x: x.quantity,
            y: y.as_ref().map(|a| a.quantity),
            note,
        };
        Ok(Mapped { source: t.clone(), id, name, standard, dims, at, storage, form, unit, quantity, mask, columns, x, y, cat })
    }

    fn axis(&self, a: &XTable, n: usize, category: &str, size: u64) -> Result<Axis, String> {
        let stored = a.attr("storagetype").is_some() && a.attr("storageaddress").is_some();
        if stored {
            let at = a.attr("storageaddress").and_then(xml::hex).ok_or("an axis address is not a number")?;
            let storage = storage(a.attr("storagetype").unwrap_or(""))?;
            let (mut form, units) = self.scaling(&a.scaling).map_err(|e| format!("an axis: {e}"))?;
            if at + n as u64 * storage.size() > size {
                return Err("an axis lies past the end of the image".into());
            }
            let (quantity, unit) = equivalence(infer(&units, category), &mut form);
            return Ok(Axis { quantity, unit, name: axis_name(&a.name, quantity), src: AxisSrc::Stored { at, storage, count: n, form } });
        }
        if a.data.is_empty() {
            return Err(if a.attr("storagetype").is_some() {
                "an axis has no address in this ROM".into()
            } else {
                "an axis has neither data nor an address".into()
            });
        }
        if a.data.len() != n {
            return Err(format!("an axis has {} breakpoints for {n} cells", a.data.len()));
        }
        let numbers: Option<Vec<f64>> = a.data.iter().map(|d| d.trim().parse::<f64>().ok()).collect();
        match numbers {
            Some(b) => {
                let units = a.name.rsplit_once('(').map_or(a.name.as_str(), |(_, u)| u.trim_end_matches(')'));
                let Inferred { mut quantity, mut unit, equivalence } = infer(units, category);
                if equivalence {
                    // As lambda these would fall, and an axis rises: the axis stays a ratio.
                    (quantity, unit) = (Quantity::Ratio, None);
                }
                Ok(Axis { quantity, unit, name: axis_name(&a.name, quantity), src: AxisSrc::Fixed(b) })
            }
            None => {
                // Labels ("Cut", "Restore"): numbered, the labels in the axis name.
                let labels: Vec<String> = a.data.iter().enumerate().map(|(i, l)| format!("{i} {}", l.trim())).collect();
                let name = if a.name.is_empty() { "Item".into() } else { a.name.clone() };
                Ok(Axis {
                    quantity: Quantity::Count,
                    unit: None,
                    name: format!("{name}: {}", labels.join(", ")),
                    src: AxisSrc::Fixed((0..n).map(|i| i as f64).collect()),
                })
            }
        }
    }
}

fn truthy(v: &str) -> bool {
    matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes")
}

/// RomRaider's storage types: `uint8` … `int32`, `float`.
fn storage(s: &str) -> Result<Storage, String> {
    let t = s.trim().to_ascii_lowercase();
    if t == "float" {
        return Ok(Storage::F32);
    }
    let (signed, bits) = match t.strip_prefix("uint") {
        Some(b) => (false, b),
        None => (true, t.strip_prefix("int").unwrap_or("")),
    };
    bits.parse().ok().and_then(|b| Storage::of(b, signed, false).ok()).ok_or_else(|| format!("storage type '{t}' is not supported"))
}

fn count(sizes: &[Option<&str>], axis: &XTable) -> Result<usize, String> {
    sizes
        .iter()
        .flatten()
        .find_map(|s| s.trim().parse::<usize>().ok().filter(|n| *n > 0))
        .or_else(|| (!axis.data.is_empty()).then_some(axis.data.len()))
        .ok_or_else(|| "its size is not given".into())
}

/// A table ready to write into a calibration map, from its RomRaider table.
pub(crate) type Mapped = MappedTable<XTable>;

/// The quantity and unit of stored values, an equivalence ratio as lambda: `form` becomes
/// lambda's scaling, or the values stay a ratio when it has an offset.
fn equivalence(i: Inferred, form: &mut Form) -> (Quantity, Option<&'static str>) {
    if !i.equivalence {
        return (i.quantity, i.unit);
    }
    match lambda_form(*form) {
        Some(f) => {
            *form = f;
            (i.quantity, i.unit)
        }
        None => (Quantity::Ratio, None),
    }
}
