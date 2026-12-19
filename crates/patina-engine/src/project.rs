//! A tune project worked on through the engine's session: saved versions, variants, flash
//! history, builds; and the tools that save, restore and switch over MCP.
//!
//! The session holds the draft; the project holds what was saved. Everything here goes through
//! the session as ordinary changes (restoring a version is an edit per table, undoable like
//! any other). The desktop app keeps one open; the tools open the project they are given for
//! each call.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use patina_cal::Registry;
use patina_project::{FlashRecord, FlashResult, Project, TableChange, Version};
use patina_session::{ClientId, Edit, Op, Table};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::Engine;
use crate::args::{obj, parse, round};

pub struct OpenProject {
    pub project: Project,
    pub reg: Registry,
    pub versions: Vec<Version>,
    pub flashes: Vec<FlashRecord>,
    pub variants: Vec<String>,
    pub variant: String,
    /// Values at the latest saved version, by session table id.
    pub saved: HashMap<String, Vec<f64>>,
}

/// What a build check found, for the build window.
pub struct BuildReport {
    pub version: Version,
    pub slot: String,
    pub result: Result<patina_cal::Build, String>,
}

impl OpenProject {
    /// Open the project in `dir` and load its latest version into the session (tables the
    /// session already has, from a resumed journal, keep their draft values).
    pub fn open(dir: &Path, engine: &Engine) -> Result<(Self, usize), String> {
        let o = Self::at(dir, engine)?;
        let mut loaded = 0;
        let mut s = engine.session();
        for t in o.project.tables(None)? {
            if s.table(&t.id).is_none() {
                let id = t.id.clone();
                s.load_table(t).map_err(|e| format!("{id}: {e}"))?;
                loaded += 1;
            }
        }
        drop(s);
        Ok((o, loaded))
    }

    /// The project in `dir`, its tables left out of the session.
    pub fn at(dir: &Path, engine: &Engine) -> Result<Self, String> {
        let reg = Registry::new();
        let project = Project::open(dir, &engine.library, &reg)?;
        let mut o = Self { project, reg, versions: Vec::new(), flashes: Vec::new(), variants: Vec::new(), variant: String::new(), saved: HashMap::new() };
        o.refresh()?;
        Ok(o)
    }

    pub fn refresh(&mut self) -> Result<(), String> {
        self.versions = self.project.versions()?;
        self.flashes = self.project.flashes()?;
        self.variants = self.project.variants()?;
        self.variant = self.project.variant();
        self.saved = self.project.tables(None)?.into_iter().map(|t| (t.id, t.values)).collect();
        Ok(())
    }

    pub fn name(&self) -> &str {
        &self.project.manifest().name
    }

    pub fn root(&self) -> PathBuf {
        self.project.root().to_path_buf()
    }

    /// Cells of `t` that differ from the latest saved version.
    pub fn unsaved_cells(&self, t: &Table) -> usize {
        self.saved.get(&t.id).map_or(0, |s| t.values.iter().zip(s).filter(|(a, b)| a != b).count())
    }

    /// The project's tables in the draft.
    fn draft(&self, engine: &Engine) -> Vec<Table> {
        let s = engine.session();
        self.saved.keys().filter_map(|id| s.table(id).cloned()).collect()
    }

    /// How the draft differs from `version` (the latest saved when `None`).
    pub fn changes(&self, engine: &Engine, version: Option<&str>) -> Result<Vec<TableChange>, String> {
        let mut c = self.project.changes(&self.draft(engine), version)?;
        c.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(c)
    }

    /// Save the draft and the session's history as a new version.
    pub fn save(&mut self, engine: &Engine, message: &str) -> Result<Option<Version>, String> {
        let journal = patina_session::to_jsonl(engine.session().events());
        let v = self.project.save(&self.draft(engine), Some(&journal), message)?;
        self.refresh()?;
        Ok(v)
    }

    /// Bring `version`'s values into the draft: one change per table that differs.
    pub fn restore(&self, engine: &Engine, me: ClientId, version: &str, why: &str) -> Result<usize, String> {
        let tables = self.project.tables(Some(version))?;
        let mut s = engine.session();
        let mut n = 0;
        for t in tables {
            let Some(now) = s.table(&t.id) else { continue };
            if now.values == t.values {
                continue;
            }
            let all = now.all();
            s.edit(me, Edit::new(&t.id, all, Op::Set { values: t.values }).because(why)).map_err(|e| format!("{}: {e}", t.name))?;
            n += 1;
        }
        Ok(n)
    }

    pub fn switch_variant(&mut self, engine: &Engine, me: ClientId, name: &str) -> Result<usize, String> {
        if !self.changes(engine, None)?.is_empty() {
            return Err("save or undo your changes before switching variants".into());
        }
        self.project.switch_variant(name)?;
        self.refresh()?;
        let head = self.versions.first().map(|v| v.id.clone()).ok_or("the variant has no versions")?;
        self.restore(engine, me, &head, &format!("Switched to variant {name}"))
    }

    pub fn new_variant(&mut self, name: &str) -> Result<(), String> {
        self.project.new_variant(name)?;
        self.refresh()
    }

    pub fn build(&self, version: &Version) -> Vec<BuildReport> {
        self.project
            .slots()
            .iter()
            .map(|s| BuildReport { version: version.clone(), slot: s.slot.clone(), result: self.project.build(&self.reg, &version.id, &s.slot) })
            .collect()
    }

