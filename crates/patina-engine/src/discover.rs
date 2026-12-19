//! Tools for working out what a controller image holds when no definition describes it.
//!
//! Each reads an image file the client names and changes nothing (tier `analyze`). Together
//! they are what a reverse engineer does by hand: find the IDs, read the code, follow what
//! refers to an address, list the tables the code looks up with their axes, and find the
//! checksums. Their results are leads with the evidence that produced them; a definition built
//! from them still has to pass the round-trip checks, and meaning is confirmed with live data.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::args::{Addr, hex, load_image, parse};
use crate::discover32::{DisassembleArgs, FindTablesArgs, InspectArgs, RunArgs, TraceArgs, sh_only};

use patina_re::{Image, analysis::arch::Arch, analysis::checksum, analysis::code, analysis::maps, rising, sh};

/// A saved state's folder from what a tool was given: a folder path as it is, or a name
/// (letters, digits, '-', '_' and '.', not starting with '.') under `ecus/` in the state folder
/// `state` ([`patina_re::rig::ecu_state_root`]). The one rule for every tool that takes `state`.
pub fn state_folder(state: &Path, s: &str) -> Result<std::path::PathBuf, String> {
    if s.contains(['/', '\\']) {
        return Ok(s.into());
    }
    Ok(patina_re::rig::ecu_state_root(state).join(state_name(s)?))
}

fn state_name(s: &str) -> Result<String, String> {
    let n: String = s.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect();
    if n.is_empty() || n.starts_with('.') || n.len() > 64 {
        return Err(format!("state '{s}': a name of 1-64 letters, digits, '-', '_' or '.', or a folder"));
    }
    Ok(n)
}

// ---------------------------------------------------------------- tools

/// inspect_image on an image of any CPU ([`crate::discover32::inspect_image`] adds the CPU).
pub(crate) fn inspect_image(image: &Image, a: &InspectArgs) -> Value {
    let strings = image.strings(a.min_length.unwrap_or(5).max(3));
    // Text that looks like IDs and part numbers first: letters and digits mixed, no spaces.
    let id_like = |s: &str| s.chars().all(|c| c.is_ascii_alphanumeric()) && s.chars().any(|c| c.is_ascii_digit()) && s.chars().any(|c| c.is_ascii_uppercase());
    let ids: Vec<Value> = strings.iter().filter(|(_, s)| id_like(s)).take(60).map(|(a, s)| json!({ "at": hex(*a), "text": s })).collect();
    let blank = |b: u8| image.bytes.iter().filter(|&&x| x == b).count();
    json!({
        "image": a.image,
        "size": image.len(),
        "size_hex": hex(image.len() as u64),
        "bytes_ff": blank(0xff),
        "bytes_00": blank(0x00),
        "id_like_text": ids,
        "text_runs": strings.len(),
        "note": "IDs are often stored twice (a calibration ID near the start of the calibration \
                 area, and in a header).",
    })
}

/// disassemble on an SH-2 (`arch` sh2) or SH-2A image.
pub(crate) fn disassemble(image: &Image, a: &DisassembleArgs, arch: Arch) -> Result<Value, String> {
    let at = a.address.get()? & !1;
    let cpu = if arch == Arch::Sh2a { sh::Cpu::Sh2a } else { sh::Cpu::Sh2e };
    let lines: Vec<String> = sh::disassemble_as(image, at, a.count.unwrap_or(40).clamp(1, 400), cpu)
        .into_iter()
        .map(|i| {
            let word = |k: u64| image.u16(i.addr + k).unwrap_or(0);
            let hex = if i.size == 4 { format!("{:04x}{:04x}", word(0), word(2)) } else { format!("{:04x}    ", word(0)) };
            format!("{:#07x}  {hex}  {}", i.addr, i.text)
        })
        .collect();
    Ok(json!({ "cpu": arch.name(), "lines": lines }))
}

/// find_tables on an SH-2 image.
pub(crate) fn find_tables(image: &Image, a: &FindTablesArgs) -> Result<Value, String> {
    let from = a.address.as_ref().map(Addr::get).transpose()?.unwrap_or(0);
    let to = a.size.map_or(u64::MAX, |n| from.saturating_add(n));
    let (conv, found) = maps::find(image);
    let routines: Vec<Value> = conv
        .iter()
        .map(|c| {
            json!({
                "routine": hex(c.routine),
                "table_register": format!("r{}", c.data),
                "axis_registers": c.axes.iter().map(|r| format!("r{r}")).collect::<Vec<_>>(),
                "calls_agreeing": c.calls,
            })
        })
        .collect();
    let tables: Vec<Value> = found
        .iter()
        .filter(|m| m.data >= from && m.data < to)
        .map(|m| {
            json!({
                "data": hex(m.data),
                "element_bytes": m.element,
                "axes": m.axes.iter().map(|x| json!({
                    "at": hex(x.addr),
                    "element_bytes": x.size,
                    "values": x.values,
                })).collect::<Vec<_>>(),
                "routine": hex(m.routine),
                "looked_up_at": m.calls.iter().map(|c| hex(*c)).collect::<Vec<_>>(),
                "inputs": m.inputs,
            })
        })
        .collect();
    Ok(json!({
        "lookup_routines": routines,
        "tables": tables,
        "note": "Found from calls to routines that are always given a table address and one or \
                 two strictly rising runs (axes). Axes are listed in the routine's argument \
                 order; which runs along rows, and the exact axis length (a run can continue \
                 into the next bytes), are the routine's to say: disassemble it to be sure. \
                 element_bytes is the reading that gives the smoother table. inputs are the \
                 values looked up, as read by the caller. Tables reached in other ways (constants, \
                 fixed axes, indexes) are not here.",
    }))
}

pub fn find_checksums(args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        image: String,
    }
    let a: A = parse(args)?;
    let image = load_image(&a.image)?;
    let found: Vec<Value> = checksum::find(&image)
        .into_iter()
        .map(|f| {
            json!({
                "kind": f.kind,
                "range": [hex(f.start), hex(f.end)],
                "sum_at": hex(f.sum_at),
                "xor_at": hex(f.xor_at),
                "how": f.how,
            })
        })
        .collect();
    Ok(json!({
        "checksums": found,
        "searched": [
            "32-bit sum + exclusive-or over the whole image",
            "32-bit sum + exclusive-or over a range, stored just before it",
            "32-bit sum + exclusive-or from a start word to the end, leaving out the word where two 16-bit sums meet, plus those sums",
        ],
        "note": "Each holds on this image. Ranges end exclusive. In a RomRaider definition: the \
                 whole-image pair is type \"std\" (start 0, end = size - 1), a range pair is \
                 \"alt\" (start, end = range end - 1, sumloc, xorloc), and the third kind is \
                 \"alt2\" (start = the start word, end = size - 1, skiploc = split).",
    }))
}

pub fn read_image(args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        image: String,
        address: Addr,
        count: usize,
        size: Option<u8>,
        columns: Option<usize>,
        /// Report whether a rising run (an axis) starts here.
        axis: Option<bool>,
    }
    let a: A = parse(args)?;
    let image = load_image(&a.image)?;
    let at = a.address.get()?;
    let size = a.size.unwrap_or(1);
    if ![1, 2, 4].contains(&size) {
        return Err("element_bytes is 1, 2 or 4".into());
    }
    let count = a.count.clamp(1, 4096);
    let v = image.values(at, count, size).ok_or("past the end of the image")?;
    let cols = a.columns.unwrap_or(count).max(1);
    let rows: Vec<Vec<u32>> = v.chunks(cols).map(<[u32]>::to_vec).collect();
    let mut out = json!({ "address": hex(at), "element_bytes": size, "big_endian": true, "rows": rows });
    if a.axis == Some(true) {
        out["axis"] = match rising(&image, at, 64) {
            Some(r) => json!({ "element_bytes": r.size, "values": r.values }),
            None => Value::Null,
        };
    }
    Ok(out)
}

// ---------------------------------------------------------------- definitions

use patina_defs::TableError;
use patina_defs::edit::ControllerToml;
use patina_defs::{AxisSource, CalibrationMap, Library, OwnDefinition};
use patina_re::analysis::port::{self, Block, Region};

/// A definition to start from: its files' text, its parsed calibration map, and the image it
/// was made for.
struct Source {
    name: String,
    controller: String,
    tables: String,
    map: CalibrationMap,
    image: Image,
}

/// Parse a definition (controller TOML and table catalogue) as the project would use it.
fn parse_own(lib: &Library, id: &str, controller: &str, tables: &str) -> Result<(Library, CalibrationMap, String), TableError> {
    let own = OwnDefinition { id: id.into(), controller: controller.into(), tables: tables.into() };
    let l = lib.with_own(&[own])?;
    let def = l.controllers().get(id).ok_or_else(|| "the definition did not load".to_string())?;
    let map = def.calibration.clone().ok_or_else(|| "the definition has no [calibration] section".to_string())?;
    let name = def.name.clone();
    Ok((l, map, name))
}

