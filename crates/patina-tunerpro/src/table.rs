//! One XDF table, constant or flag as Patina maps it: to a standard table when one fits,
//! else to a vendor table; its axes.

use std::collections::BTreeSet;

use patina_cal::import::expr::{self, Form};
use patina_cal::import::{Axis, AxisSrc, CatEntry, MappedTable, axis_name, slug};
use patina_core::Quantity;
use patina_defs::Storage;

use crate::convert::{Standard, clean};
use crate::units::{breakpoints, trailing_parens};
use crate::xdf::{COLUMNS, Embedded, FLOAT, Item, LSB_FIRST, SIGNED, Shape, XAxis, Xdf};
use patina_cal::import::units::{Inferred, infer, lambda_form};

impl Xdf {
    pub(crate) fn item(&self, it: &Item, prefix: &str, image: &[u8], little: bool, std: &[Standard], used: &mut BTreeSet<String>) -> Result<Mapped, String> {
        let size = image.len() as u64;
        if it.math.per_cell {
            return Err("some cells have their own address or scaling".into());
        }
        let at = it.data.address.ok_or("it has no address")?;
        if !it.math.plain {
            return Err("its scaling uses other values than its own".into());
        }
        if (it.data.bits > 8) && ((it.data.flags & LSB_FIRST != 0) != little) {
            return Err("its byte order differs from the image's".into());
        }
        let (storage, mut form, mask) = match &it.shape {
            Shape::Flag { mask } => {
                if *mask == 0 {
                    return Err("its mask is empty".into());
                }
                let st = storage(&Embedded { flags: 0, ..it.data.clone() })?;
                if st.size() < 8 && mask >> (st.size() * 8) != 0 {
                    return Err("its mask is wider than its storage".into());
                }
                (st, Form::Linear { scale: 1.0, offset: 0.0 }, Some(*mask))
            }
            _ => (storage(&it.data)?, expr::classify(&it.math.equation)?, None),
        };
        let units = if it.units.trim().is_empty() { trailing_parens(&it.title).unwrap_or_default() } else { it.units.trim().to_string() };
        let context = format!("{} {}", it.title, it.category.as_deref().unwrap_or("")).to_lowercase();
        let (mut quantity, mut unit) = match it.shape {
            Shape::Flag { .. } => (Quantity::Count, None),
            _ => {
                let Inferred { quantity: q, unit: u, equivalence } = infer(&units, &context);
                if equivalence {
                    match lambda_form(form) {
                        Some(f) => {
                            form = f;
                            (q, u)
                        }
                        None => (Quantity::Ratio, None),
                    }
                } else {
                    (q, u)
                }
            }
        };
        if matches!(form, Form::Reciprocal { .. }) && storage.is_signed() {
            return Err("a reciprocal scaling of signed numbers is not supported".into());
        }

        let (rows, cols) = (it.data.rows, it.data.cols);
        let by_columns = it.data.flags & COLUMNS != 0;
        let (mut x, mut y, mut columns, dims) = match &it.shape {
            Shape::Table { x: xa, y: ya } if rows > 1 && cols > 1 => {
                (self.axis(xa, cols, &context, image, little)?, Some(self.axis(ya, rows, &context, image, little)?), by_columns, 3)
            }
            Shape::Table { x: xa, .. } if cols > 1 => (self.axis(xa, cols, &context, image, little)?, None, false, 2),
            Shape::Table { y: ya, .. } if rows > 1 => (self.axis(ya, rows, &context, image, little)?, None, false, 2),
            _ => (single(), None, false, 1),
        };
        let minor = if by_columns { rows } else { cols };
        let bits = i64::from(it.data.bits);
        if !(it.data.minor == 0 || it.data.minor == bits) || !(it.data.major == 0 || it.data.major == minor as i64 * bits) {
            return Err("its cells do not follow each other (interleaved)".into());
        }
        let width = storage.size();
        let n = (rows * cols) as u64;
        if at + n * width > size {
            return Err("it lies past the end of the image".into());
        }

        let clean_title = match trailing_parens(&it.title) {
            Some(_) if quantity != Quantity::Number => it.title.rsplit_once('(').map_or(it.title.as_str(), |(h, _)| h).trim().to_string(),
            _ => it.title.trim().to_string(),
        };
        let mut cat_name = clean_title.clone();
        if quantity == Quantity::Number && !units.is_empty() && !it.title.contains(&units) {
            cat_name = format!("{clean_title} ({units})");
        }
        if let Shape::Flag { .. } = it.shape {
            cat_name = format!("{clean_title} (1 = set)");
        }
        let category = it.category.clone().unwrap_or_else(|| "Imported".into());

        // A standard table, when one fits; else (or when it is already taken) a vendor table.
        let mut base_id = format!("{prefix}.{}", slug(&clean_title));
        if base_id.ends_with('.') {
            base_id.push_str("table");
        }
        let mut vid = base_id.clone();
        let mut k = 2;
        while used.contains(&vid) {
            vid = format!("{base_id}_{k}");
            k += 1;
        }
        used.insert(vid.clone());
        let vendor = Mapped {
            source: Source { index: 0, title: it.title.clone(), vendor: None },
            id: vid.clone(),
            name: None,
            standard: false,
            dims,
            at,
            storage,
            form,
            unit,
            quantity,
            mask,
            columns,
            x: x.clone(),
            y: y.clone(),
            cat: CatEntry {
                id: vid,
                name: cat_name,
                category,
                values: quantity,
                x: x.quantity,
                y: y.as_ref().map(|a| a.quantity),
                note: clean(&it.description, 600),
            },
        };
        let lower = it.title.to_lowercase();
        let Some(&Standard { id: std_id, import: std }) = std.iter().find(|s| lower.contains(&s.import.name.to_lowercase())) else {
            return Ok(vendor);
        };
        let Some(sy) = std.y.filter(|_| dims == 3 && quantity == std.values) else {
            return Ok(vendor);
        };
        let fit = |a: &Axis, b: &Axis| Some((a.clone().retag(std.x)?, b.clone().retag(sy)?));
        let ya = y.clone().expect("3D");
        let (nx, ny) = match fit(&x, &ya) {
            Some(p) => p,
            None => match fit(&ya, &x) {
                Some(p) => {
                    columns = !columns;
                    p
                }
                None => return Ok(vendor),
            },
        };
        x = nx;
        y = Some(ny);
        quantity = std.values;
        unit = vendor.unit;
        Ok(Mapped {
            id: std_id.to_string(),
            name: Some(clean_title),
            standard: true,
            quantity,
            unit,
            columns,
            x,
            y,
            source: Source { vendor: Some(Box::new(vendor.clone())), ..vendor.source.clone() },
            ..vendor
        })
    }

