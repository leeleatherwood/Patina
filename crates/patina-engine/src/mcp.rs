//! The Model Context Protocol, independent of how messages travel (HTTP or stdio).
//!
//! JSON-RPC 2.0. Supported: `initialize`, `ping`, `tools/list`, `tools/call` and the
//! `initialized` / `cancelled` notifications. Each MCP connection becomes one AI client of
//! the session, labelled with the name the client gives.

use std::io::{self, BufRead, Write};

use serde_json::{Value, json};

use patina_session::{ClientId, ClientKind};

use crate::{Engine, tools};

/// Protocol versions this server speaks, newest first.
pub const PROTOCOL_VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

pub const INSTRUCTIONS: &str = "\
Patina is a powertrain tuning and integration workbench. You work on a shared session that a \
person may be watching live in the Patina GUI.

- The draft: calibration tables. Read them with list_tables / read_table. Edit them with \
edit_table (every edit needs a rationale; add a prediction when you expect a measurable \
result). Edits change only the draft, never a vehicle.
- Show where you are working with focus; the GUI follows. If the person refers to \"this\" or \
\"what I selected\", call read_selection.
- To suggest rather than apply, use propose_edits; accept_proposal applies it.
- Reading and writing a controller go over the diagnostic connection through the flash method \
its definition names (diagnostics_status lists the methods built in), key on and engine stopped. \
read_controller reads its whole image into a new file; read_memory looks at a few bytes of one \
Patina does not know yet, with a known definition's method. Writing takes two calls: prepare_write \
(target, summary, prediction, the image file) returns a plan — the controller, its method, the \
channel, the image's SHA-256 and where the backup goes; then call write_controller with exactly \
the plan's fields. The person's client may ask them to approve that call; the fields are what they \
see, and anything different is refused. Say what the image changes and why before writing.
- Definitions (engines, transmissions, controllers, vehicles, CAN message sets) are in \
list_definitions / read_definition. simulate_drive runs a drive in the simulator.
- Diagnostics (OBD-II): connect_vehicle opens one connection to a vehicle, shared with the \
person's scan tab (diagnostics_status shows it). list_modules shows which modules answer \
(engine, transmission…) by id, 11-bit or 29-bit; read_pids, read_trouble_codes, read_freeze_frame, \
read_readiness and read_vehicle_info read one (module) or broadcast. open_enhanced_session (on one \
module) then read_enhanced reach the manufacturer's parameters. clear_trouble_codes erases one module's \
codes, freeze frame and readiness: read its codes first and say why before clearing.
- Simulation sessions run a controller image on its simulated board and engine (in its vehicle \
when one runs it), step by step: sim_open, then sim_run (inputs set and scheduled — pedal, lever, \
key, crank, analog inputs, pins, RAM holds — for an emulated time or until a condition, a line \
per interval), sim_probe (values on each line, writers of an address), sim_read, sim_send (raw frames on its diagnostic wire), sim_obd (a scan \
tool on its diagnostic link), sim_checkpoint / sim_restore, sim_save_state, sim_list, sim_close. \
Time moves only in sim_run. The documentation's bring-up guide (site/src/howto/bring-up.md) is the method for bringing a new controller up.
- Facts carry evidence grades: [M] manual, [O] observed, [I] inferred, [D] derived, [W] web.";

/// One MCP connection's state.
#[derive(Debug, Clone, Default)]
pub struct Connection {
    pub client: Option<ClientId>,
    pub protocol: Option<String>,
}

fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn result(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

/// Whether a message (or batch) contains an `initialize` request.
pub fn is_initialize(msg: &Value) -> bool {
    match msg {
        Value::Array(items) => items.iter().any(is_initialize),
        m => m.get("method").and_then(Value::as_str) == Some("initialize"),
    }
}

/// Handle a message or a batch. Returns the response(s), or `None` when there is nothing to
/// answer (notifications, responses).
pub fn handle(engine: &Engine, conn: &mut Connection, msg: &Value) -> Option<Value> {
    match msg {
        Value::Array(items) if items.is_empty() => Some(error(&Value::Null, -32600, "empty batch")),
        Value::Array(items) => {
            let out: Vec<Value> = items.iter().filter_map(|m| handle_one(engine, conn, m)).collect();
            (!out.is_empty()).then_some(Value::Array(out))
        }
        m => handle_one(engine, conn, m),
    }
}

fn handle_one(engine: &Engine, conn: &mut Connection, msg: &Value) -> Option<Value> {
    let Some(obj) = msg.as_object() else {
        return Some(error(&Value::Null, -32600, "a message must be a JSON object"));
    };
    let method = obj.get("method").and_then(Value::as_str);
    let id = obj.get("id");
    let params = obj.get("params").cloned().unwrap_or(Value::Null);

    let (Some(method), Some(id)) = (method, id) else {
        // A notification (no id) or a response to us (no method): nothing to answer.
        return None;
    };

    if method != "initialize" && method != "ping" && conn.client.is_none() {
        return Some(error(id, -32600, "not initialized: send initialize first"));
    }
    Some(match method {
        "initialize" => initialize(engine, conn, id, &params),
        "ping" => result(id, json!({})),
        "tools/list" => result(id, json!({ "tools": tools::list() })),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(error(id, -32602, "tools/call needs a tool name"));
            };
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            let client = conn.client.expect("checked above");
            match tools::call(engine, client, name, &args) {
                Some(r) => result(id, r),
                None => error(id, -32602, &format!("unknown tool: {name}")),
            }
        }
        other => error(id, -32601, &format!("method not found: {other}")),
    })
}

fn initialize(engine: &Engine, conn: &mut Connection, id: &Value, params: &Value) -> Value {
    if conn.client.is_some() {
        return error(id, -32600, "already initialized");
    }
    let asked = params.get("protocolVersion").and_then(Value::as_str);
    let version = asked.filter(|v| PROTOCOL_VERSIONS.contains(v)).unwrap_or(PROTOCOL_VERSIONS[1]);
    let info = params.get("clientInfo");
    let name = info.and_then(|i| i.get("name")).and_then(Value::as_str).unwrap_or("MCP client");
    let label = match info.and_then(|i| i.get("version")).and_then(Value::as_str) {
        Some(v) => format!("{name} {v}"),
        None => name.to_string(),
    };
    let client = match engine.session().connect(ClientKind::Ai, &label) {
        Ok(c) => c,
        Err(e) => return error(id, -32603, &e.to_string()),
    };
    conn.client = Some(client);
    conn.protocol = Some(version.to_string());
    result(
        id,
        json!({
            "protocolVersion": version,
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": {
                "name": "patina",
                "title": "Patina",
                "version": env!("CARGO_PKG_VERSION"),
            },
            "instructions": INSTRUCTIONS,
        }),
    )
}

/// The connection ends: its session client disconnects.
pub fn close(engine: &Engine, conn: &Connection) {
    if let Some(c) = conn.client {
        let _ = engine.session().disconnect(c);
    }
}

/// Serve one MCP client over newline-delimited JSON (stdio), in this process, until the input
/// ends; then its session client disconnects.
pub fn serve_lines(engine: &Engine, input: impl BufRead, mut output: impl Write) -> io::Result<()> {
    let mut conn = Connection::default();
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => handle(engine, &mut conn, &msg),
            Err(e) => Some(error(&Value::Null, -32700, &format!("parse error: {e}"))),
        };
        if let Some(r) = reply {
            writeln!(output, "{r}")?;
            output.flush()?;
        }
    }
    close(engine, &conn);
    Ok(())
}