fn source(
    lib: &Library,
    project: Option<&str>,
    slot: Option<&str>,
    definition: Option<&str>,
    tables: Option<&str>,
    image: Option<&str>,
) -> Result<Source, String> {
    let read = |p: &Path| std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()));
    let (controller, cat, img) = match (project, definition) {
        (Some(dir), None) => {
            let dir = Path::new(dir);
            let slot = match slot {
                Some(s) => s.to_string(),
                None => {
                    let slots: Vec<String> = std::fs::read_dir(dir)
                        .map_err(|e| format!("{}: {e}", dir.display()))?
                        .filter_map(|e| e.ok())
                        .filter(|e| e.path().join("definition").join("controller.toml").is_file())
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .collect();
                    match slots.as_slice() {
                        [one] => one.clone(),
                        [] => return Err("the project has no definition of its own (one that came with a read); give definition and image instead".into()),
                        many => return Err(format!("the project has several controllers ({}); give slot", many.join(", "))),
                    }
                }
            };
            let d = dir.join(&slot);
            let t = d.join("definition").join("tables.toml");
            (
                read(&d.join("definition").join("controller.toml"))?,
                if t.is_file() { read(&t)? } else { String::new() },
                d.join("stock.bin").to_string_lossy().into_owned(),
            )
        }
        (None, Some(def)) => {
            let img = image.ok_or("with definition, give the image it was made for (from_image)")?;
            (read(Path::new(def))?, tables.map(|t| read(Path::new(t))).transpose()?.unwrap_or_default(), img.to_string())
        }
        _ => return Err("give from_project (a tune project) or from_definition with from_image".into()),
    };
    let id = "ported-source".to_string();
    let (_, map, name) = parse_own(lib, &id, &controller, &cat)?;
    Ok(Source { name, controller, tables: cat, map, image: load_image(&img)? })
}

/// The stored blocks of each table of a map, as regions to carry over.
fn regions(map: &CalibrationMap) -> Vec<Region> {
    map.tables
        .iter()
        .map(|t| {
            let axes = [Some(&t.x), t.y.as_ref()]
                .into_iter()
                .flatten()
                .filter_map(|a| match &a.source {
                    AxisSource::Stored { place, count } => Some(Block { at: place.at, count: *count, size: place.storage.size() as u8 }),
                    AxisSource::Fixed(_) => None,
                })
                .collect();
            Region { name: t.table.clone(), data: Block { at: t.values.at, count: t.rows() * t.cols(), size: t.values.storage.size() as u8 }, axes }
        })
        .collect()
}

/// Checksums found on an image as definition checksums, each after those stored inside it.
fn found_checksums(found: &[checksum::Found]) -> Result<Vec<patina_defs::Checksum>, String> {
    let sum = |algorithm: &str, range: (u64, u64), at: u64, skip: &[(u64, u64)]| patina_defs::Checksum {
        algorithm: algorithm.into(),
        range,
        at,
        skip: skip.iter().copied().filter(|&(s, _)| s >= range.0 && s < range.1).collect(),
        params: toml::Table::new(),
    };
    let mut all = Vec::new();
    for f in found {
        let pair = |start: u64, extra: &[(u64, u64)]| {
            let skip = |other: u64| [(other, other + 4)].into_iter().chain(extra.iter().copied()).collect::<Vec<_>>();
            [sum("sum32", (start, f.end), f.sum_at, &skip(f.xor_at)), sum("xor32", (start, f.end), f.xor_at, &skip(f.sum_at))]
        };
        match f.kind {
            checksum::Kind::SplitPair => {
                // The 16-bit sums meet at the word the second is stored in.
                let split = f.split.ok_or("a split-pair checksum without its split word")?;
                all.extend(pair(f.start + 4, &[(split, split + 4)]));
                all.push(sum("sum16", (f.start + 2, split), f.start, &[]));
                all.push(sum("sum16", (split + 2, f.end), split, &[]));
            }
            checksum::Kind::Pair => all.extend(pair(f.start, &[])),
        }
    }
    let order = patina_cal::import::checksum_order(&all)?;
    Ok(order.into_iter().map(|i| all[i].clone()).collect())
}

/// Run the checks a project runs on its stock image; a failure names the table at fault when
/// it is one table's.
fn check(lib: &Library, id: &str, controller: &str, tables: &str, image: &Image) -> Result<Vec<patina_session::Table>, TableError> {
    let (l, map, _) = parse_own(lib, id, controller, tables)?;
    patina_cal::Registry::new().check_stock(l.tables(), &map, &image.bytes)
}

pub(crate) fn port_definition(lib: &Library, args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        from_project: Option<String>,
        role: Option<String>,
        from_definition: Option<String>,
        from_catalogue: Option<String>,
        from_image: Option<String>,
        image: String,
        id_at: Option<Addr>,
        id_len: Option<u64>,
        name: Option<String>,
    }
    let a: A = parse(args)?;
    let target = load_image(&a.image)?;
    sh_only(lib, "port_definition", &a.image, &target)?;
    let src = source(lib, a.from_project.as_deref(), a.role.as_deref(), a.from_definition.as_deref(), a.from_catalogue.as_deref(), a.from_image.as_deref())?;
    if let (Some(p), Some(_)) = (&a.from_image, &a.from_definition) {
        sh_only(lib, "port_definition", p, &src.image)?;
    }
    let regions = regions(&src.map);
    let ported = port::port(&src.image, &target, &regions);

    let mut def = ControllerToml::parse(&src.controller)?;
    let stem = Path::new(&a.image).file_stem().map_or("image".into(), |s| s.to_string_lossy().into_owned());
    def.set_name(&a.name.clone().unwrap_or_else(|| format!("{} (ported to {stem})", src.name)));
    def.set_calibration(
        target.len() as u64,
        &format!("Ported by Patina from {} to {stem}: addresses found by matching, checksums found on the image. Not verified.", src.name),
    );
    let id_text = match (a.id_at, a.id_len) {
        (Some(at), Some(len)) => {
            let at = at.get()?;
            let bytes = target.values(at, len as usize, 1).ok_or("the ID lies past the end of the image")?;
            Some((at, len, bytes.iter().map(|&b| b as u8 as char).collect::<String>()))
        }
        _ => None,
    };
    def.set_id(id_text.as_ref().map(|(at, len, text)| (*at, *len, text.as_str())));
    // Tables: new addresses, or out.
    let mut report = Vec::new();
    let mut not_ported = Vec::new();
    def.retain_tables(|t| {
        let (id, at) = (t.id().to_string(), t.at().unwrap_or(u64::MAX));
        let Some((r, p)) = regions.iter().zip(&ported).find(|(r, _)| r.name == id && r.data.at == at) else { return false };
        if !p.complete() {
            not_ported.push(json!({ "table": id, "at": hex(at), "why": "not all of its values and axes were found" }));
            return false;
        }
        let d = p.data.as_ref().expect("complete");
        t.set_at(d.at);
        let mut axes_out = Vec::new();
        for (k, key) in ["x", "y"].iter().enumerate() {
            let Some(old) = t.axis_at(key) else { continue };
            // The k-th stored axis in region order (x first).
            let idx = r.axes.iter().position(|b| b.at == old).unwrap_or(k);
            if let Some(Some(pa)) = p.axes.get(idx) {
                t.set_axis_at(key, pa.at);
                axes_out.push(json!({ "axis": key, "at": hex(pa.at), "how": pa.how }));
            }
        }
        t.set_note(&format!("Ported from {:#x} ({}, agreement {:.2}).", at, d.how, d.agreement));
        report
            .push(json!({ "table": id, "from": hex(at), "to": hex(d.at), "how": d.how, "agreement": (d.agreement * 100.0).round() / 100.0, "axes": axes_out }));
        true
    });
    // Checksums found on the target image.
    let found = checksum::find(&target);
    if found.is_empty() {
        return Err(
            "no checksum was found to hold on the image, so a build could not be made safely; find it first (find_checksums, disassemble) and add it by hand"
                .into(),
        );
    }
    def.clear_checksums();
    let checksums = found_checksums(&found)?;
    // Check as a project would, leaving out tables the checks name.
    let id = format!("ported-{}", stem.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>());
    let mut dropped = Vec::new();
    let with_checksums = |def: &ControllerToml| {
        let mut text = def.to_string();
        for c in &checksums {
            text.push('\n');
            text.push_str(&patina_cal::import::checksum_toml(c, None));
        }
        text
    };
    let mut text = with_checksums(&def);
    let checked = loop {
        let named: Vec<&str> = report.iter().filter_map(|r| r["table"].as_str()).collect();
        let e = match check(lib, &id, &text, &src.tables, &target) {
            Ok(t) => break Ok(t.len()),
            Err(e) => e,
        };
        // The table at fault, when it is one of the ported tables.
        match e.table.filter(|t| named.contains(&t.as_str())) {
            Some(t) if dropped.len() < 100 => {
                def.drop_table(&t);
                text = with_checksums(&def);
                report.retain(|r| r["table"] != t.as_str());
                dropped.push(json!({ "table": t, "why": e.message }));
            }
            _ => break Err(e.message),
        }
    };
    Ok(json!({
        "definition_id": id,
        "controller": text,
        "tables_catalogue": src.tables,
        "ported": report,
        "not_ported": not_ported,
        "left_out_by_checks": dropped,
        "checksums": found.iter().map(|f| json!({ "kind": f.kind, "range": [hex(f.start), hex(f.end)], "sum_at": hex(f.sum_at), "xor_at": hex(f.xor_at) })).collect::<Vec<_>>(),
        "check": match checked { Ok(n) => json!({ "ok": true, "tables": n }), Err(e) => json!({ "ok": false, "error": e }) },
        "next": "Review the ported tables (agreement below 1 means the values differ: expected between calibrations, but look at low ones with read_image), then create_project with controller and tables_catalogue. Names and scalings are the first image's; check them before relying on any.",
    }))
}

