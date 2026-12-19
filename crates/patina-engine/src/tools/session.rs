//! The session's tools: tables, edits and proposals, views and notes, definitions, the simulated
//! drive, and reading and writing a controller.

use crate::Engine;
use crate::args::{Addr, addr_schema, hex, image_bytes, no_args, obj, parse};
use patina_core::GearReport;
use patina_session::{Cells, ClientId, Decision, Edit, ImageWrite, NewProposal, Op, Place, ShownWrite, Table};
use patina_sim::{SimSetup, Simulation, scenario};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Tier, Tool, err, to_json};

pub(super) static TOOLS: &[Tool] = &[
    Tool {
        name: "status",
        title: "Engine status",
        tier: Tier::Observe,
        description: "What the engine has loaded: definitions, draft tables, connected clients \
                      (and where each is focused), pending proposals and write plans.",
        schema: no_args,
        run: status,
    },
    Tool {
        name: "list_tables",
        title: "List calibration tables",
        tier: Tier::Observe,
        description: "The draft's calibration tables: id, name, unit, axes, size and limits.",
        schema: no_args,
        run: list_tables,
    },
    Tool {
        name: "read_table",
        title: "Read a calibration table",
        tier: Tier::Observe,
        description: "Values of a table (or a rectangle of cells), with axis breakpoints, \
                      limits and the latest changes to it.",
        schema: schema_read_table,
        run: read_table,
    },
    Tool {
        name: "read_selection",
        title: "Read the person's selection",
        tier: Tier::Observe,
        description: "The cells the person last selected in the Patina GUI, with their values. \
                      Use when they say \"this\" or \"what I selected\".",
        schema: no_args,
        run: read_selection,
    },
    Tool {
        name: "read_activity",
        title: "Read session activity",
        tier: Tier::Observe,
        description: "Session events (edits, undos, proposals, notes, focus, write plans) by \
                      anyone, newest last. Use `since` with the last event number you saw.",
        schema: schema_read_activity,
        run: read_activity,
    },
    Tool {
        name: "list_definitions",
        title: "List definitions",
        tier: Tier::Observe,
        description: "Engines, transmissions, controllers, vehicles and CAN message sets Patina \
                      has definitions for.",
        schema: schema_list_definitions,
        run: list_definitions,
    },
    Tool {
        name: "read_definition",
        title: "Read a definition",
        tier: Tier::Observe,
        description: "The definition file (TOML) for one engine, transmission, controller, \
                      vehicle or message set, found by id or name. Facts carry evidence \
                      grades.",
        schema: schema_read_definition,
        run: read_definition,
    },
    Tool {
        name: "simulate_drive",
        title: "Simulate a drive",
        tier: Tier::Analyze,
        description: "Run the launch-and-cruise drive in the simulator for a vehicle (optionally \
                      with another transmission) and report shifts, torque cuts, what the ECM \
                      understood, DTCs and faults. Built from definitions; touches nothing.",
        schema: schema_simulate_drive,
        run: simulate_drive,
    },
    Tool {
        name: "edit_table",
        title: "Edit the draft",
        tier: Tier::Draft,
        description: "Apply an operation (set, fill, add, scale, interpolate, smooth) to cells \
                      of a draft table. Changes only the draft, never a vehicle. Values outside \
                      the table's limits are refused. Say why; add a prediction when the result \
                      is measurable.",
        schema: schema_edit_table,
        run: edit_table,
    },
    Tool {
        name: "undo_change",
        title: "Undo a change",
        tier: Tier::Draft,
        description: "Undo a change to the draft (by number), or your own latest change. Refused \
                      if those cells were changed since. Undoing an undo redoes.",
        schema: schema_undo_change,
        run: undo_change,
    },
    Tool {
        name: "propose_edits",
        title: "Propose edits",
        tier: Tier::Draft,
        description: "Suggest a set of edits without applying them: a title, the rationale, \
                      evidence and a prediction. Shown in the GUI with a preview; \
                      accept_proposal applies it.",
        schema: schema_propose_edits,
        run: propose_edits,
    },
    Tool {
        name: "accept_proposal",
        title: "Accept a proposal",
        tier: Tier::Draft,
        description: "Apply a pending proposal to the draft, all of it or chosen edits. Applied \
                      together or not at all.",
        schema: schema_accept_proposal,
        run: accept_proposal,
    },
    Tool {
        name: "reject_proposal",
        title: "Reject a proposal",
        tier: Tier::Draft,
        description: "Reject a pending proposal, with a reason.",
        schema: schema_reject_proposal,
        run: reject_proposal,
    },
    Tool {
        name: "focus",
        title: "Show where you are working",
        tier: Tier::Draft,
        description: "Point the GUI at a table (and cells) or another view; the person's GUI \
                      shows it and can follow you.",
        schema: schema_place,
        run: focus,
    },
    Tool {
        name: "add_note",
        title: "Add a note",
        tier: Tier::Draft,
        description: "Pin a note to a table, cells or another view (a log, a definition).",
        schema: schema_note,
        run: add_note,
    },
    Tool {
        name: "prepare_write",
        title: "Prepare a write",
        tier: Tier::Draft,
        description: "Lay out writing an image file to the controller on the connected vehicle (connect_vehicle first): \
                      target, summary and a prediction of the outcome. Touches no vehicle. Finds the controller \
                      definition whose [flash] applies to the image (or the one named), checks the image is whole \
                      (its software and every sum the controller checks) and picks where the backup goes. Returns a \
                      plan: the controller, its flash method, the channel, the image and its SHA-256, the backup \
                      file; pass those fields unchanged to write_controller.",
        schema: schema_prepare_write,
        run: prepare_write,
    },
    Tool {
        name: "write_controller",
        title: "Write to a controller",
        tier: Tier::Write,
        description: "Reprogram a controller with an image, exactly as planned by prepare_write: the call must carry \
                      every field of the plan (controller, method, channel, image, image_sha256, backup, role, \
                      summary, prediction), the image file must still hash to image_sha256 and the connection must be \
                      that channel; otherwise nothing is sent. Destructive: it erases the controller's program and \
                      calibration and writes the image through the controller's own reprogramming code. First it \
                      reads the controller's whole image as the backup, checks the controller holds the software the \
                      image is for, and stores the backup in the backup file; afterwards it reads the controller \
                      back and checks it holds the image. Takes minutes; key on, engine stopped, a steady supply. \
                      A plan runs once, whatever the outcome.",
        schema: schema_write_controller,
        run: write_controller,
    },
    Tool {
        name: "read_controller",
        title: "Read a controller's image",
        tier: Tier::Vehicle,
        description: "Read the whole image (program and calibration) of the controller on the connected vehicle \
                      through its flash method, into a new file, and check it holds the controller's software and \
                      every sum the controller checks. The controller is the one named, or found by asking each \
                      definition's flash method for its software. Erases and writes nothing in the controller, but \
                      moves it into the sessions its reading needs; key on, engine stopped. Takes minutes; the \
                      connection is busy meanwhile.",
        schema: schema_read_controller,
        run: read_controller,
    },
    Tool {
        name: "read_memory",
        title: "Read a few bytes of a controller's memory",
        tier: Tier::Vehicle,
        description: "Read up to 4096 bytes at an address of the controller on the connected vehicle, using the flash \
                      method of a controller definition you name, without assuming the controller is that one: for \
                      finding out whether a controller Patina does not know yet is read the same way as one it does. \
                      A refusal comes back with the request refused and its code. Erases and writes nothing, but \
                      moves the controller into the diagnostic sessions the method's reading needs; it leaves them \
                      by itself when it is no longer asked. Key on, engine stopped: refused if the vehicle reports \
                      engine speed. Stay in flash and RAM: reading a peripheral's registers can have effects. For a \
                      whole image of a known controller, use read_controller.",
        schema: schema_read_memory,
        run: read_memory,
    },
];

