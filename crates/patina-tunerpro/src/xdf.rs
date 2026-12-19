//! The parts of a TunerPro definition (XDF) Patina reads: the header, tables, constants,
//! flags and checksums. Everything else in the file (patches, function blocks, display
//! settings) is ignored.

use std::{collections::BTreeMap, fs, path::Path};

use roxmltree::{Document, Node};

/// Where an element's numbers are, as TunerPro's `EMBEDDEDDATA` gives it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Embedded {
    /// In the image, the definition's base offset applied.
    pub address: Option<u64>,
    pub bits: u32,
    pub rows: usize,
    pub cols: usize,
    /// `mmedtypeflags`: 0x01 signed, 0x02 least significant byte first, 0x04 column after
    /// column, 0x10000 floating point.
    pub flags: u32,
    /// Bits from one row (or column) to the next; 0 when they follow each other.
    pub major: i64,
    /// Bits from one cell to the next; 0 when they follow each other.
    pub minor: i64,
}

pub const SIGNED: u32 = 0x01;
pub const LSB_FIRST: u32 = 0x02;
pub const COLUMNS: u32 = 0x04;
pub const FLOAT: u32 = 0x10000;

/// A scaling: TunerPro's `MATH` element.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Math {
    pub equation: String,
    /// The equation uses only `X`, the stored number itself.
    pub plain: bool,
    /// Some cells have their own equation or address.
    pub per_cell: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct XAxis {
    pub data: Embedded,
    pub units: String,
    pub count: usize,
    pub labels: Vec<String>,
    pub math: Math,
    /// The axis shows another table's values.
    pub linked: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Table { x: Box<XAxis>, y: Box<XAxis> },
    Constant,
    Flag { mask: u64 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub shape: Shape,
    pub title: String,
    pub description: String,
    pub category: Option<String>,
    /// The values (a table's z axis).
    pub data: Embedded,
    pub units: String,
    pub math: Math,
}

#[derive(Debug, Clone, PartialEq)]
pub struct XChecksum {
    pub title: String,
    /// First and last byte summed (the last included).
    pub start: u64,
    pub end: u64,
    pub store: u64,
    pub bits: u32,
    pub method: u32,
    /// A TunerPro plugin computes it.
    pub plugin: Option<String>,
}

/// One TunerPro definition file.
#[derive(Debug, Clone, Default)]
pub struct Xdf {
    pub file: String,
    pub title: String,
    pub description: String,
    pub author: String,
    /// The image's size, from the definition's region.
    pub size: Option<u64>,
    /// The definition's default byte order is least significant byte first.
    pub little: bool,
    pub items: Vec<Item>,
    pub checksums: Vec<XChecksum>,
}

/// A number as TunerPro writes it: `0x1A2B` or decimal.
pub fn int(s: &str) -> Option<i64> {
    let t = s.trim();
    let (neg, t) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t),
    };
    let v = match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        Some(h) => i64::from_str_radix(h, 16).ok()?,
        None => t.parse::<i64>().ok().or_else(|| t.parse::<f64>().ok().filter(|f| f.fract() == 0.0).map(|f| f as i64))?,
    };
    Some(if neg { -v } else { v })
}

fn child<'a>(n: Node<'a, 'a>, tag: &str) -> Option<Node<'a, 'a>> {
    n.children().find(|c| c.has_tag_name(tag))
}

fn text(n: Node, tag: &str) -> String {
    child(n, tag).and_then(|c| c.text()).unwrap_or("").trim().to_string()
}

struct Base {
    offset: i64,
    subtract: bool,
    bits: u32,
}

impl Base {
    fn place(&self, a: i64) -> Option<u64> {
        let v = if self.subtract { a - self.offset } else { a + self.offset };
        u64::try_from(v).ok()
    }
}