pub fn check_definition(lib: &Library, args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        image: String,
        definition: String,
        catalogue: Option<String>,
    }
    let a: A = parse(args)?;
    let image = load_image(&a.image)?;
    let cat = a.catalogue.unwrap_or_default();
    match check(lib, "checked-definition", &a.definition, &cat, &image) {
        Ok(tables) => {
            let summary: Vec<Value> = tables
                .iter()
                .map(|t| {
                    let lo = t.values.iter().cloned().fold(f64::MAX, f64::min);
                    let hi = t.values.iter().cloned().fold(f64::MIN, f64::max);
                    json!({ "table": t.id, "unit": t.unit, "rows": t.rows(), "cols": t.cols(), "min": lo, "max": hi })
                })
                .collect();
            Ok(json!({
                "ok": true,
                "tables": summary,
                "note": "Size, checksums, decoding and the round trip (encoding the decoded tables gives the same bytes) all hold on this image.",
            }))
        }
        Err(e) => Ok(json!({ "ok": false, "error": e.message })),
    }
}

pub fn create_project(lib: &Library, args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        image: String,
        definition: String,
        catalogue: Option<String>,
        project: String,
        name: Option<String>,
        vehicle: Option<String>,
        definition_id: Option<String>,
        role: Option<String>,
    }
    let a: A = parse(args)?;
    let image = load_image(&a.image)?;
    let id = a.definition_id.unwrap_or_else(|| "own-definition".into());
    let own = OwnDefinition { id: id.clone(), controller: a.definition, tables: a.catalogue.unwrap_or_default() };
    let dir = Path::new(&a.project);
    let name = a.name.unwrap_or_else(|| dir.file_name().map_or("Project".into(), |n| n.to_string_lossy().into_owned()));
    let how = format!("image file {} with a definition built in Patina", a.image);
    let p = patina_project::start_from_read(
        dir,
        &name,
        a.vehicle.as_deref().unwrap_or(""),
        &id,
        Some(&own),
        a.role.as_deref(),
        &image.bytes,
        &how,
        lib,
        &patina_cal::Registry::new(),
    )?;
    let n = p.tables(None).map_or(0, |t| t.len());
    Ok(json!({
        "project": dir.display().to_string(),
        "slot": p.slots().first().map(|s| s.slot.clone()),
        "tables": n,
        "note": "Stock saved as version 0; the definition is kept in the project. Open it in the app (File › Load project) to review the tables.",
    }))
}

pub(crate) fn compare_images(lib: &Library, args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        image: String,
        other_image: String,
        /// List the tables that have a counterpart too (default: only the count).
        list_matched: Option<bool>,
    }
    let a: A = parse(args)?;
    let image = load_image(&a.image)?;
    sh_only(lib, "compare_images", &a.image, &image)?;
    let other = load_image(&a.other_image)?;
    sh_only(lib, "compare_images", &a.other_image, &other)?;
    let (_, found) = maps::find(&image);
    let regions = port::regions_of(&found);
    let placed = port::port(&image, &other, &regions);
    let mut new = Vec::new();
    let mut matched = Vec::new();
    for (m, p) in found.iter().zip(&placed) {
        let shape: Vec<String> = m.axes.iter().map(|x| format!("{}", x.values.len())).collect();
        match &p.data {
            Some(d) => matched.push(json!({
                "data": hex(m.data), "other": hex(d.at), "how": d.how,
                "agreement": (d.agreement * 100.0).round() / 100.0,
            })),
            None => new.push(json!({
                "data": hex(m.data),
                "shape": shape.join("x"),
                "element_bytes": m.element,
                "axes": m.axes.iter().map(|x| json!({ "at": hex(x.addr), "element_bytes": x.size, "values": x.values })).collect::<Vec<_>>(),
                "routine": hex(m.routine),
                "looked_up_at": m.calls.iter().map(|c| hex(*c)).collect::<Vec<_>>(),
                "inputs": m.inputs,
            })),
        }
    }
    let mut out = json!({
        "tables": found.len(),
        "with_counterpart": matched.len(),
        "without_counterpart": new,
        "note": "Tables the code of the first image looks up, each searched for in the other image \
                 (identical bytes, the same lookup, or position between tables found). Those \
                 without a counterpart are new in the first image, or changed beyond \
                 recognition: look at their inputs and the code around their lookups \
                 (find_references, disassemble) to see what they are for.",
    });
    if a.list_matched.unwrap_or(false) {
        out["matched"] = json!(matched);
    }
    Ok(out)
}

pub fn update_definition(lib: &Library, args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        project: String,
        role: Option<String>,
        definition: String,
        catalogue: Option<String>,
        rationale: Option<String>,
    }
    let a: A = parse(args)?;
    let reg = patina_cal::Registry::new();
    let dir = Path::new(&a.project);
    let mut p = patina_project::Project::open(dir, lib, &reg)?;
    let slot = match a.role {
        Some(s) => s,
        None => match p.slots().as_slice() {
            [one] => one.slot.clone(),
            many => {
                return Err(format!(
                    "the project has several controllers ({}); give slot",
                    many.iter().map(|s| s.slot.as_str()).collect::<Vec<_>>().join(", ")
                ));
            }
        },
    };
    let tables = match a.catalogue {
        Some(t) => t,
        None => {
            let path = dir.join(&slot).join("definition").join("tables.toml");
            if path.is_file() { std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))? } else { String::new() }
        }
    };
    match p.set_definition(lib, &reg, &slot, &a.definition, &tables, a.rationale.as_deref().unwrap_or(""))? {
        Some(v) => Ok(json!({
            "version": v.number,
            "id": v.short(),
            "tables": p.tables(None).map_or(0, |t| t.len()),
            "note": "Saved as a version; table values are unchanged. A Patina window that has this project open shows the change once the project is opened again.",
        })),
        None => Ok(json!({ "version": null, "note": "The definition is unchanged: nothing saved." })),
    }
}

// ---------------------------------------------------------------- CAN

use patina_re::analysis::can;

/// find_can_messages' arguments.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CanArgs {
    image: String,
    /// Also follow what the code does with each message (implied by `ids` or `direction`).
    trace: Option<bool>,
    ids: Option<Vec<Addr>>,
    direction: Option<String>,
    /// The controller's role: messages its role sends are "sent".
    role: Option<String>,
    message_set: Option<String>,
    other_image: Option<String>,
}

/// find_can_messages: the identifier tables alone, or (trace, ids, direction) what the code
/// does with each message.
pub(crate) fn find_can_messages(lib: &Library, args: &Value) -> Result<Value, String> {
    let a: CanArgs = parse(args)?;
    let image = load_image(&a.image)?;
    sh_only(lib, "find_can_messages", &a.image, &image)?;
    let other = match &a.other_image {
        Some(p) => {
            let o = load_image(p)?;
            sh_only(lib, "find_can_messages", p, &o)?;
            Some(o)
        }
        None => None,
    };
    let traced = a.trace.unwrap_or(false) || a.ids.is_some() || a.direction.is_some();
    if traced { trace_can_messages(lib, a, &image, other.as_ref()) } else { find_can_ids(lib, a, &image, other.as_ref()) }
}

/// The identifier tables of `image` (and what differs in `other`).
fn find_can_ids(lib: &Library, a: CanArgs, image: &Image, other: Option<&Image>) -> Result<Value, String> {
    let role = a.role.unwrap_or_else(|| "ecm".into());
    let (info, known) = known_messages(lib, &role, a.message_set.as_deref())?;
    let tables = can::find(image, &known);
    let describe = |t: &can::IdTable| {
        let entries: Vec<Value> = t
            .entries
            .iter()
            .map(|e| {
                let k = info.get(&e.id);
                json!({
                    "id": format!("{:#05x}", e.id),
                    "at": hex(e.at),
                    "message": k.map(|k| format!("{} ({})", k.name, k.set)),
                    "direction": match e.sent { Some(true) => "sent", Some(false) => "received", None => "unknown" },
                    "direction_value": e.other,
                    "length": e.dlc,
                })
            })
            .collect();
        let fields: Vec<Value> = t
            .fields
            .iter()
            .map(|f| {
                let mut v = json!({ "offset_from_id": f.offset, "kind": f.kind, "checked_against": f.checked });
                if f.kind == can::FieldKind::Direction {
                    v["sent_value"] = json!(f.sent);
                    v["received_value"] = json!(f.received);
                }
                if !f.disagree.is_empty() {
                    v["disagrees"] = json!(
                        f.disagree
                            .iter()
                            .map(|id| {
                                let image = t.entries.iter().find(|e| e.id == *id).and_then(|e| e.dlc);
                                let k = &info[id];
                                format!("{id:#05x} {}: {} bytes here, {} in message set {}", k.name, image.map_or("?".into(), |d| d.to_string()), k.dlc, k.set)
                            })
                            .collect::<Vec<_>>()
                    );
                }
                v
            })
            .collect();
        json!({
            "at": hex(t.at),
            "stride": t.stride,
            "encoding": t.encoding,
            "entries": entries,
            "empty_slots": t.empty,
            "known": t.known,
            "fields": fields,
            "references": patina_re::analysis::code::references(image, t.at as u32).iter().filter_map(|r| r.at.map(hex)).collect::<Vec<_>>(),
        })
    };
    let ids_of = |ts: &[can::IdTable]| -> BTreeMap<u16, Option<bool>> {
        let mut m = BTreeMap::new();
        for t in ts {
            for e in &t.entries {
                m.entry(e.id).or_insert(e.sent);
            }
        }
        m
    };
    let here = ids_of(&tables);
    let list = |pick: &dyn Fn(&Option<bool>) -> bool| -> Vec<String> { here.iter().filter(|(_, s)| pick(s)).map(|(id, _)| format!("{id:#05x}")).collect() };
    let mut out = json!({
        "controller": role,
        "tables": tables.iter().map(describe).collect::<Vec<Value>>(),
        "sends": list(&|s| *s == Some(true)),
        "receives": list(&|s| *s == Some(false)),
        "direction_unknown": list(&|s| s.is_none()),
        "note": "Tables found from identifiers in Patina's message sets; each entry's other fields \
                 (direction, length) are learned from the known messages and applied to the rest. \
                 'disagrees' means the image and the message set differ for that message on this \
                 controller. Identifiers without a message name are messages Patina does not \
                 describe yet. Several tables can be the same list read twice; the first with \
                 learned fields is usually the controller's message-box setup.",
    });
    if let Some(o) = other {
        let there = ids_of(&can::find(o, &known));
        let fmt = |m: &BTreeMap<u16, Option<bool>>, other: &BTreeMap<u16, Option<bool>>| -> Vec<Value> {
            m.iter()
                .filter(|(id, _)| !other.contains_key(id))
                .map(|(id, s)| {
                    json!({
                        "id": format!("{id:#05x}"),
                        "message": info.get(id).map(|k| k.name.clone()),
                        "direction": match s { Some(true) => "sent", Some(false) => "received", None => "unknown" },
                    })
                })
                .collect()
        };
        out["only_here"] = json!(fmt(&here, &there));
        out["only_in_other"] = json!(fmt(&there, &here));
    }
    Ok(out)
}