fn cells_schema() -> Value {
    json!({
        "type": "object",
        "description": "A rectangle of cells: `rows` x `cols` starting at (`row`, `col`), \
                        counted from 0. Rows follow the y axis, columns the x axis. Omit for \
                        the whole table.",
        "properties": {
            "row": { "type": "integer", "minimum": 0 },
            "col": { "type": "integer", "minimum": 0 },
            "rows": { "type": "integer", "minimum": 1 },
            "cols": { "type": "integer", "minimum": 1 },
        },
        "required": ["row", "col", "rows", "cols"],
        "additionalProperties": false,
    })
}

fn op_schema() -> Value {
    json!({
        "type": "object",
        "description": "The operation. set: `values` row by row; fill: `value`; add: `delta`; \
                        scale: `factor` (1.04 = +4 %); interpolate: `direction` horizontal \
                        (along rows, by x breakpoints) or vertical; smooth: `passes` 1-10.",
        "properties": {
            "op": { "type": "string", "enum": ["set", "fill", "add", "scale", "interpolate", "smooth"] },
            "values": { "type": "array", "items": { "type": "number" } },
            "value": { "type": "number" },
            "delta": { "type": "number" },
            "factor": { "type": "number" },
            "direction": { "type": "string", "enum": ["horizontal", "vertical"] },
            "passes": { "type": "integer", "minimum": 1, "maximum": 10 },
        },
        "required": ["op"],
        "additionalProperties": false,
    })
}