fn embedded(n: Node, base: &Base) -> Embedded {
    let Some(e) = child(n, "EMBEDDEDDATA") else {
        return Embedded { bits: base.bits, rows: 1, cols: 1, ..Default::default() };
    };
    let a = |k: &str| e.attribute(k).and_then(int);
    Embedded {
        address: a("mmedaddress").and_then(|v| base.place(v)),
        bits: a("mmedelementsizebits").and_then(|b| u32::try_from(b).ok()).unwrap_or(base.bits),
        rows: a("mmedrowcount").and_then(|v| usize::try_from(v).ok()).filter(|v| *v > 0).unwrap_or(1),
        cols: a("mmedcolcount").and_then(|v| usize::try_from(v).ok()).filter(|v| *v > 0).unwrap_or(1),
        flags: a("mmedtypeflags").and_then(|v| u32::try_from(v).ok()).unwrap_or(0),
        major: a("mmedmajorstridebits").unwrap_or(0),
        minor: a("mmedminorstridebits").unwrap_or(0),
    }
}

fn math(n: Node) -> Math {
    let all: Vec<Node> = n.children().filter(|c| c.has_tag_name("MATH")).collect();
    let main = all.iter().find(|m| m.attribute("row").is_none() && m.attribute("col").is_none());
    let per_cell = all.iter().any(|m| m.attribute("row").is_some() || m.attribute("col").is_some());
    match main {
        Some(m) => {
            let plain = m
                .children()
                .filter(|v| v.has_tag_name("VAR"))
                .all(|v| v.attribute("id").is_some_and(|i| i.eq_ignore_ascii_case("x")) && v.attribute("type").is_none());
            Math { equation: m.attribute("equation").unwrap_or("X").trim().to_string(), plain, per_cell }
        }
        None => Math { equation: "X".into(), plain: true, per_cell },
    }
}

fn axis(n: Node, base: &Base) -> XAxis {
    let mut labels: Vec<(i64, String)> = n
        .children()
        .filter(|c| c.has_tag_name("LABEL"))
        .map(|l| (l.attribute("index").and_then(int).unwrap_or(0), l.attribute("value").unwrap_or("").to_string()))
        .collect();
    labels.sort_by_key(|(i, _)| *i);
    XAxis {
        data: embedded(n, base),
        units: text(n, "units"),
        count: text(n, "indexcount").parse().unwrap_or(0),
        labels: labels.into_iter().map(|(_, l)| l).collect(),
        math: math(n),
        linked: child(n, "embedinfo").is_some_and(|e| e.attribute("linkobjid").is_some()),
    }
}