/// A message one of Patina's message sets describes.
struct KnownMessage {
    /// The message set's id.
    set: String,
    name: String,
    sender: Option<String>,
    dlc: u8,
}

/// Messages known from Patina's message sets, by identifier, and the same as starting points
/// for [`can::find`].
fn known_messages(lib: &Library, role: &str, set: Option<&str>) -> Result<(BTreeMap<u16, KnownMessage>, Vec<can::Known>), String> {
    let sets: Vec<_> = match set {
        Some(id) => vec![lib.message_sets().get(id).ok_or_else(|| format!("no message set '{id}' (list_definitions lists them)"))?],
        None => lib.message_sets().values().collect(),
    };
    let mut info = BTreeMap::new();
    for s in &sets {
        for m in s.messages.iter().filter(|m| !m.extended && m.id <= 0x7ff) {
            info.insert(m.id as u16, KnownMessage { set: s.id.clone(), name: m.name.clone(), sender: m.sender.clone(), dlc: m.dlc });
        }
    }
    if info.is_empty() {
        return Err("no 11-bit messages are known to start from".into());
    }
    let known = info.iter().map(|(&id, k)| can::Known { id, sent: k.sender.as_ref().map(|s| s == role), dlc: Some(k.dlc) }).collect();
    Ok((info, known))
}

/// The table a controller sets its message boxes up from: the one with learned fields and the
/// most known messages.
fn main_table(image: &Image, known: &[can::Known]) -> Result<can::IdTable, String> {
    can::find(image, known)
        .into_iter()
        .max_by_key(|t| (t.fields.len(), t.known))
        .ok_or_else(|| "no CAN message table found (find_can_messages shows what was searched)".into())
}

/// The differences between two images' versions of a sent message, signal by signal: signals
/// compared on their place (bytes and bits) and their shape (the expression with addresses left
/// out, since the two images keep their variables at different places).
fn compare_signals(f: &can::MessageFlow, g: &can::MessageFlow) -> Vec<String> {
    let mut d = Vec::new();
    if f.sent != g.sent {
        d.push(format!("sent {}, {} there", if f.sent { "here" } else { "there" }, if g.sent { "sent" } else { "received" }));
        return d;
    }
    let (lf, lg) = (f.buffer.map_or(0, |b| b.1), g.buffer.map_or(0, |b| b.1));
    if lf != lg {
        d.push(format!("length {lf} here, {lg} there"));
    }
    let place = |x: &can::Signal| x.bytes.iter().zip(&x.masks).map(|(b, m)| format!("B{b}:{m:02x}")).collect::<Vec<_>>().join(" ");
    // Flag fields (constants only) are compared bit by bit, since images group them
    // differently; other signals on their place and shape.
    let split = |list: &[can::Signal]| {
        let mut bits: BTreeMap<(u8, u8), &'static str> = BTreeMap::new();
        let mut rest: BTreeMap<String, String> = BTreeMap::new();
        for x in list {
            match can::flag_bits(x) {
                Some(v) => bits.extend(v.into_iter().map(|(b, bit, val)| ((b, bit), val))),
                None => {
                    rest.insert(place(x), x.value.clone());
                }
            }
        }
        (bits, rest)
    };
    let (sf, sg) = (can::sent_signals(f), can::sent_signals(g));
    let ((bf, rf), (bg, rg)) = (split(&sf), split(&sg));
    // What a bit that is no flag is: part of a value, or not written at all.
    let covered = |list: &[can::Signal], b: u8, bit: u8| list.iter().any(|x| x.bytes.iter().zip(&x.masks).any(|(k, m)| *k == b && m >> bit & 1 == 1));
    let other = |list: &[can::Signal], b: u8, bit: u8| if covered(list, b, bit) { "part of a value" } else { "not written" };
    for (p, x) in &rf {
        match rg.get(p) {
            None => d.push(format!("{p}: here {x}; no such signal there")),
            Some(y) if can::canonical(x) != can::canonical(y) => d.push(format!("{p}: here {x}; there {y}")),
            _ => {}
        }
    }
    for (p, y) in &rg {
        if !rf.contains_key(p) {
            d.push(format!("{p}: there {y}; no such signal here"));
        }
    }
    // Bits: grouped into runs with the same difference.
    let keys: BTreeSet<(u8, u8)> = bf.keys().chain(bg.keys()).copied().collect();
    let mut runs: Vec<(u8, u8, u8, &str, &str)> = Vec::new();
    for (b, bit) in keys.into_iter().rev() {
        let x = bf.get(&(b, bit)).copied().unwrap_or_else(|| other(&sf, b, bit));
        let y = bg.get(&(b, bit)).copied().unwrap_or_else(|| other(&sg, b, bit));
        if x == "part of a value" && y == "part of a value" {
            continue;
        }
        if x == y {
            continue;
        }
        match runs.last_mut() {
            Some(r) if r.0 == b && r.2 == bit + 1 && r.3 == x && r.4 == y => r.2 = bit,
            _ => runs.push((b, bit, bit, x, y)),
        }
    }
    runs.sort_by_key(|r| (r.0, std::cmp::Reverse(r.1)));
    for (b, hi, lo, x, y) in runs {
        let bits = if hi == lo { format!("bit {hi}") } else { format!("bits {hi}-{lo}") };
        d.push(format!("B{b} {bits}: here {x}, there {y}"));
    }
    if f.unused != g.unused {
        d.push(format!("bytes not filled: {:?} here, {:?} there", f.unused, g.unused));
    }
    d
}

