//! Reading RomRaider definition files: `<rom>` elements, their tables, checksums and the
//! scalings they refer to, with a ROM's template (`base`) merged in.

use std::collections::BTreeMap;

/// A `<table>` element: a table, or an axis inside one. Attributes other than `name` and
/// `type` are kept as they are, so a ROM's entry can override its template's.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct XTable {
    pub name: String,
    pub kind: String,
    pub attrs: BTreeMap<String, String>,
    pub scaling: Option<XScaling>,
    pub data: Vec<String>,
    pub description: String,
    pub children: Vec<XTable>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum XScaling {
    /// `<scaling base="…"/>`: a `<scalingbase>` by name.
    Base(String),
    Inline {
        units: String,
        expression: String,
    },
}

/// A `<scalingbase>`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ScalingDef {
    pub units: String,
    pub expression: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct XRom {
    pub xmlid: String,
    pub base: Option<String>,
    pub romid: BTreeMap<String, String>,
    pub tables: Vec<XTable>,
    pub checksums: Vec<BTreeMap<String, String>>,
    /// The file it came from (name only).
    pub file: String,
}

impl XTable {
    pub fn attr(&self, k: &str) -> Option<&str> {
        self.attrs.get(k).map(String::as_str).filter(|v| !v.trim().is_empty())
    }

    /// `over` (a ROM's entry) on top of `self` (its template's).
    fn merged(&self, over: &XTable) -> XTable {
        let mut t = self.clone();
        if !over.kind.is_empty() {
            t.kind = over.kind.clone();
        }
        t.attrs.extend(over.attrs.clone());
        if over.scaling.is_some() {
            t.scaling = over.scaling.clone();
        }
        if !over.data.is_empty() {
            t.data = over.data.clone();
        }
        if !over.description.is_empty() {
            t.description = over.description.clone();
        }
        // Axes match by direction, whatever they are called ("Static X Axis" in a template,
        // "X Axis" in the ROM); a 2D table has one axis, whichever it is.
        let one_axis = t.kind.eq_ignore_ascii_case("2d");
        for oc in &over.children {
            let same = |c: &XTable| {
                let (a, b) = (axis_direction(&c.kind), axis_direction(&oc.kind));
                (a.is_some() && b.is_some() && (a == b || one_axis)) || (!oc.kind.is_empty() && c.kind == oc.kind) || (!oc.name.is_empty() && c.name == oc.name)
            };
            match t.children.iter_mut().find(|c| same(c)) {
                Some(c) => *c = c.merged(oc),
                None => t.children.push(oc.clone()),
            }
        }
        t
    }
}

/// `Some('x')` for "X Axis" and "Static X Axis", `Some('y')` likewise; `None` otherwise.
pub(crate) fn axis_direction(kind: &str) -> Option<char> {
    let k = kind.to_ascii_lowercase();
    if k.contains("x axis") {
        Some('x')
    } else if k.contains("y axis") {
        Some('y')
    } else {
        None
    }
}

fn attrs(n: roxmltree::Node) -> BTreeMap<String, String> {
    n.attributes().map(|a| (a.name().to_ascii_lowercase(), a.value().to_string())).collect()
}

fn text(n: roxmltree::Node) -> String {
    n.descendants().filter(|d| d.is_text()).filter_map(|d| d.text()).collect::<String>().trim().to_string()
}

fn table(n: roxmltree::Node) -> XTable {
    let mut a = attrs(n);
    let mut t = XTable { name: a.remove("name").unwrap_or_default(), kind: a.remove("type").unwrap_or_default(), attrs: a, ..XTable::default() };
    for c in n.children().filter(|c| c.is_element()) {
        match c.tag_name().name().to_ascii_lowercase().as_str() {
            "table" => t.children.push(table(c)),
            "scaling" if t.scaling.is_none() => {
                let a = attrs(c);
                t.scaling = Some(match a.get("base") {
                    Some(b) => XScaling::Base(b.clone()),
                    None => XScaling::Inline {
                        units: a.get("units").cloned().unwrap_or_default(),
                        expression: a.get("expression").cloned().unwrap_or_else(|| "x".into()),
                    },
                });
            }
            "data" => t.data.push(text(c)),
            "description" => t.description = text(c),
            _ => {}
        }
    }
    t
}