    fn axis(&self, a: &XAxis, n: usize, context: &str, image: &[u8], little: bool) -> Result<Axis, String> {
        let size = image.len() as u64;
        if a.linked {
            return Err("an axis shows another table's values, which Patina cannot link yet".into());
        }
        let units = a.units.trim();
        let Inferred { mut quantity, mut unit, equivalence } = infer(units, &format!("{units} {context}"));
        let name = axis_name(units, quantity);
        if let Some(at) = a.data.address {
            if a.math.per_cell || !a.math.plain {
                return Err("an axis's scaling uses other values than its own".into());
            }
            if a.data.bits > 8 && ((a.data.flags & LSB_FIRST != 0) != little) {
                return Err("an axis's byte order differs from the image's".into());
            }
            if !(a.data.minor == 0 || a.data.minor == i64::from(a.data.bits)) {
                return Err("an axis's cells do not follow each other (interleaved)".into());
            }
            let storage = storage(&a.data)?;
            let mut form = expr::classify(&a.math.equation).map_err(|e| format!("an axis: {e}"))?;
            if equivalence {
                match lambda_form(form) {
                    Some(f) => form = f,
                    None => (quantity, unit) = (Quantity::Ratio, None),
                }
            }
            if matches!(form, Form::Reciprocal { .. }) && storage.is_signed() {
                return Err("an axis has a reciprocal scaling of signed numbers".into());
            }
            if at + n as u64 * storage.size() > size {
                return Err("an axis lies past the end of the image".into());
            }
            return Ok(Axis { quantity, unit, name, src: AxisSrc::Stored { at, storage, count: n, form } });
        }
        if a.labels.is_empty() {
            return Ok(Axis {
                quantity: Quantity::Count,
                unit: None,
                name: if units.is_empty() { "Index".into() } else { units.to_string() },
                src: AxisSrc::Fixed((0..n).map(|i| i as f64).collect()),
            });
        }
        if a.labels.len() != n {
            return Err(format!("an axis has {} labels for {n} cells", a.labels.len()));
        }
        // Its labels are numbers (applied through its scaling), or names.
        let numbers = breakpoints(&a.labels).and_then(|b| {
            let f = expr::classify(&a.math.equation).ok()?;
            b.iter()
                .map(|v| {
                    Some(match f {
                        Form::Linear { scale, offset } => v * scale + offset,
                        Form::Reciprocal { scale, offset } => scale / v + offset,
                    })
                })
                .collect::<Option<Vec<f64>>>()
        });
        // Patina's axes rise; labels that fall are shown as names.
        let numbers = numbers.filter(|b| b.iter().all(|v| v.is_finite()) && b.windows(2).all(|w| w[1] > w[0]));
        match numbers {
            Some(b) => {
                if equivalence {
                    // As lambda these would fall, and an axis rises: the axis stays a ratio.
                    (quantity, unit) = (Quantity::Ratio, None);
                }
                Ok(Axis { quantity, unit, name, src: AxisSrc::Fixed(b) })
            }
            None => {
                let labels: Vec<String> = a.labels.iter().enumerate().map(|(i, l)| format!("{i} {}", l.trim())).collect();
                let what = if units.is_empty() { "Item" } else { units };
                Ok(Axis {
                    quantity: Quantity::Count,
                    unit: None,
                    name: format!("{what}: {}", labels.join(", ")),
                    src: AxisSrc::Fixed((0..n).map(|i| i as f64).collect()),
                })
            }
        }
    }
}

/// Where a converted table, constant or flag came from.
#[derive(Debug, Clone)]
pub(crate) struct Source {
    /// The definition item.
    pub(crate) index: usize,
    pub(crate) title: String,
    /// The same table as a vendor table, for when its standard table is already taken.
    pub(crate) vendor: Option<Box<Mapped>>,
}

/// A converted table, constant or flag.
pub(crate) type Mapped = MappedTable<Source>;

fn storage(d: &Embedded) -> Result<Storage, String> {
    Storage::of(d.bits, d.flags & SIGNED != 0, d.flags & FLOAT != 0)
}

fn single() -> Axis {
    Axis { quantity: Quantity::Count, unit: None, name: "Single value".into(), src: AxisSrc::Fixed(vec![0.0]) }
}