/// What the code of `image` (and of `other`, with the differences) does with each message.
fn trace_can_messages(lib: &Library, a: CanArgs, image: &Image, other: Option<&Image>) -> Result<Value, String> {
    let role = a.role.unwrap_or_else(|| "ecm".into());
    let direction = a.direction.unwrap_or_else(|| "both".into());
    let (want_rx, want_tx) = match direction.as_str() {
        "received" => (true, false),
        "sent" => (false, true),
        "both" => (true, true),
        d => return Err(format!("direction is received, sent or both, not '{d}'")),
    };
    let (info, known) = known_messages(lib, &role, a.message_set.as_deref())?;
    let ids: Option<Vec<u16>> = a.ids.map(|v| v.iter().map(|x| x.u16()).collect()).transpose()?;
    let run = |image: &Image| -> Result<(can::IdTable, Vec<can::MessageFlow>), String> {
        let t = main_table(image, &known)?;
        // Default: every message of the table, in the directions asked for (named ones and
        // ones no message set names yet).
        let which: Vec<u16> = match &ids {
            Some(v) => v.clone(),
            None => t.entries.iter().filter(|e| (e.sent == Some(false) && want_rx) || (e.sent == Some(true) && want_tx)).map(|e| e.id).collect(),
        };
        let span = can::data_span(image, &t);
        let flows = can::message_flows(image, &t, &which, span, &patina_re::analysis::flow::index(image, span));
        Ok((t, flows))
    };
    let (table, flows) = run(image)?;
    let byte_view = |f: &can::MessageFlow| -> Vec<Value> {
        let len = f.buffer.map_or(8, |b| b.1);
        (0..len)
            .map(|k| {
                let stored: Vec<Value> = f
                    .writes
                    .iter()
                    .filter(|w| w.from.contains(&k))
                    .map(|w| {
                        json!({
                            "ram": w.addr.map(|x| hex(u64::from(x))),
                            "size": w.size,
                            "with_bytes": w.from,
                            "value": w.value,
                            "at": hex(w.at),
                        })
                    })
                    .collect();
                let compared: Vec<Value> = f
                    .compares
                    .iter()
                    .filter(|c| c.from.contains(&k))
                    .map(|c| json!({ "with": c.with.map(|x| hex(u64::from(x))), "at": hex(c.at), "text": c.text }))
                    .collect();
                json!({ "byte": k, "stored_to": stored, "compared": compared })
            })
            .collect()
    };
    let signal_json = |x: &can::Signal| {
        json!({
            "bytes": x.bytes,
            "bits": x.masks.iter().map(|m| format!("{m:#04x}")).collect::<Vec<_>>(),
            "value": x.value,
            "sources": x.sources.iter().map(|v| hex(u64::from(*v))).collect::<Vec<_>>(),
            "stores": x.at.iter().map(|v| hex(*v)).collect::<Vec<_>>(),
        })
    };
    let describe = |f: &can::MessageFlow| {
        if f.sent {
            return json!({
                "id": format!("{:#05x}", f.id),
                "direction": "sent",
                "message": info.get(&f.id).map(|k| format!("{} ({})", k.name, k.set)),
                "channel": f.channel,
                "mailbox": f.mailbox,
                "buffer": f.buffer.map(|b| json!({ "at": hex(u64::from(b.0)), "length": b.1 })),
                "fill_routines": f.handlers.iter().map(|h| hex(*h)).collect::<Vec<_>>(),
                "signals": can::sent_signals(f).iter().map(signal_json).collect::<Vec<_>>(),
                "unfilled_bytes": f.unused,
            });
        }
        json!({
            "direction": "received",
            "channel": f.channel,
            "id": format!("{:#05x}", f.id),
            "message": info.get(&f.id).map(|k| format!("{} ({})", k.name, k.set)),
            "mailbox": f.mailbox,
            "buffer": f.buffer.map(|b| json!({ "at": hex(u64::from(b.0)), "length": b.1 })),
            "handlers": f.handlers.iter().map(|h| hex(*h)).collect::<Vec<_>>(),
            "dispatched": f.dispatch.iter().map(|d| json!({ "compare": hex(d.compare), "to": hex(d.handler.unwrap_or(d.path)) })).collect::<Vec<_>>(),
            "bytes": byte_view(f),
            "unused_bytes": f.unused,
            "calls_given_bytes": f.calls.iter().map(|c| json!({
                "at": hex(c.at), "target": c.target.map(hex),
                "args": c.args.iter().map(|(r, b)| (format!("r{r}"), json!(b))).collect::<serde_json::Map<_, _>>(),
            })).collect::<Vec<_>>(),
        })
    };
    let mut out = json!({
        "table": hex(table.at),
        "messages": flows.iter().map(describe).collect::<Vec<_>>(),
        "note": "Buffers are found from the code's own accesses: record base + offset + size × message \
                 box, the layout under which each message's bytes are touched by a few routines of its \
                 own (where the code picks a routine by comparing the identifier, that one). A received \
                 message is followed from its buffer through the routines reading it to the RAM each \
                 byte is stored in ('value': B3 is byte 3, B0_1 bytes 0-1 big-endian) and the constants \
                 it is compared with. A sent message is followed backwards: every store into its buffer, \
                 split into signals (bits per byte; a high byte next to a low byte joined into one \
                 value) with what fills them — mem16[a] a RAM variable, an address inside the image a \
                 calibration value, call_x(...) a routine's result, one_of(...) flag values set in \
                 different places, either(...) values from different paths, ? where the walk lost track. \
                 Loops are not followed round. Check a finding by running the routine (run_routine).",
    });
    if let Some(o) = other {
        let (_, theirs) = run(o)?;
        let mut diffs = Vec::new();
        for f in &flows {
            let Some(g) = theirs.iter().find(|g| g.id == f.id && g.mailbox.is_some()) else {
                diffs.push(json!({ "id": format!("{:#05x}", f.id), "difference": "not exchanged by the other image" }));
                continue;
            };
            if f.sent || g.sent {
                diffs.push(json!({ "id": format!("{:#05x}", f.id), "direction": "sent", "differences": compare_signals(f, g) }));
                continue;
            }
            let (lf, lg) = (f.buffer.map_or(0, |b| b.1), g.buffer.map_or(0, |b| b.1));
            let mut d = Vec::new();
            if lf != lg {
                d.push(format!("length {lf} here, {lg} there"));
            }
            if g.handlers.is_empty() {
                d.push("no handler found there".into());
            }
            for k in 0..lf.max(lg) {
                let n = |x: &can::MessageFlow| x.writes.iter().filter(|w| w.from.contains(&k)).count();
                let c = |x: &can::MessageFlow| -> BTreeSet<u32> { x.compares.iter().filter(|c| c.from.contains(&k)).filter_map(|c| c.with).collect() };
                let (uf, ug) = (f.unused.contains(&k) || k >= lf, g.unused.contains(&k) || k >= lg);
                if uf != ug {
                    d.push(format!("byte {k}: {} here, {} there", if uf { "unused" } else { "used" }, if ug { "unused" } else { "used" }));
                } else if !uf && n(f) != n(g) {
                    d.push(format!("byte {k}: stored to {} places here, {} there", n(f), n(g)));
                }
                if !uf && !ug && c(f) != c(g) {
                    let fmt = |s: BTreeSet<u32>| s.iter().map(|x| format!("{x:#x}")).collect::<Vec<_>>().join(", ");
                    d.push(format!("byte {k}: compared with [{}] here, [{}] there", fmt(c(f)), fmt(c(g))));
                }
            }
            diffs.push(json!({ "id": format!("{:#05x}", f.id), "differences": d }));
        }
        out["other"] = json!({ "messages": theirs.iter().map(describe).collect::<Vec<_>>() });
        out["compared"] = json!(diffs);
    }
    Ok(out)
}

// ---------------------------------------------------------------- running code

use patina_re::sh::emu;

/// Bytes given as hex text ("00a1ff").
fn hex_text(h: &str, what: &str) -> Result<Vec<u8>, String> {
    let h: String = h.chars().filter(|c| !c.is_whitespace()).collect();
    if !h.len().is_multiple_of(2) {
        return Err(format!("{what}: an even number of hex digits"));
    }
    (0..h.len()).step_by(2).map(|i| u8::from_str_radix(&h[i..i + 2], 16)).collect::<Result<_, _>>().map_err(|_| format!("{what}: bytes are hex text"))
}

/// run_routine on an SH-2 image.
pub(crate) fn run_routine(image: &Image, a: RunArgs) -> Result<Value, String> {
    let mut m = emu::Machine::new(image);
    m.fill = a.fill.unwrap_or(0);
    m.trace_limit = a.trace.unwrap_or(0).min(5000);
    for (name, v) in a.registers.unwrap_or_default() {
        let v = v.u32()?;
        let k = name.trim().to_ascii_lowercase();
        match k.as_str() {
            "pr" => m.pr = v,
            "gbr" => m.gbr = v,
            "vbr" => m.vbr = v,
            "mach" => m.mach = v,
            "macl" => m.macl = v,
            "fpul" => m.fpul = v,
            "sr" => m.sr = v & 0x3f3,
            "sp" => m.r[15] = v,
            _ => match (k.strip_prefix("fr"), k.strip_prefix('r')) {
                (Some(i), _) => *m.fr.get_mut(i.parse::<usize>().map_err(|_| format!("no register {name}"))?).ok_or(format!("no register {name}"))? = v,
                (None, Some(i)) => *m.r.get_mut(i.parse::<usize>().map_err(|_| format!("no register {name}"))?).ok_or(format!("no register {name}"))? = v,
                _ => return Err(format!("no register {name} (r0-r15, sp, pr, gbr, vbr, mach, macl, fpul, fr0-fr15, sr)")),
            },
        }
    }
    for e in a.memory.unwrap_or_default() {
        let (at, bytes) = e.bytes()?;
        m.set_memory(at, &bytes);
    }
    for s in a.stubs.unwrap_or_default() {
        if s.d0.is_some() {
            return Err("invalid arguments: a stub's d0 is a CPU32 register; an SH-2 routine returns in r0".into());
        }
        m.stubs.insert(s.address.u32()?, s.r0.as_ref().map(Addr::u32).transpose()?.unwrap_or(0));
    }
    for s in a.stop_at.unwrap_or_default() {
        m.stop_at.insert(s.u32()?);
    }
    let start = a.start.u32()?;
    m.call(start);
    let stop = m.run(a.max_steps.unwrap_or(200_000).clamp(1, 50_000_000));
    let h32 = |v: u32| format!("{v:#x}");
    let access = |x: &emu::Access| json!({ "pc": h32(x.pc), "address": h32(x.addr), "size": x.size, "value": h32(x.value) });
    let mut regs = serde_json::Map::new();
    for (i, r) in m.r.iter().enumerate() {
        regs.insert(format!("r{i}"), json!(h32(*r)));
    }
    regs.insert("pr".into(), json!(h32(m.pr)));
    regs.insert("T".into(), json!(m.sr & 1));
    regs.insert("macl".into(), json!(h32(m.macl)));
    regs.insert("mach".into(), json!(h32(m.mach)));
    regs.insert("fpul".into(), json!(h32(m.fpul)));
    let fr: Vec<f32> = m.fr.iter().map(|b| f32::from_bits(*b)).collect();
    if fr.iter().any(|v| *v != 0.0) {
        regs.insert("fr".into(), json!(fr));
    }
    const SHOW: usize = 2000;
    let written: Vec<Value> = m.written().iter().map(|(ad, (size, v))| json!({ "address": h32(*ad), "size": size, "value": h32(*v) })).collect();
    Ok(json!({
        "stop": stop,
        "steps": m.cycle,
        "registers": regs,
        "memory_written": written,
        "inputs": m.inputs.iter().take(SHOW).map(access).collect::<Vec<_>>(),
        "inputs_total": m.inputs.len(),
        "writes_in_order": m.writes.iter().take(SHOW).map(access).collect::<Vec<_>>(),
        "writes_total": m.writes.len(),
        "flash_writes": m.rom_writes.iter().take(SHOW).map(access).collect::<Vec<_>>(),
        "calls": m.calls.iter().take(SHOW).map(|c| json!({ "at": h32(c.at), "target": h32(c.target), "depth": c.depth, "stubbed": c.stubbed })).collect::<Vec<_>>(),
        "calls_total": m.calls.len(),
        "trace": m.trace,
        "note": "The routine ran in an SH-2/SH-2E interpreter on a copy of the image (the file is not \
                 changed; memory inside the image's range is a patch to the copy). It was called with \
                 PR at 0x0f000000, so reaching that is 'returned'. Memory nothing set reads as fill \
                 (default 0) and each such read is listed under inputs: they are what the result depends \
                 on — set them (memory) and run again. Calls run in full unless stubbed. The chip's \
                 hardware is not modelled: its registers read as given, so a loop waiting on hardware \
                 ends at max_steps. memory_written leaves out the routine's own stack frame.",
    }))
}

