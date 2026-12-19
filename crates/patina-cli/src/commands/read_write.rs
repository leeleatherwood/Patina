//! `patina read` and `patina write`: an image through Read / Write Vehicle's interfaces, into or out of a tune project.

use patina_engine::Args;
use std::process::ExitCode;

use crate::{fail, interfaces, library, usage_error};

/// The options read and write share.
#[derive(Default)]
struct Through {
    interface: String,
    project: Option<std::path::PathBuf>,
    file: Option<std::path::PathBuf>,
    setting: String,
    name: Option<String>,
    vehicle: String,
    definition: usize,
    version: Option<usize>,
    slot: Option<String>,
}

fn through(args: &[String], verb: &str) -> Result<Through, ExitCode> {
    let mut t = Through { definition: 1, ..Default::default() };
    let mut args = Args::new(args);
    let parsed = (|| {
        while let Some(a) = args.next() {
            match a {
                "--project" => t.project = Some(args.value(a)?.into()),
                "--file" => t.file = Some(args.value(a)?.into()),
                "--setting" => t.setting = args.value(a)?.into(),
                "--name" => t.name = Some(args.value(a)?.into()),
                "--vehicle" => t.vehicle = args.value(a)?.into(),
                "--definition" => t.definition = args.number(a)?,
                "--version" => t.version = Some(args.number(a)?),
                "--slot" => t.slot = Some(args.value(a)?.into()),
                i if t.interface.is_empty() && !i.starts_with("--") => t.interface = i.to_string(),
                other => return Err(format!("unexpected '{other}'")),
            }
        }
        Ok(())
    })();
    parsed.map_err(|e| usage_error(&e))?;
    if t.interface.is_empty() {
        return Err(usage_error(&format!("{verb} through which interface? (patina interfaces lists them)")));
    }
    if t.project.is_none() {
        return Err(usage_error("give the project: --project <DIR>"));
    }
    Ok(t)
}

pub(crate) fn cmd_read(args: &[String]) -> ExitCode {
    let t = match through(args, "read") {
        Ok(t) => t,
        Err(c) => return c,
    };
    let lib = match library() {
        Ok(l) => l,
        Err(c) => return c,
    };
    let all = interfaces();
    let Some(iface) = all.find(&t.interface) else {
        return usage_error(&format!("no interface '{}' (patina interfaces lists them)", t.interface));
    };
    let read = match iface.read(&patina_flash::ReadRequest { setting: &t.setting, file: t.file.as_deref(), lib: &lib }) {
        Ok(r) => r,
        Err(e) => return fail(e),
    };
    println!("Read {} bytes: {}.", read.image.len(), read.how);
    if read.candidates.is_empty() {
        return fail("no definition identifies this image (its size and calibration ID), so Patina cannot read its tables");
    }
    for (i, c) in read.candidates.iter().enumerate() {
        println!("  {}. {}{}", i + 1, c.title, if i + 1 == t.definition { "  (chosen)" } else { "" });
        for n in &c.notes {
            println!("       {n}");
        }
    }
    let Some(c) = read.candidates.get(t.definition.wrapping_sub(1)) else {
        return usage_error(&format!("--definition: choose 1 to {}", read.candidates.len()));
    };
    let dir = t.project.expect("checked");
    let name = t.name.unwrap_or_else(|| dir.file_name().map_or("Project".into(), |n| n.to_string_lossy().into_owned()));
    let created = patina_project::start_from_read(
        &dir,
        &name,
        &t.vehicle,
        c.definition.id(),
        c.definition.own(),
        None,
        &read.image,
        &read.how,
        &lib,
        &patina_cal::Registry::new(),
    );
    match created {
        Ok(p) => {
            let n = p.tables(None).map_or(0, |t| t.len());
            let tables = if n == 1 { "table" } else { "tables" };
            println!("Started project {} in {}: {n} {tables}, stock saved as version 0.", name, dir.display());
            ExitCode::SUCCESS
        }
        Err(e) => fail(e),
    }
}

pub(crate) fn cmd_write(args: &[String]) -> ExitCode {
    let t = match through(args, "write") {
        Ok(t) => t,
        Err(c) => return c,
    };
    let lib = match library() {
        Ok(l) => l,
        Err(c) => return c,
    };
    let all = interfaces();
    let Some(iface) = all.find(&t.interface) else {
        return usage_error(&format!("no interface '{}' (patina interfaces lists them)", t.interface));
    };
    let reg = patina_cal::Registry::new();
    let dir = t.project.expect("checked");
    let p = match patina_project::Project::open(&dir, &lib, &reg) {
        Ok(p) => p,
        Err(e) => return fail(e),
    };
    let versions = match p.versions() {
        Ok(v) => v,
        Err(e) => return fail(e),
    };
    let version = match t.version {
        None => versions.first(),
        Some(n) => versions.iter().find(|v| v.number == n),
    };
    let Some(version) = version else {
        return usage_error(&format!("no version {} (0 to {})", t.version.unwrap_or(0), versions.first().map_or(0, |v| v.number)));
    };
    let slot = t.slot.unwrap_or_else(|| p.slots().first().map(|s| s.slot.clone()).unwrap_or_default());
    let Some(def) = p.definition(&slot) else {
        return usage_error(&format!("the project has no controller '{slot}'"));
    };
    let build = match p.build(&reg, &version.id, &slot) {
        Ok(b) => b,
        Err(e) => return fail(format!("cannot build: {e}")),
    };
    println!("Built version {} ({}): {} bytes differ from stock, every check passed.", version.number, version.summary, build.bytes_changed);
    match iface.write(&patina_flash::WriteRequest { setting: &t.setting, file: t.file.as_deref(), image: &build.image, definition: def }) {
        Ok(m) => {
            println!("{m}");
            ExitCode::SUCCESS
        }
        Err(e) => fail(e),
    }
}