fn schema_read_table() -> Value {
    obj(json!({ "table": { "type": "string" }, "cells": cells_schema() }), &["table"])
}

fn schema_read_activity() -> Value {
    obj(
        json!({
            "since": { "type": "integer", "minimum": 0, "description": "Events after this number." },
            "limit": { "type": "integer", "minimum": 1, "maximum": 500, "description": "At most this many (default 50, the latest)." },
        }),
        &[],
    )
}

fn kind_schema() -> Value {
    json!({ "type": "string", "enum": ["engines", "transmissions", "controllers", "vehicles", "messages"] })
}

fn schema_list_definitions() -> Value {
    obj(json!({ "kind": kind_schema() }), &[])
}

fn schema_read_definition() -> Value {
    obj(json!({ "kind": kind_schema(), "id": { "type": "string", "description": "Id or name." } }), &["kind", "id"])
}

fn schema_simulate_drive() -> Value {
    obj(
        json!({
            "vehicle": { "type": "string", "description": "Vehicle definition (default: the first whose transmission has a controller of its own)." },
            "transmission": { "type": "string", "description": "Put this transmission in instead (its id in defs/transmissions/)." },
            "true_gears": { "type": "boolean", "description": "TCU reports real gear numbers." },
            "virtual_cap": { "type": "integer", "minimum": 1, "description": "TCU reports gears above this as this gear." },
            "ratio_plausibility": { "type": "boolean", "description": "Turn the ECM's hypothetical ratio-plausibility monitor on or off." },
        }),
        &[],
    )
}

fn schema_edit_table() -> Value {
    obj(
        json!({
            "table": { "type": "string" },
            "cells": cells_schema(),
            "op": op_schema(),
            "rationale": { "type": "string", "description": "Why: the evidence for this edit." },
            "prediction": { "type": "string", "description": "What the next log should show." },
        }),
        &["table", "op", "rationale"],
    )
}

fn schema_undo_change() -> Value {
    obj(
        json!({
            "change": { "type": "integer", "description": "Change number; default: your latest." },
            "rationale": { "type": "string" },
        }),
        &[],
    )
}

fn schema_propose_edits() -> Value {
    obj(
        json!({
            "title": { "type": "string" },
            "rationale": { "type": "string" },
            "evidence": { "type": "array", "items": { "type": "string" } },
            "prediction": { "type": "string" },
            "edits": {
                "type": "array",
                "minItems": 1,
                "items": obj(
                    json!({ "table": { "type": "string" }, "cells": cells_schema(), "op": op_schema() }),
                    &["table", "op"],
                ),
            },
        }),
        &["title", "rationale", "edits"],
    )
}

fn schema_accept_proposal() -> Value {
    obj(
        json!({
            "proposal": { "type": "integer" },
            "edits": { "type": "array", "items": { "type": "integer", "minimum": 0 }, "description": "Which edits (by index); default all." },
        }),
        &["proposal"],
    )
}

fn schema_reject_proposal() -> Value {
    obj(json!({ "proposal": { "type": "integer" }, "rationale": { "type": "string", "description": "Why it is rejected." } }), &["proposal", "rationale"])
}

fn place_props() -> Value {
    json!({
        "table": { "type": "string", "description": "A table id." },
        "view": { "type": "string", "description": "Another view, e.g. log:drive-3 or definition:ID." },
        "cells": cells_schema(),
    })
}

fn schema_place() -> Value {
    obj(place_props(), &[])
}

fn schema_note() -> Value {
    let mut p = place_props();
    p["text"] = json!({ "type": "string" });
    obj(p, &["text"])
}

fn schema_prepare_write() -> Value {
    obj(
        json!({
            "role": { "type": "string", "description": "The controller to write, by its role: ecm or tcu." },
            "summary": { "type": "string", "description": "What changes, in a sentence a person can check." },
            "prediction": { "type": "string", "description": "What the next drive or log should show." },
            "image": { "type": "string", "description": "Path of the image file to write: the controller's whole image (e.g. from `patina patch` or a project build)." },
            "controller": { "type": "string", "description": "The controller definition id; found from the image's size and software when omitted." },
            "backup": { "type": "string", "description": "Where to store the backup read from the controller before anything is erased (a new file); in backups/ in the project's .patina folder when omitted." },
        }),
        &["role", "summary", "prediction", "image"],
    )
}