// ---------------------------------------------------------------- variables

/// The width a source is read at in `expr` (`mem16[0x…]` → 2), 2 when not shown.
fn read_width(expr: &str, addr: u32) -> u8 {
    let at = format!("[{addr:#x}]");
    for (name, w) in [("mem8", 1u8), ("mem16", 2), ("mem32", 4)] {
        if expr.contains(&format!("{name}{at}")) {
            return w;
        }
    }
    2
}

/// trace_variable on an SH-2 image.
pub(crate) fn trace_variable(image: &Image, a: &TraceArgs) -> Result<Value, String> {
    let size = a.size.unwrap_or(2);
    if a.bit.is_some_and(|b| u32::from(b) >= 8 * u32::from(size)) {
        return Err("bit is past the variable's width".into());
    }
    if ![1, 2, 4].contains(&size) {
        return Err("size is 1, 2 or 4".into());
    }
    let depth = a.depth.unwrap_or(1).clamp(1, 4);
    let span = patina_re::analysis::flow::calibration_span(image);
    let idx = patina_re::analysis::flow::index(image, span);
    // Breadth first from the variable asked for through the RAM it is computed from.
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    let mut queue = std::collections::VecDeque::from([(a.address.u32()?, size, 1u8)]);
    while let Some((addr, size, level)) = queue.pop_front() {
        if !seen.insert(addr) || out.len() >= 40 {
            continue;
        }
        let ws = patina_re::analysis::flow::writers(image, &idx, addr, size);
        let readers = patina_re::analysis::flow::readers(&idx, addr, size);
        if level < depth {
            for w in &ws {
                for &s in &w.sources {
                    if !image.holds(u64::from(s)) && !seen.contains(&s) {
                        queue.push_back((s, read_width(&w.value, s), level + 1));
                    }
                }
            }
        }
        // What the readers of the variable asked about do with it.
        let mut uses = Vec::new();
        if level == 1 {
            for &r in &readers {
                let entry: Vec<(u8, u32)> = idx.entries(r, addr, size).iter().flatten().map(|(_, p)| (p.reg, p.addr)).take(1).collect();
                let t = patina_re::analysis::flow::trace(image, r, Some((addr, size)), &entry);
                // Whether a value depends on the bit asked for (any value made from the
                // variable, when no bit was asked for). The walk names the variable's bytes B0,
                // B1… (big-endian) and runs of them B0_1…
                let depends = |e: &str| match a.bit {
                    None => true,
                    Some(b) => {
                        let (b, last) = (u32::from(b), u32::from(size) - 1);
                        let byte = last - b / 8;
                        let whole = if size > 1 { format!("B0_{last}") } else { "B0".into() };
                        patina_re::analysis::flow::influence(e, &format!("B{byte}")) >> (b % 8) & 1 == 1
                            || (size > 1 && patina_re::analysis::flow::influence(e, &whole) >> b & 1 == 1)
                    }
                };
                let compares: Vec<Value> =
                    t.compares.iter().filter(|c| depends(&c.expr)).map(|c| json!({ "at": hex(c.at), "text": c.text, "tests": c.expr })).collect();
                let stores: Vec<Value> = t
                    .writes
                    .iter()
                    .filter(|w| w.addr != Some(addr) && depends(&w.value))
                    .map(|w| json!({ "at": hex(w.at), "ram": w.addr.map(|x| hex(u64::from(x))), "value": w.value }))
                    .collect();
                if !compares.is_empty() || !stores.is_empty() {
                    uses.push(json!({ "routine": hex(r), "tests": compares, "stores": stores }));
                }
            }
        }
        out.push(json!({
            "address": hex(u64::from(addr)),
            "size": size,
            "level": level,
            "uses": uses,
            "written": ws.iter().map(|w| json!({
                "routine": hex(w.routine),
                "at": hex(w.at),
                "bytes": w.bytes,
                "value": w.value,
                "through_pointer": w.via.as_ref().map(|(caller, p)| json!({
                    "caller": hex(*caller),
                    "call": hex(p.at),
                    "pointer_in": format!("r{}", p.reg),
                    "pointer": hex(u64::from(p.addr)),
                    "arguments": p.args,
                })),
                "sources": w.sources.iter().map(|s| {
                    let s = u64::from(*s);
                    if image.holds(s) { format!("{} (calibration)", hex(s)) } else { hex(s) }
                }).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "read_by": readers.iter().take(40).map(|r| hex(*r)).collect::<Vec<_>>(),
            "readers_total": readers.len(),
        }));
    }
    Ok(json!({
        "variables": out,
        "note": "Every store the code makes to the variable at a known address, with what the stored \
                 value is made of (as in find_can_messages: mem16[a] a RAM variable, addresses inside \
                 the image calibration, call_x(...) a routine's result, either(...) values from \
                 different paths, ? where the walk lost track; 'self' is the variable's own value). \
                 'uses': for each routine reading the variable asked about, its tests of the value \
                 and where it stores values made from it (with bit: only those that bit can affect, \
                 through masks and shifts; B0 is the variable's first byte). \
                 With depth > 1 the RAM variables it is computed from are traced the same way. Stores \
                 through a pointer the walk cannot resolve are not found. Run a writer (run_routine) to \
                 check a value.",
    }))
}

// ---------------------------------------------------------------- find_references

/// The instruction-set family of an image: the `cpu` argument, else the chip its definition
/// names (its `[sim]` board's, or its identity's).
fn image_family(lib: &Library, image: &Image, cpu: Option<&str>) -> Result<&'static str, String> {
    // One rule for every image tool: the cpu given, else the identifying definition's chip,
    // else the vector table (crate::discover32::arch_of).
    crate::discover32::arch_of(lib, image, cpu).map(|(a, _)| a.name())
}

pub fn find_references(e: &crate::Engine, args: &Value) -> Result<Value, String> {
    use patina_re::{
        analysis::flow,
        analysis::xref::{self, Code32},
    };
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        image: String,
        address: Addr,
        size: Option<u32>,
        cpu: Option<String>,
        context: Option<usize>,
        limit: Option<usize>,
        offset: Option<usize>,
    }
    let a: A = parse(args)?;
    let image = load_image(&a.image)?;
    let addr = a.address.u32()?;
    let skip = a.offset.unwrap_or(0);
    let size = a.size.unwrap_or(1).clamp(1, 0x1_0000);
    let n = a.context.unwrap_or(2).min(8);
    let max = a.limit.unwrap_or(100).clamp(1, 500);
    let family = image_family(&e.library, &image, a.cpu.as_deref())?;
    type Context = Box<dyn Fn(u64) -> (Vec<String>, Vec<String>)>;
    let (refs, contexts, note): (Vec<xref::Xref>, Context, &str) = match family {
        "cpu32" => {
            let code = Code32::walk(&image);
            let refs = code.xrefs(&image, addr, size);
            let image = image.clone();
            (
                refs,
                Box::new(move |at| code.context(&image, at as u32, n)),
                "From a walk of the code from its vectors, the routines they call, tables of routine \
                 addresses and code addresses the code loads as constants; address registers loaded \
                 with constants (or from the flash) are followed, so (d,An) accesses count. Entries \
                 with reached = false were found only by decoding the image straight through, and \
                 may be data.",
            )
        }
        "sh2" => {
            let idx = flow::index(&image, flow::calibration_span(&image));
            let refs = xref::sh(&image, &idx, addr, size);
            let image = image.clone();
            (
                refs,
                Box::new(move |at| xref::sh_context(&image, at, n)),
                "Reads and writes of RAM and registers outside the calibration (through literal \
                 pools, pointers passed to routines and GBR), literal-pool slots holding an \
                 address in the range (access address; calibration is reached this way, see \
                 find_references for the values a lookup is given) and calls into it.",
            )
        }
        _ => return Err("find_references: the SH-2A is not analysed yet (the analyses assume the SH-2E)".into()),
    };
    let total = refs.len();
    let list: Vec<Value> = refs
        .into_iter()
        .skip(skip)
        .take(max)
        .map(|x| {
            let (before, after) = contexts(x.at);
            json!({
                "at": hex(x.at),
                "access": x.access,
                "address": hex(u64::from(x.addr)),
                "size": x.size,
                "via": x.via,
                "routine": x.routine.map(hex),
                "reached": x.reached,
                "instruction": x.text,
                "known": x.known,
                "before": before,
                "after": after,
            })
        })
        .collect();
    let shown = list.len();
    let mut out = json!({ "cpu": family, "address": hex(u64::from(addr)), "size": size, "count": total, "references": list, "note": note });
    if skip > 0 || skip + shown < total {
        out["offset"] = json!(skip);
    }
    if skip + shown < total {
        out["truncated"] = json!(format!(
            "{total} references, {}–{} shown: offset {} for the next",
            skip + 1,
            skip + shown,
            skip + shown
        ));
    }
    Ok(out)
}

// ------------------------------------------------------------ bring-up

use patina_re::board::{Frame, Target, Wire};
use patina_re::bringup;

/// A frame to give the controller during a run.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FrameIn {
    /// When, emulated ms from the start of the run.
    at_ms: f64,
    /// CAN: the identifier. J1850: omitted (`data` is the whole frame, header first).
    id: Option<Addr>,
    /// The frame's bytes as hex text.
    data: Option<String>,
    /// CAN: a diagnostic request (service and its bytes) sent as one ISO-TP single frame,
    /// padded to 8 bytes; J1850: the request after the functional header 68 6A F1.
    request: Option<String>,
    /// CAN: the chip's CAN controller (default: the diagnostic one).
    controller: Option<usize>,
}