    /// The version last flashed to each slot, with when.
    pub fn flashed(&self, version: &str) -> Vec<&FlashRecord> {
        let mut latest: HashMap<&str, &FlashRecord> = HashMap::new();
        for f in self.flashes.iter().filter(|f| f.result == FlashResult::Written) {
            latest.insert(f.slot.as_str(), f);
        }
        latest.into_values().filter(|f| f.version == version).collect()
    }
}

// ---------------------------------------------------------------- tools

/// A version as the tools show it.
fn version_json(v: &Version) -> Value {
    json!({ "version": v.number, "id": v.short(), "message": v.message, "when": v.when })
}

fn changes_json(c: &[TableChange]) -> Value {
    json!(c.iter().map(|c| json!({ "table": c.table, "name": c.name, "cells": c.cells, "largest": round(c.largest, 4) })).collect::<Vec<_>>())
}

/// The version `which` names: its number on the current variant, or its id (or the start of it).
fn find_version<'a>(o: &'a OpenProject, which: &str) -> Result<&'a Version, String> {
    let w = which.trim();
    o.versions
        .iter()
        .find(|v| w.parse::<usize>().is_ok_and(|n| n == v.number) || (w.len() >= 7 && v.id.starts_with(w)))
        .ok_or_else(|| format!("no version '{w}' on variant {} (list_versions lists them)", o.variant))
}

pub fn list_versions(e: &Engine, args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        project: String,
    }
    let a: A = parse(args)?;
    let o = OpenProject::at(Path::new(&a.project), e)?;
    let loaded = o.saved.keys().any(|id| e.session().table(id).is_some());
    Ok(json!({
        "project": o.name(),
        "variant": o.variant,
        "variants": o.variants,
        "versions": o.versions.iter().map(version_json).collect::<Vec<_>>(),
        "flashed": o.flashes.iter().map(|f| json!({ "version": f.version.get(..7).unwrap_or(&f.version), "role": f.slot, "result": String::from(f.result.clone()) })).collect::<Vec<_>>(),
        "unsaved": if loaded { changes_json(&o.changes(e, None)?) } else { Value::Null },
        "note": if loaded { "unsaved: how the session's draft differs from the latest version." } else { "The project's tables are not in the session: open it in Patina (or restore_version) to work on them." },
    }))
}

pub fn save_version(e: &Engine, args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        project: String,
        rationale: String,
    }
    let a: A = parse(args)?;
    let mut o = OpenProject::at(Path::new(&a.project), e)?;
    if !o.saved.keys().any(|id| e.session().table(id).is_some()) {
        return Err("the project's tables are not in the session: nothing to save".into());
    }
    let changes = o.changes(e, None)?;
    match o.save(e, &a.rationale)? {
        Some(v) => Ok(json!({ "saved": version_json(&v), "changes": changes_json(&changes) })),
        None => Ok(json!({ "saved": null, "note": "The draft is the latest version: nothing saved." })),
    }
}

pub fn restore_version(e: &Engine, me: ClientId, args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        project: String,
        version: String,
        rationale: Option<String>,
    }
    let a: A = parse(args)?;
    let (o, loaded) = OpenProject::open(Path::new(&a.project), e)?;
    let v = find_version(&o, &a.version)?;
    let why = a.rationale.unwrap_or_else(|| format!("Restored version {}", v.number));
    let n = o.restore(e, me, &v.id, &why)?;
    Ok(
        json!({ "restored": version_json(v), "tables_changed": n, "tables_loaded": loaded, "note": "Each table restored is one change in the draft (undo_change takes it back); nothing is saved." }),
    )
}

pub fn create_variant(e: &Engine, args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        project: String,
        name: String,
    }
    let a: A = parse(args)?;
    let mut o = OpenProject::at(Path::new(&a.project), e)?;
    o.new_variant(&a.name)?;
    Ok(json!({ "variant": o.variant, "variants": o.variants, "note": "The new variant starts from the current version and is now the project's variant." }))
}

pub fn switch_variant(e: &Engine, me: ClientId, args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        project: String,
        variant: String,
    }
    let a: A = parse(args)?;
    let (mut o, _) = OpenProject::open(Path::new(&a.project), e)?;
    let n = o.switch_variant(e, me, &a.variant)?;
    Ok(json!({ "variant": o.variant, "version": o.versions.first().map(version_json), "tables_changed": n }))
}

pub fn schema_project() -> Value {
    obj(json!({ "project": { "type": "string", "description": "The tune project's folder." } }), &["project"])
}

pub fn schema_save() -> Value {
    obj(
        json!({
            "project": { "type": "string", "description": "The tune project's folder." },
            "rationale": { "type": "string", "description": "What changed and why: the version's message." },
        }),
        &["project", "rationale"],
    )
}

pub fn schema_restore() -> Value {
    obj(
        json!({
            "project": { "type": "string", "description": "The tune project's folder." },
            "version": { "type": "string", "description": "The version's number on the current variant, or its id (list_versions gives both)." },
            "rationale": { "type": "string", "description": "Why, for the draft's history (default: \"Restored version N\")." },
        }),
        &["project", "version"],
    )
}

pub fn schema_create_variant() -> Value {
    obj(
        json!({
            "project": { "type": "string", "description": "The tune project's folder." },
            "name": { "type": "string", "description": "The new variant's name." },
        }),
        &["project", "name"],
    )
}

pub fn schema_switch_variant() -> Value {
    obj(
        json!({
            "project": { "type": "string", "description": "The tune project's folder." },
            "variant": { "type": "string", "description": "The variant to switch to (list_versions lists them)." },
        }),
        &["project", "variant"],
    )
}