impl Xdf {
    /// Parse a definition's text. A password-protected definition is not XML and cannot be
    /// read; TunerPro saves an unprotected copy on request.
    pub fn parse(source: &str, file: &str) -> Result<Xdf, String> {
        let t = source.trim_start_matches('\u{feff}').trim_start();
        if !t.starts_with('<') {
            return Err(format!("{file}: not XML (a password-protected definition cannot be read)"));
        }
        let doc = Document::parse(t).map_err(|e| format!("{file}: {e}"))?;
        let root = doc.root_element();
        if !root.has_tag_name("XDFFORMAT") {
            return Err(format!("{file}: not a TunerPro definition"));
        }
        let header = child(root, "XDFHEADER").ok_or_else(|| format!("{file}: no XDFHEADER"))?;
        let mut base = Base { offset: 0, subtract: false, bits: 8 };
        if let Some(b) = child(header, "BASEOFFSET") {
            base.offset = b.attribute("offset").and_then(int).unwrap_or(0);
            base.subtract = b.attribute("subtract").and_then(int).unwrap_or(0) != 0;
        }
        let mut little = false;
        if let Some(d) = child(header, "DEFAULTS") {
            base.bits = d.attribute("datasizeinbits").and_then(int).and_then(|b| u32::try_from(b).ok()).unwrap_or(8);
            little = d.attribute("lsbfirst").and_then(int).unwrap_or(0) != 0;
        }
        // The region's size is sometimes its last address (0xFFFFF for a 1 MB image).
        let size = child(header, "REGION").and_then(|r| r.attribute("size")).and_then(int).and_then(|s| u64::try_from(s).ok());
        let categories: BTreeMap<i64, String> = header
            .children()
            .filter(|c| c.has_tag_name("CATEGORY"))
            .filter_map(|c| Some((c.attribute("index").and_then(int)?, c.attribute("name")?.trim().to_string())))
            .collect();
        // Members name categories counting from one.
        let category = |n: Node| child(n, "CATEGORYMEM").and_then(|m| m.attribute("category")).and_then(int).and_then(|c| categories.get(&(c - 1)).cloned());

        let mut x = Xdf {
            file: file.to_string(),
            title: text(header, "deftitle"),
            description: text(header, "description"),
            author: text(header, "author"),
            size,
            little,
            ..Default::default()
        };
        for n in root.children().filter(Node::is_element) {
            let common = |shape: Shape, data: Embedded, units: String, m: Math| Item {
                shape,
                title: text(n, "title"),
                description: text(n, "description"),
                category: category(n),
                data,
                units,
                math: m,
            };
            match n.tag_name().name() {
                "XDFTABLE" => {
                    let ax = |id: &str| n.children().find(|c| c.has_tag_name("XDFAXIS") && c.attribute("id") == Some(id));
                    let (Some(xa), Some(ya), Some(z)) = (ax("x"), ax("y"), ax("z")) else { continue };
                    x.items.push(common(
                        Shape::Table { x: Box::new(axis(xa, &base)), y: Box::new(axis(ya, &base)) },
                        embedded(z, &base),
                        text(z, "units"),
                        math(z),
                    ));
                }
                "XDFCONSTANT" => {
                    let mut item = common(Shape::Constant, embedded(n, &base), text(n, "units"), math(n));
                    item.data.rows = 1;
                    item.data.cols = 1;
                    x.items.push(item);
                }
                "XDFFLAG" => {
                    let mask = u64::try_from(int(&text(n, "mask")).unwrap_or(0)).unwrap_or(0);
                    let mut item = common(Shape::Flag { mask }, embedded(n, &base), String::new(), Math { equation: "X".into(), plain: true, per_cell: false });
                    item.data.rows = 1;
                    item.data.cols = 1;
                    x.items.push(item);
                }
                "XDFCHECKSUM" => {
                    let Some(r) = child(n, "REGION") else { continue };
                    let num = |k: &str| int(&text(r, k));
                    let (Some(s), Some(e), Some(at)) = (num("datastart"), num("dataend"), num("storeaddress")) else { continue };
                    let (Some(start), Some(end), Some(store)) = (base.place(s), base.place(e), base.place(at)) else { continue };
                    let plugin = text(r, "pluginmoduleid");
                    x.checksums.push(XChecksum {
                        title: text(n, "title"),
                        start,
                        end,
                        store,
                        bits: num("datasizebits").and_then(|b| u32::try_from(b).ok()).unwrap_or(16),
                        method: num("calculationmethod").and_then(|m| u32::try_from(m).ok()).unwrap_or(0),
                        plugin: (!plugin.is_empty()).then_some(plugin),
                    });
                }
                _ => {}
            }
        }
        Ok(x)
    }

    /// Read a definition file.
    pub fn load(path: &Path) -> Result<Xdf, String> {
        let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        Xdf::parse(&String::from_utf8_lossy(&bytes), &name)
    }

    /// The image size the definition is for, when it says.
    pub fn fits_size(&self, len: usize) -> bool {
        // Some definitions give the last address as the size.
        self.size.is_none_or(|s| s == len as u64 || s + 1 == len as u64)
    }

    /// Whether the definition mentions `id` (an operating-system or calibration number) in its
    /// title, description or file name.
    pub fn mentions(&self, id: &str) -> bool {
        !id.is_empty() && [&self.title, &self.description, &self.file].iter().any(|s| s.contains(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!(int("0x1A"), Some(26));
        assert_eq!(int("-32"), Some(-32));
        assert_eq!(int(" 16 "), Some(16));
        assert_eq!(int("0.000000"), Some(0));
        assert_eq!(int("bad"), None);
    }

    #[test]
    fn protected_definitions_are_refused_plainly() {
        assert!(Xdf::parse("\u{1}\u{2}binary", "a.xdf").unwrap_err().contains("password-protected"));
    }
}