/// The frames to send, made for the controller's network.
fn frames_in(t: &dyn Target, given: Vec<FrameIn>) -> Result<Vec<(f64, Frame)>, String> {
    given
        .into_iter()
        .map(|f| {
            let bytes = match (&f.data, &f.request) {
                (Some(d), None) => hex_text(d, "data")?,
                (None, Some(r)) => hex_text(r, "request")?,
                _ => return Err("each frame: data or request".into()),
            };
            let frame = match t.wire() {
                Some(Wire::J1850) => {
                    let mut all = if f.request.is_some() { patina_obd::J1850_FUNCTIONAL.to_vec() } else { Vec::new() };
                    all.extend(bytes);
                    if all.len() < 4 || all.len() > 11 {
                        return Err("a J1850 frame: 4 to 11 bytes, header first".into());
                    }
                    Frame { bus: 0, id: u32::from_be_bytes([0, all[0], all[1], all[2]]), data: all[3..].to_vec() }
                }
                wire => {
                    let k = f.controller.or(match wire {
                        Some(Wire::Can(k)) => Some(k),
                        _ => None,
                    });
                    let k = k.ok_or("controller: this board's diagnostic CAN controller is not known; give one")?;
                    let id = f.id.as_ref().map_or(Ok(0x7e0), Addr::get)? as u32;
                    if id > 0x7ff {
                        return Err(format!("id {id:#x}: standard 11-bit identifiers"));
                    }
                    let data = if f.request.is_some() {
                        if bytes.is_empty() || bytes.len() > 7 {
                            return Err("request: 1 to 7 bytes (a single frame)".into());
                        }
                        let mut d = vec![bytes.len() as u8];
                        d.extend(bytes);
                        d.resize(8, 0);
                        d
                    } else if bytes.len() > 8 {
                        return Err("data: at most 8 bytes".into());
                    } else {
                        bytes
                    };
                    Frame { bus: k, id, data }
                }
            };
            Ok((f.at_ms, frame))
        })
        .collect()
}

/// An image on its rig (or a named / bare board), ready to run from reset; `without_timers`:
/// SH7058 timers (ATU channels by name, e.g. "1B") taken off the chip, to see what the
/// firmware does without them.
fn target(lib: &Library, image: &Image, board: Option<&str>, without_timers: &[String]) -> Result<(Box<dyn Target>, String), String> {
    use patina_re::rig;
    use patina_re::sh::sh7058::board::{Board, Sim};
    let rig = match board {
        Some("bare") => None,
        Some(b) => {
            let id = lib.controller(b).map(|c| c.id.clone()).ok_or_else(|| format!("board '{b}': not a controller definition (or bare)"))?;
            Some(rig::Rig::load(lib, &id, None)?)
        }
        None => {
            Some(rig::for_image(lib, &image.bytes).map_err(|e| format!("{e}; or give board (a controller id, or bare for an SH7058 with nothing around it)"))?)
        }
    };
    let (sim, name) = match rig {
        None => (Sim::new(image, &Board::bare()), "bare SH7058".to_string()),
        Some(r) if r.cpu == rig::Chip::Sh7058 => (r.start(image, &rig::EcuState::default())?, format!("{} ({})", r.controller, r.cpu)),
        Some(r) => {
            if !without_timers.is_empty() {
                return Err(format!("without_timers: only an SH7058 board has them ({} runs on an {})", r.controller, r.cpu));
            }
            return Ok((Box::new(r.start32(image)?), format!("{} ({})", r.controller, r.cpu)));
        }
    };
    {
        let mut chip = sim.chip.borrow_mut();
        for n in without_timers {
            let before = chip.timers.len();
            chip.timers.retain(|x| x.name != n.as_str());
            if chip.timers.len() == before {
                return Err(format!("without_timers: no timer '{n}' (the chip has {})", chip.timers.iter().map(|x| x.name).collect::<Vec<_>>().join(", ")));
            }
        }
    }
    Ok((Box::new(sim), name))
}

fn frame_id(t: &dyn Target, bus: usize, id: u32) -> Value {
    match t.wire() {
        Some(Wire::J1850) => json!(format!("{:06x}", id)),
        _ => json!({ "controller": bus, "id": format!("{id:#05x}") }),
    }
}

pub fn check_board(e: &crate::Engine, args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        image: String,
        duration_ms: Option<f64>,
        board: Option<String>,
        frames: Option<Vec<FrameIn>>,
        /// SH7058 timers (ATU channels by name, e.g. "1B") to take off the chip.
        without_timers: Option<Vec<String>>,
        codes: Option<bool>,
        /// A candump log of the real vehicle's bus to compare the frames sent with.
        capture: Option<String>,
    }
    let a: A = parse(args)?;
    let ms = a.duration_ms.unwrap_or(2000.0);
    if !(1.0..=60_000.0).contains(&ms) {
        return Err("duration_ms: 1 to 60000".into());
    }
    let capture = match &a.capture {
        Some(path) => {
            let text = std::fs::read_to_string(path).map_err(|e| format!("capture {path}: {e}"))?;
            Some(patina_core::can::read_candump(&text).map_err(|e| format!("capture {path}: {e}"))?)
        }
        None => None,
    };
    let image = load_image(&a.image)?;
    let removed = a.without_timers.unwrap_or_default();
    let (mut t, board) = target(&e.library, &image, a.board.as_deref(), &removed)?;
    let sends = frames_in(t.as_ref(), a.frames.unwrap_or_default())?;
    let r = bringup::observe(t.as_mut(), ms, &sends);
    let codes = if a.codes.unwrap_or(true) && r.stop.is_none() {
        let mut out = serde_json::Map::new();
        for (name, svc) in [("stored", 0x03u8), ("pending", 0x07)] {
            out.insert(
                name.into(),
                match bringup::ask_codes(t.as_mut(), svc, 300.0) {
                    Ok(c) => json!(
                        c.iter()
                            .map(|(node, b)| {
                                let d = patina_obd::dtc::Dtc::from_bytes(b[0], b[1]);
                                json!({ "node": format!("{node:#x}"), "description": e.library.describe_dtc(&d.code), "code": d.code })
                            })
                            .collect::<Vec<_>>()
                    ),
                    Err(x) => json!(x),
                },
            );
        }
        Value::Object(out)
    } else {
        Value::Null
    };
    let t = t.as_ref();
    let capture = capture.map(|c| {
        let c = bringup::against_capture(&r.sent, &c);
        json!({
            "frames": c.capture_frames,
            "seconds": c.capture_seconds,
            "compared": c.compared.iter().map(|x| json!({
                "frame": frame_id(t, x.bus, x.id),
                "period_ms": x.period_ms,
                "capture_period_ms": x.capture_period_ms,
                "len": x.len,
                "capture_len": x.capture_len,
                "bytes": x.bytes,
                "capture_bytes": x.capture_bytes,
                "differ": x.differ,
            })).collect::<Vec<_>>(),
            "not_in_capture": c.not_in_capture.iter().map(|(bus, id)| frame_id(t, *bus, *id)).collect::<Vec<_>>(),
            "capture_only": c.capture_only.iter().map(|(id, p)| json!({ "id": hex(u64::from(*id)), "period_ms": p })).collect::<Vec<_>>(),
        })
    });
    let vec = |v: &bringup::Vector| json!({ "vbr": hex(u64::from(v.vbr)), "vector": v.vector, "handler": hex(u64::from(v.handler)), "taken": v.taken });
    let reg = |x: &bringup::Register| json!({ "address": hex(u64::from(x.addr)), "reads": x.reads, "writes": x.writes, "unit": x.unit });
    Ok(json!({
        "board": board,
        "without_timers": removed,
        "ms": r.ms,
        "stop": r.stop,
        "pc": hex(u64::from(r.pc)),
        "asleep": r.asleep,
        "spins": r.spins.iter().map(|s| json!({
            "from": hex(u64::from(s.from)),
            "to": hex(u64::from(s.to)),
            "kind": s.kind,
            "share": s.share,
            "first_ms": s.first_ms,
            "last_ms": s.last_ms,
            "at_end": s.at_end,
            "masks": s.masks.iter().map(|m| hex(u64::from(*m))).collect::<Vec<_>>(),
            "polls": s.polls.iter().map(|p| json!({
                "address": hex(u64::from(p.addr)),
                "size": p.size,
                "reads": p.reads,
                "values": p.values.iter().map(|v| hex(u64::from(*v))).collect::<Vec<_>>(),
                "what": p.what,
                "unmodelled": p.unmodelled,
            })).collect::<Vec<_>>(),
            "scanned": s.scanned.map(|(a, b, n)| json!({ "from": hex(u64::from(a)), "to": hex(u64::from(b)), "addresses": n })),
            "code": s.code,
        })).collect::<Vec<_>>(),
        "never_taken": r.never_taken.iter().map(vec).collect::<Vec<_>>(),
        "taken": r.taken.iter().map(vec).collect::<Vec<_>>(),
        "vbrs": r.vbrs.iter().map(|v| hex(u64::from(*v))).collect::<Vec<_>>(),
        "interrupts": r.interrupts.iter().map(|(v, n)| json!({ "vector": v, "count": n })).collect::<Vec<_>>(),
        "unmodelled_registers": r.unmodelled.iter().map(reg).collect::<Vec<_>>(),
        "modelled_registers": r.modelled.iter().map(reg).collect::<Vec<_>>(),
        "watchdog": r.watchdog,
        "reset_due_ms": r.reset_due_ms,
        "sent": r.sent.iter().map(|s| json!({
            "frame": frame_id(t, s.bus, s.id),
            "count": s.count,
            "first_ms": s.first_ms,
            "period_ms": s.period_ms,
            "last": patina_core::hex::compact(&s.last),
        })).collect::<Vec<_>>(),
        "codes": codes,
        "capture": capture,
        "notes": "spins: loops the CPU was sampled in (every 0.05 ms), most time first; a poll whose address is an unmodelled register waits on hardware the board lacks. never_taken: vectors whose handler is the vector's own (not a default shared by more than three) and whose interrupt never came: a source not modelled or not raised. unmodelled_registers: peripheral registers the chip model keeps as plain storage. watchdog: gaps between the board watchdog's feeds (SH7058: its feed pin; CPU32: the software watchdog's service). codes: OBD-II modes 03 / 07 asked on the diagnostic wire after the run. capture (with a capture given): each identifier the run sent beside the same identifier in the real vehicle's log — period, length, and bytes as each carries them (a value that never changed, .. one that did); differ lists the byte positions that disagree. capture_only: identifiers the log has and the run never sent (other modules, or a board or state the run lacks).",
    }))
}