fn schema_write_controller() -> Value {
    obj(
        json!({
            "plan": { "type": "integer" },
            "role": { "type": "string" },
            "summary": { "type": "string" },
            "prediction": { "type": "string" },
            "controller": { "type": "string", "description": "The controller definition the write follows." },
            "method": { "type": "string", "description": "The flash method that writes it." },
            "channel": { "type": "string", "description": "The connection the write goes over." },
            "image": { "type": "string", "description": "The image file written." },
            "image_sha256": { "type": "string", "description": "The image's SHA-256; the file must still hash to it." },
            "backup": { "type": "string", "description": "Where the controller's backup is stored before anything is erased." },
        }),
        &["plan", "role", "summary", "prediction", "controller", "method", "channel", "image", "image_sha256", "backup"],
    )
}

fn schema_read_controller() -> Value {
    obj(
        json!({
            "channel": { "type": "string", "description": "The connected channel, exactly as diagnostics_status shows it: the approval shows which vehicle is read." },
            "image": { "type": "string", "description": "A new image file to store it in." },
            "controller": { "type": "string", "description": "The controller definition id; found by its software when omitted." },
        }),
        &["channel", "image"],
    )
}

fn schema_read_memory() -> Value {
    obj(
        json!({
            "channel": { "type": "string", "description": "The connected channel, exactly as diagnostics_status shows it: the approval shows which vehicle is read." },
            "controller": { "type": "string", "description": "The controller definition whose flash method and diagnostic ids to read with; it need not be the controller on the vehicle." },
            "module": { "type": "string", "description": "Ask this module instead, by its id from list_modules (e.g. \"7E9\"); by default the one the controller definition names." },
            "params": { "type": "object", "description": "Settings of the flash method to use in place of the definition's [flash.params], to try another form of the read; the method refuses one it does not know." },
            "address": addr_schema("The first byte's address"),
            "size": { "type": "integer", "minimum": 1, "maximum": patina_flash::method::READ_MEMORY_MAX, "description": "How many bytes." },
        }),
        &["channel", "controller", "address", "size"],
    )
}

fn grid(t: &Table, c: Cells) -> Vec<Vec<f64>> {
    (c.row..c.row + c.rows).map(|r| (c.col..c.col + c.cols).map(|col| t.get(r, col)).collect()).collect()
}

fn table_cells(t: &Table, cells: Option<Cells>) -> Result<Cells, String> {
    let c = cells.unwrap_or_else(|| t.all());
    t.check_cells(c)?;
    Ok(c)
}