/// Everything in one file's text. Files may be fragments (RomRaider's template and scaling
/// files are meant to be concatenated), so the text is read inside a wrapper element.
pub(crate) fn parse(source: &str, file: &str, roms: &mut Vec<XRom>, scalings: &mut BTreeMap<String, ScalingDef>) -> Result<(), String> {
    let mut body = source.trim_start_matches('\u{feff}').to_string();
    // Drop the prologue and DOCTYPE, and any <roms> wrappers (closed or not).
    while let Some(s) = body.find("<?") {
        let Some(e) = body[s..].find("?>") else { break };
        body.replace_range(s..s + e + 2, "");
    }
    while let Some(s) = body.find("<!DOCTYPE") {
        let Some(e) = body[s..].find('>') else { break };
        body.replace_range(s..s + e + 1, "");
    }
    let body = body.replace("<roms>", "").replace("</roms>", "");
    let wrapped = format!("<patina-wrapper>{body}</patina-wrapper>");
    let doc = roxmltree::Document::parse_with_options(&wrapped, roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() })
        .map_err(|e| format!("{file}: {e}"))?;
    for n in doc.root_element().descendants().filter(|n| n.is_element()) {
        match n.tag_name().name().to_ascii_lowercase().as_str() {
            "scalingbase" => {
                let a = attrs(n);
                if let Some(name) = a.get("name") {
                    scalings.insert(
                        name.clone(),
                        ScalingDef {
                            units: a.get("units").cloned().unwrap_or_default(),
                            expression: a.get("expression").cloned().unwrap_or_else(|| "x".into()),
                        },
                    );
                }
            }
            "rom" => {
                let mut rom = XRom { base: n.attribute("base").map(str::to_string).filter(|b| !b.is_empty()), file: file.to_string(), ..XRom::default() };
                for c in n.children().filter(|c| c.is_element()) {
                    match c.tag_name().name().to_ascii_lowercase().as_str() {
                        "romid" => {
                            for f in c.children().filter(|f| f.is_element()) {
                                rom.romid.insert(f.tag_name().name().to_ascii_lowercase(), text(f));
                            }
                        }
                        "table" => rom.tables.push(table(c)),
                        "checksum" => rom.checksums.push(attrs(c)),
                        _ => {}
                    }
                }
                rom.xmlid = rom.romid.get("xmlid").cloned().unwrap_or_default();
                if !rom.xmlid.is_empty() {
                    roms.push(rom);
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// `rom` with its templates merged in, the nearest last.
pub(crate) fn resolve(rom: &XRom, all: &BTreeMap<String, XRom>) -> Result<XRom, String> {
    let mut chain = vec![rom];
    let mut next = rom.base.clone();
    while let Some(b) = next {
        let base = all.get(&b).ok_or_else(|| format!("its template '{b}' is not in the definitions"))?;
        if chain.iter().any(|r| r.xmlid == base.xmlid) {
            return Err(format!("its templates refer to each other ({b})"));
        }
        chain.push(base);
        next = base.base.clone();
    }
    let mut out = XRom { xmlid: rom.xmlid.clone(), base: rom.base.clone(), file: rom.file.clone(), ..XRom::default() };
    for r in chain.into_iter().rev() {
        out.romid.extend(r.romid.clone());
        for t in &r.tables {
            match out.tables.iter_mut().find(|o| o.name == t.name) {
                Some(o) => *o = o.merged(t),
                None => out.tables.push(t.clone()),
            }
        }
        if !r.checksums.is_empty() {
            out.checksums = r.checksums.clone();
        }
    }
    out.romid.insert("xmlid".into(), rom.xmlid.clone());
    Ok(out)
}

/// A number as RomRaider writes it: hex with or without `0x`, for addresses.
pub(crate) fn hex(s: &str) -> Option<u64> {
    let s = s.trim();
    let s = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
    u64::from_str_radix(s, 16).ok()
}