// ---------------------------------------------------------------- decode_lookup

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LookupInput {
    address: Addr,
    size: Option<u8>,
    value: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LookupArgs {
    image: String,
    /// The call to the interpolation routine.
    call: Option<Addr>,
    /// Or the table: the calls passing it.
    table: Option<Addr>,
    cpu: Option<String>,
    #[serde(default)]
    inputs: Vec<LookupInput>,
}

fn lookup_inputs(v: &[LookupInput]) -> Result<Vec<(patina_re::analysis::lookup::Input, u64)>, String> {
    v.iter()
        .map(|i| {
            let size = i.size.unwrap_or(2);
            if ![1, 2, 4].contains(&size) {
                return Err("inputs: size 1, 2 or 4".to_string());
            }
            Ok((patina_re::analysis::lookup::Input { addr: i.address.u32()?, size }, i.value))
        })
        .collect()
}

/// The call a lookup tool is about, and the others passing the same table.
fn lookup_call(code: &patina_re::analysis::xref::Code32, a: &LookupArgs) -> Result<(u32, Vec<u32>), String> {
    match (&a.call, &a.table) {
        (Some(at), _) => Ok((at.u32()?, Vec::new())),
        (None, Some(t)) => {
            let t = t.u32()?;
            let calls = code.calls_passing(t);
            let first = *calls.first().ok_or_else(|| format!("no call passing {t:#x} in a register: give the call (at)"))?;
            Ok((first, calls[1..].to_vec()))
        }
        (None, None) => Err("give at (the call to the lookup routine) or table".into()),
    }
}

fn axis_input_json(i: &patina_re::analysis::lookup::AxisInput) -> Value {
    json!({
        "input": hex(u64::from(i.input.addr)),
        "size": i.input.size,
        "decreasing": i.decreasing,
        "breakpoints": i.breakpoints.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(),
        "fit": i.fit.map(|(start, step, worst)| json!({ "start": (start * 100.0).round() / 100.0, "step": (step * 1000.0).round() / 1000.0, "worst": (worst * 100.0).round() / 100.0 })),
        "highest_position": (i.top * 1000.0).round() / 1000.0,
        "computed": i.computed.iter().map(|w| json!({
            "store": hex(u64::from(w.at)),
            "routine": hex(u64::from(w.routine)),
            "failed": w.failed,
            "inputs": w.inputs.iter().map(axis_input_json).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })
}

pub fn decode_lookup(e: &crate::Engine, args: &Value) -> Result<Value, String> {
    let a: LookupArgs = parse(args)?;
    let image = load_image(&a.image)?;
    match image_family(&e.library, &image, a.cpu.as_deref())? {
        "cpu32" => {
            let code = patina_re::analysis::xref::Code32::walk(&image);
            let (at, others) = lookup_call(&code, &a)?;
            let l = patina_re::analysis::lookup::decode(&image, &code, at, &lookup_inputs(&a.inputs)?)?;
            Ok(json!({
                "cpu": "cpu32",
                "call": hex(u64::from(l.call)),
                "caller": hex(u64::from(l.caller)),
                "routine": hex(u64::from(l.routine)),
                "table": hex(u64::from(l.table)),
                "table_register": format!("a{}", l.table_reg - 8),
                "rows": l.rows,
                "columns": l.cols,
                "element_bytes": l.element,
                "signed": l.signed,
                "axes": l.axes.iter().map(|x| json!({
                    "along": x.along,
                    "count": x.count,
                    "count_from": x.count_from,
                    "inputs": x.inputs.iter().map(axis_input_json).collect::<Vec<_>>(),
                })).collect::<Vec<_>>(),
                "caller_inputs": l.inputs.iter().map(|i| json!({ "address": hex(u64::from(i.addr)), "size": i.size })).collect::<Vec<_>>(),
                "assumed": l.assumed.iter().map(|(i, v)| json!({ "address": hex(u64::from(i.addr)), "size": i.size, "value": v })).collect::<Vec<_>>(),
                "unset_reads": l.fill,
                "values": l.values,
                "other_calls_with_this_table": others.iter().map(|c| hex(u64::from(*c))).collect::<Vec<_>>(),
                "note": "Learned by running the firmware: the caller from its start to the call, the \
                         interpolation routine on synthetic tables, each input swept one at a time \
                         (the others as given, else 0, or as assumed to reach the call). Breakpoints \
                         are [index, raw input value at which the position first reaches it] (index 0: \
                         where it leaves 0). An input moving its axis linearly is a position variable; \
                         `computed` follows it to the routines storing it, whose inputs (and variables \
                         they compute before the store, held at each value) give the breakpoints in \
                         physical inputs, and whose clamp gives the axis length. Values and inputs are \
                         raw: the scaling to units is not in the code.",
            }))
        }
        "sh2" => {
            let at = a.call.as_ref().map(Addr::get).transpose()?;
            let table = a.table.as_ref().map(Addr::get).transpose()?;
            let (_, found) = maps::find(&image);
            let m = found
                .iter()
                .find(|m| at.is_some_and(|at| m.calls.contains(&at)) || table == Some(m.data))
                .ok_or("no lookup with this call or table among those found (find_tables lists them)")?;
            let call = at.unwrap_or(m.calls[0]);
            let site = code::call_sites(&image).into_iter().find(|c| c.at == call);
            let e = u64::from(m.element.unwrap_or(2));
            let dims: Vec<usize> = m.axes.iter().map(|x| x.values.len()).collect();
            let (rows, cols) = match dims.as_slice() {
                [c] => (1, *c),
                [r, c] => (*r, *c),
                _ => (1, 0),
            };
            let values: Vec<Vec<u64>> = (0..rows)
                .map(|r| {
                    (0..cols)
                        .map(|c| {
                            let at = m.data + (r * cols + c) as u64 * e;
                            if e == 1 { image.u8(at).map_or(0, u64::from) } else { image.u16(at).map_or(0, u64::from) }
                        })
                        .collect()
                })
                .collect();
            Ok(json!({
                "cpu": "sh2",
                "call": hex(call),
                "routine": hex(m.routine),
                "table": hex(m.data),
                "rows": rows,
                "columns": cols,
                "element_bytes": m.element,
                "axes": m.axes.iter().map(|x| json!({ "address": hex(x.addr), "element_bytes": x.size, "count": x.values.len(), "breakpoints": x.values })).collect::<Vec<_>>(),
                "arguments": site.map(|s| s.describe()).unwrap_or_default(),
                "values": values,
                "other_calls_with_this_table": m.calls.iter().filter(|&&c| c != call).map(|c| hex(*c)).collect::<Vec<_>>(),
                "note": "From the lookups find_tables finds: the axes are breakpoint arrays in the image, \
                         in the routine's argument order (the first taken as rows here: check which \
                         layout gives a smooth table); arguments are the call's registers, the looked-up \
                         RAM variables among them. Values are raw. evaluate_lookup does not run SH-2E \
                         lookups yet.",
            }))
        }
        _ => Err("decode_lookup: the SH-2A is not analysed yet".into()),
    }
}

pub fn evaluate_lookup(e: &crate::Engine, args: &Value) -> Result<Value, String> {
    let a: LookupArgs = parse(args)?;
    let image = load_image(&a.image)?;
    if image_family(&e.library, &image, a.cpu.as_deref())? != "cpu32" {
        return Err("evaluate_lookup runs CPU32 images only so far; decode_lookup gives an SH-2E lookup's axes and values".into());
    }
    let code = patina_re::analysis::xref::Code32::walk(&image);
    let (at, _) = lookup_call(&code, &a)?;
    let r = patina_re::analysis::lookup::evaluate(&image, &code, at, &lookup_inputs(&a.inputs)?)?;
    Ok(json!({
        "call": hex(u64::from(at)),
        "row": (r.position.row * 1000.0).round() / 1000.0,
        "column": (r.position.col * 1000.0).round() / 1000.0,
        "value": r.value,
        "d0": hex(u64::from(r.d0)),
        "note": "The firmware's own result: the caller run from its start with these inputs (other \
                 RAM 0, or as decode_lookup reports it assumed to reach the call), then the lookup \
                 itself. Row and column are where it looked, fractions included. Inputs that are \
                 positions computed elsewhere must be given as the positions (decode_lookup's \
                 `computed` shows how they follow from physical inputs).",
    }))
}