fn table_view(t: &Table, c: Cells) -> Value {
    json!({
        "id": t.id,
        "name": t.name,
        "unit": t.unit,
        "cells": to_json(c),
        "x": { "name": t.x.name, "unit": t.x.unit, "breakpoints": &t.x.breakpoints[c.col..c.col + c.cols] },
        "y": t.y.as_ref().map(|y| json!({ "name": y.name, "unit": y.unit, "breakpoints": &y.breakpoints[c.row..c.row + c.rows] })),
        "values": grid(t, c),
        "min": t.min,
        "max": t.max,
        "note": t.note,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlaceArgs {
    table: Option<String>,
    view: Option<String>,
    cells: Option<Cells>,
}

impl PlaceArgs {
    fn place(&self) -> Result<Place, String> {
        match (&self.table, &self.view) {
            (Some(t), None) => Ok(Place::table(t, self.cells)),
            (None, Some(v)) => Ok(Place { view: v.clone(), cells: self.cells }),
            _ => Err("give either `table` or `view`".into()),
        }
    }
}

// ---------------------------------------------------------------- observe

fn status(e: &Engine, me: ClientId, _: &Value) -> Result<Value, String> {
    let s = e.session();
    let st = s.state();
    let clients: Vec<Value> = st
        .clients
        .iter()
        .filter(|(_, c)| c.connected)
        .map(|(id, c)| json!({ "client": id.0, "kind": to_json(c.kind), "label": c.label, "focus": to_json(&c.focus) }))
        .collect();
    let counts: serde_json::Map<String, Value> = e.library.counts().iter().map(|(k, n)| ((*k).to_string(), json!(n))).collect();
    Ok(json!({
        "you": me.0,
        "definitions": { "root": e.library.root().display().to_string(), "counts": counts },
        "simulated_behaviors": e.behaviors.names().collect::<Vec<_>>(),
        "tables": st.tables.keys().collect::<Vec<_>>(),
        "clients": clients,
        "pending_proposals": st.proposals.values().filter(|p| p.status == patina_session::ProposalStatus::Pending).map(|p| json!({ "proposal": p.seq, "title": p.title })).collect::<Vec<_>>(),
        "prepared_writes": st.writes.values().filter(|w| w.status == patina_session::WriteStatus::Prepared).map(|w| w.seq).collect::<Vec<_>>(),
        "last_event": st.last_seq,
        "journal": e.journal.as_ref().map(|p| p.display().to_string()),
    }))
}

fn list_tables(e: &Engine, _: ClientId, _: &Value) -> Result<Value, String> {
    let s = e.session();
    let tables: Vec<Value> = s
        .state()
        .tables
        .values()
        .map(|t| {
            json!({
                "id": t.id,
                "name": t.name,
                "unit": t.unit,
                "rows": t.rows(),
                "cols": t.cols(),
                "x": format!("{} ({})", t.x.name, t.x.unit),
                "y": t.y.as_ref().map(|y| format!("{} ({})", y.name, y.unit)),
                "min": t.min,
                "max": t.max,
            })
        })
        .collect();
    Ok(json!({ "tables": tables }))
}

fn read_table(e: &Engine, _: ClientId, args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        table: String,
        cells: Option<Cells>,
    }
    let a: A = parse(args)?;
    let s = e.session();
    let t = s.table(&a.table).ok_or_else(|| format!("no table {}", a.table))?;
    let c = table_cells(t, a.cells)?;
    let st = s.state();
    let recent: Vec<Value> = st
        .changes
        .values()
        .rev()
        .filter(|r| r.change.table == a.table)
        .take(10)
        .map(|r| {
            json!({
                "change": r.seq,
                "by": st.clients.get(&r.client).map(|c| c.label.clone()),
                "cells": to_json(r.change.cells),
                "rationale": r.rationale,
                "undone": r.reverted_by.is_some(),
                "undoes": r.reverts,
            })
        })
        .collect();
    let mut v = table_view(t, c);
    v["recent_changes"] = json!(recent);
    Ok(v)
}

fn read_selection(e: &Engine, _: ClientId, _: &Value) -> Result<Value, String> {
    let s = e.session();
    let Some((by, place)) = s.state().human_selection_by().map(|(c, p)| (c, p.clone())) else {
        return Ok(json!({ "selection": null, "note": "nothing is selected in a GUI" }));
    };
    let by = s.state().clients.get(&by).map(|c| c.label.clone());
    let values = place.table_id().and_then(|id| s.table(id)).and_then(|t| table_cells(t, place.cells).ok().map(|c| table_view(t, c)));
    Ok(json!({ "selection": to_json(&place), "by": by, "table": values }))
}

fn read_activity(e: &Engine, _: ClientId, args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        since: Option<u64>,
        limit: Option<usize>,
    }
    let a: A = parse(args)?;
    let limit = a.limit.unwrap_or(50).clamp(1, 500);
    let s = e.session();
    let events = match a.since {
        Some(n) => {
            let ev = s.events_since(n);
            &ev[..ev.len().min(limit)]
        }
        None => {
            let ev = s.events();
            &ev[ev.len().saturating_sub(limit)..]
        }
    };
    Ok(json!({ "last_event": s.state().last_seq, "events": to_json(events) }))
}

fn kind_folder(kind: &str) -> Result<&'static str, String> {
    Ok(match kind.trim_end_matches('s') {
        "engine" => "engines",
        "transmission" => "transmissions",
        "controller" => "controllers",
        "vehicle" => "vehicles",
        "message" => "messages",
        _ => return Err(format!("unknown kind '{kind}'")),
    })
}

fn list_definitions(e: &Engine, _: ClientId, args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        kind: Option<String>,
    }
    let a: A = parse(args)?;
    let only = a.kind.as_deref().map(kind_folder).transpose()?;
    let lib = &e.library;
    let entry = |id: &str, name: &str| json!({ "id": id, "name": name });
    let mut out = serde_json::Map::new();
    let mut add = |k: &str, v: Vec<Value>| {
        if only.is_none_or(|o| o == k) {
            out.insert(k.into(), json!(v));
        }
    };
    add("engines", lib.engines().values().map(|d| entry(&d.id, &d.name)).collect());
    add("transmissions", lib.transmissions().values().map(|d| entry(&d.id, &d.name)).collect());
    add("controllers", lib.controllers().values().map(|d| entry(&d.id, &d.name)).collect());
    add("vehicles", lib.vehicles().values().map(|d| entry(&d.id, &d.name)).collect());
    add("messages", lib.message_sets().values().map(|d| entry(&d.id, &d.name)).collect());
    Ok(Value::Object(out))
}

fn read_definition(e: &Engine, _: ClientId, args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        kind: String,
        id: String,
    }
    let a: A = parse(args)?;
    let folder = kind_folder(&a.kind)?;
    let lib = &e.library;
    let id = match folder {
        "engines" => lib.engine(&a.id).map(|d| d.id.clone()),
        "transmissions" => lib.transmission(&a.id).map(|d| d.id.clone()),
        "controllers" => lib.controller(&a.id).map(|d| d.id.clone()),
        "vehicles" => lib.vehicle(&a.id).map(|d| d.id.clone()),
        _ => lib.message_set(&a.id).map(|d| d.id.clone()),
    }
    .ok_or_else(|| format!("no {} definition '{}'", folder.trim_end_matches('s'), a.id))?;
    let path = lib.root().join(folder).join(format!("{id}.toml"));
    let toml = std::fs::read_to_string(&path).map_err(|err| format!("cannot read {}: {err}", path.display()))?;
    Ok(json!({ "kind": folder, "id": id, "path": path.display().to_string(), "toml": toml }))
}

// ---------------------------------------------------------------- analyze

fn simulate_drive(e: &Engine, _: ClientId, args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        vehicle: Option<String>,
        transmission: Option<String>,
        true_gears: Option<bool>,
        virtual_cap: Option<u8>,
        ratio_plausibility: Option<bool>,
    }
    let a: A = parse(args)?;
    let mut setup = SimSetup { vehicle: a.vehicle, ..SimSetup::default() };
    setup.transmission = a.transmission;
    setup.ratio_plausibility = a.ratio_plausibility;
    setup.gear_report = match (a.true_gears, a.virtual_cap) {
        (Some(true), Some(_)) => return Err("give true_gears or virtual_cap, not both".into()),
        (Some(true), None) => Some(GearReport::True),
        (_, Some(cap)) => Some(GearReport::Virtual { cap }),
        _ => None,
    };
    let mut sim = Simulation::build(&e.library, &e.behaviors, &setup)?;
    let r = scenario::launch_and_cruise(&mut sim);
    let shifts: Vec<Value> = r
        .shifts
        .iter()
        .map(|s| {
            json!({
                "t_s": s.start_ms as f64 / 1000.0,
                "from": s.from,
                "to": s.to,
                "on_bus": format!("{}->{}", s.reported_from, s.reported_to),
                "cut_requested": s.cut_requested,
            })
        })
        .collect();
    Ok(json!({
        "setup": sim.description,
        "note": "Built from definitions, not from the draft. Torque curve, shift calibration and vehicle model are invented [I].",
        "duration_s": r.duration_ms as f64 / 1000.0,
        "top_speed_mph": (r.top_speed_mph * 10.0).round() / 10.0,
        "highest_gear": r.highest_gear,
        "final_gear": r.final_gear,
        "upshifts": r.upshifts,
        "torque_cuts_applied": r.ecm.cut_episodes,
        "invalid_gear_codes": r.ecm.invalid_gear_codes,
        "ecm_reverse_while_moving_s": r.ecm.reverse_while_moving_ms as f64 / 1000.0,
        "ecm_gears_seen": r.ecm.gears_seen.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "ecm_dtcs": r.ecm_dtcs,
        "tcu_faults": r.tcu_faults,
        "tcu_limp": r.tcu_limp,
        "shifts": shifts,
    }))
}

// ---------------------------------------------------------------- draft

fn edit_table(e: &Engine, me: ClientId, args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        table: String,
        cells: Option<Cells>,
        op: Op,
        rationale: String,
        prediction: Option<String>,
    }
    let a: A = parse(args)?;
    let mut s = e.session();
    let t = s.table(&a.table).ok_or_else(|| format!("no table {}", a.table))?;
    let cells = table_cells(t, a.cells)?;
    let op_text = a.op.to_string();
    let mut edit = Edit::new(&a.table, cells, a.op).because(&a.rationale);
    if let Some(p) = &a.prediction {
        edit = edit.predicting(p);
    }
    let seq = s.edit(me, edit).map_err(err)?;
    let r = &s.state().changes[&seq];
    Ok(json!({
        "change": seq,
        "table": a.table,
        "cells": to_json(cells),
        "op": op_text,
        "changed_cells": r.change.changed_cells(),
        "before": r.change.before,
        "after": r.change.after,
    }))
}

fn undo_change(e: &Engine, me: ClientId, args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        change: Option<u64>,
        rationale: Option<String>,
    }
    let a: A = parse(args)?;
    let mut s = e.session();
    let seq = match a.change {
        Some(c) => s.revert(me, c, a.rationale.as_deref().unwrap_or("")),
        None => s.undo(me),
    }
    .map_err(err)?;
    let r = &s.state().changes[&seq];
    Ok(json!({ "change": seq, "undid": r.reverts, "table": r.change.table, "cells": to_json(r.change.cells) }))
}

fn propose_edits(e: &Engine, me: ClientId, args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct EditArg {
        table: String,
        cells: Option<Cells>,
        op: Op,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        title: String,
        rationale: String,
        #[serde(default)]
        evidence: Vec<String>,
        prediction: Option<String>,
        edits: Vec<EditArg>,
    }
    let a: A = parse(args)?;
    let mut s = e.session();
    let mut edits = Vec::new();
    for x in a.edits {
        let t = s.table(&x.table).ok_or_else(|| format!("no table {}", x.table))?;
        let cells = table_cells(t, x.cells)?;
        edits.push((x.table, cells, x.op));
    }
    let seq = s.propose(me, NewProposal { title: a.title, rationale: a.rationale, evidence: a.evidence, prediction: a.prediction, edits }).map_err(err)?;
    let p = &s.state().proposals[&seq];
    let preview: Vec<Value> = p
        .edits
        .iter()
        .enumerate()
        .map(|(i, x)| {
            json!({ "edit": i, "table": x.table, "cells": to_json(x.cells), "op": x.op.to_string(), "before": x.preview.before, "after": x.preview.after })
        })
        .collect();
    Ok(json!({ "proposal": seq, "edits": preview }))
}

fn accept_proposal(e: &Engine, me: ClientId, args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        proposal: u64,
        #[serde(default)]
        edits: Vec<usize>,
    }
    let a: A = parse(args)?;
    let applied = e.session().decide(me, a.proposal, Decision::Accept { edits: a.edits }).map_err(err)?;
    Ok(json!({ "proposal": a.proposal, "changes": applied }))
}

fn reject_proposal(e: &Engine, me: ClientId, args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        proposal: u64,
        rationale: String,
    }
    let a: A = parse(args)?;
    e.session().decide(me, a.proposal, Decision::Reject { reason: a.rationale }).map_err(err)?;
    Ok(json!({ "proposal": a.proposal, "rejected": true }))
}

fn focus(e: &Engine, me: ClientId, args: &Value) -> Result<Value, String> {
    let a: PlaceArgs = parse(args)?;
    let place = a.place()?;
    e.session().focus(me, place.clone()).map_err(err)?;
    Ok(json!({ "focus": to_json(place) }))
}

fn add_note(e: &Engine, me: ClientId, args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        table: Option<String>,
        view: Option<String>,
        cells: Option<Cells>,
        text: String,
    }
    let a: A = parse(args)?;
    let place = PlaceArgs { table: a.table, view: a.view, cells: a.cells }.place()?;
    let seq = e.session().note(me, place, &a.text).map_err(err)?;
    Ok(json!({ "note": seq }))
}

fn prepare_write(e: &Engine, me: ClientId, args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        role: String,
        summary: String,
        prediction: String,
        image: String,
        controller: Option<String>,
        backup: Option<String>,
    }
    let a: A = parse(args)?;
    let path = std::path::absolute(&a.image).unwrap_or_else(|_| a.image.clone().into());
    let bytes = image_bytes(&path)?;
    let label = path.display().to_string();
    let backup = a.backup.as_ref().map(std::path::PathBuf::from);
    let w = e.flash().prepare(
        me,
        &crate::flash::WriteRequest {
            target: &a.role,
            summary: &a.summary,
            prediction: &a.prediction,
            image: &bytes,
            image_label: &label,
            controller: a.controller.as_deref(),
            backup: backup.as_deref(),
        },
    )?;
    let iw = w.image.as_ref().expect("an image plan");
    let def = e.library.controller(&iw.controller);
    let flash = def.and_then(|d| d.flash.as_ref());
    Ok(json!({
        "plan": w.seq,
        "role": w.target,
        "summary": w.summary,
        "prediction": w.prediction,
        "controller": iw.controller,
        "method": iw.method,
        "channel": iw.channel,
        "image": iw.image,
        "image_sha256": w.content_hash,
        "backup": iw.backup,
        "about": {
            "controller_name": def.map(|d| d.name.as_str()),
            "erases_and_writes": flash.map(|f| format!("{:#x}..{:#x} of {:#x} bytes", f.writes.0, f.writes.1, f.size)),
            "method_evidence": flash.map(|f| f.provenance.evidence.to_string()),
            "method_note": flash.map(|f| f.provenance.note.as_str()),
        },
        "next": "Call write_controller with plan, role, summary, prediction, controller, method, channel, image, image_sha256 and backup unchanged. Key on, engine stopped.",
    }))
}

fn read_controller(e: &Engine, me: ClientId, args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        channel: String,
        image: String,
        controller: Option<String>,
    }
    let a: A = parse(args)?;
    let info = e.diagnostics().status();
    if !info.connected || info.channel != a.channel {
        return Err(format!("nothing read: connected to {}, not {}", if info.connected { info.channel.as_str() } else { "nothing" }, a.channel));
    }
    let out = std::path::absolute(&a.image).unwrap_or_else(|_| a.image.clone().into());
    if out.exists() {
        return Err(format!("nothing read: {} already exists", out.display()));
    }
    let r = e.flash().read(me, a.controller.as_deref(), &mut |_| {})?;
    if let Some(dir) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    }
    patina_flash::write_file(&out, &r.image)?;
    Ok(json!({
        "controller": r.controller,
        "name": r.name,
        "method": r.method,
        "channel": r.channel,
        "bytes": r.image.len(),
        "sha256": r.sha256,
        "image": out.display().to_string(),
        "checked": "the image holds the controller's software and every sum it checks",
    }))
}

fn read_memory(e: &Engine, me: ClientId, args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        channel: String,
        controller: String,
        module: Option<String>,
        #[serde(default)]
        params: toml::Table,
        address: Addr,
        size: u64,
    }
    let a: A = parse(args)?;
    let info = e.diagnostics().status();
    if !info.connected || info.channel != a.channel {
        return Err(format!("nothing read: connected to {}, not {}", if info.connected { info.channel.as_str() } else { "nothing" }, a.channel));
    }
    let address = a.address.get()?;
    let module = a.module.map(|t| patina_obd::Module::parse(&t).ok_or_else(|| format!("not a module id (e.g. \"7E9\"): {t}"))).transpose()?;
    let r = e.flash().read_memory(me, &crate::flash::ReadAs { controller: &a.controller, module, params: a.params }, address, a.size)?;
    Ok(json!({
        "read_as": a.controller,
        "module": module.map(|m| m.to_string()),
        "method": r.method,
        "engine_rpm": r.engine_rpm,
        "address": hex(address),
        "bytes": patina_core::hex::spaced(&r.bytes),
        "text": ascii(&r.bytes),
    }))
}

/// Bytes as text, a dot for each that is not printable ASCII.
fn ascii(b: &[u8]) -> String {
    b.iter().map(|&c| if (0x20..0x7f).contains(&c) { c as char } else { '.' }).collect()
}

// ---------------------------------------------------------------- write

fn write_controller(e: &Engine, me: ClientId, args: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        plan: u64,
        role: String,
        summary: String,
        prediction: String,
        controller: String,
        method: String,
        channel: String,
        image: String,
        image_sha256: String,
        backup: String,
    }
    let a: A = parse(args)?;
    let shown = ShownWrite {
        target: a.role,
        summary: a.summary,
        prediction: a.prediction,
        content_hash: a.image_sha256,
        image: Some(ImageWrite { controller: a.controller, method: a.method, channel: a.channel, image: a.image.clone(), backup: a.backup }),
    };
    // Every field first, so a call that differs from the plan is refused before the file is read.
    e.session().check_write(a.plan, &shown).map_err(|err| format!("nothing written: {err}"))?;
    let bytes = image_bytes(&a.image).map_err(|err| format!("nothing written: {err}"))?;
    let done = e.flash().write(me, a.plan, &shown, &bytes, &mut |_| {})?;
    Ok(json!({
        "plan": a.plan,
        "written": done.written,
        "image_sha256": done.sha256,
        "read_back_sha256": done.after_sha256,
        "kept_differences": done.kept_differences,
        "backup_sha256": done.backup_sha256,
        "backup": shown.image.as_ref().map(|i| i.backup.as_str()),
        "result": format!(
            "Read back, the controller holds the image; {} bytes differ only in the spans its own reprogramming code keeps (its log of reprogrammings, its start marker).",
            done.kept_differences
        ),
    }))
}
