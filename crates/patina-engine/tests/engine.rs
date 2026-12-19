//! The engine end to end: MCP protocol, tools, HTTP transport, stdio bridge, journal.

use std::{
    io::{BufRead, BufReader, Cursor, Read, Write},
    net::TcpStream,
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use patina_defs::Library;
use patina_engine::{Connection, Engine, bridge, http::HttpServer, mcp};
use patina_session::{ClientKind, Edit, Op};
use serde_json::{Value, json};

fn repo() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

fn engine_with(journal: Option<PathBuf>) -> Arc<Engine> {
    let lib = Library::load(repo().join("defs")).unwrap();
    let e = Engine::new(lib, patina_vendor::behaviors(&[&patina_nissan::Nissan]), journal).unwrap();
    e.load_tables_file(&repo().join("projects/demo/demo-calibration.json")).unwrap();
    e
}

/// How many tables the demo file holds.
fn demo_tables() -> usize {
    let text = std::fs::read_to_string(repo().join("projects/demo/demo-calibration.json")).unwrap();
    serde_json::from_str::<Vec<Value>>(&text).unwrap().len()
}

fn engine() -> Arc<Engine> {
    engine_with(None)
}

fn rpc(e: &Engine, c: &mut Connection, id: u64, method: &str, params: Value) -> Value {
    let msg = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
    mcp::handle(e, c, &msg).expect("a request gets an answer")
}

fn connect(e: &Engine) -> Connection {
    let mut c = Connection::default();
    let r = rpc(
        e,
        &mut c,
        1,
        "initialize",
        json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "claude-code", "version": "2.0" } }),
    );
    assert!(r.get("result").is_some(), "{r}");
    c
}

/// Call a tool; returns (is_error, structured or text result).
fn tool(e: &Engine, c: &mut Connection, name: &str, args: Value) -> (bool, Value) {
    let r = rpc(e, c, 9, "tools/call", json!({ "name": name, "arguments": args }));
    let res = &r["result"];
    let is_error = res["isError"].as_bool().unwrap();
    let out = if is_error { res["content"][0]["text"].clone() } else { res["structuredContent"].clone() };
    (is_error, out)
}

#[test]
fn initialize_negotiates_and_registers_an_ai_client() {
    let e = engine();
    let mut c = Connection::default();
    // Before initialize, only ping works.
    let r = rpc(&e, &mut c, 1, "tools/list", json!({}));
    assert_eq!(r["error"]["code"], -32600);
    assert_eq!(rpc(&e, &mut c, 2, "ping", json!({}))["result"], json!({}));

    let r = rpc(&e, &mut c, 3, "initialize", json!({ "protocolVersion": "2025-03-26", "clientInfo": { "name": "claude-code", "version": "2.0" } }));
    assert_eq!(r["result"]["protocolVersion"], "2025-03-26", "the client's version, if known");
    assert_eq!(r["result"]["serverInfo"]["name"], "patina");
    assert!(r["result"]["capabilities"]["tools"].is_object());
    assert!(r["result"]["instructions"].as_str().unwrap().contains("prepare_write"));

    let client = c.client.unwrap();
    let st = e.session();
    let info = &st.state().clients[&client];
    assert_eq!(info.kind, ClientKind::Ai);
    assert_eq!(info.label, "claude-code 2.0");
    drop(st);

    let mut c2 = Connection::default();
    let r = rpc(&e, &mut c2, 1, "initialize", json!({ "protocolVersion": "1999-01-01" }));
    assert_eq!(r["result"]["protocolVersion"], "2025-06-18", "unknown version: ours");
    assert_eq!(rpc(&e, &mut c2, 2, "initialize", json!({}))["error"]["code"], -32600);
    assert_eq!(rpc(&e, &mut c2, 3, "resources/list", json!({}))["error"]["code"], -32601);
}

#[test]
fn notifications_get_no_answer_and_batches_get_one_each() {
    let e = engine();
    let mut c = connect(&e);
    let n = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    assert!(mcp::handle(&e, &mut c, &n).is_none());
    let batch = json!([
        { "jsonrpc": "2.0", "id": 1, "method": "ping" },
        n,
        { "jsonrpc": "2.0", "id": 2, "method": "ping" },
    ]);
    let r = mcp::handle(&e, &mut c, &batch).unwrap();
    assert_eq!(r.as_array().unwrap().len(), 2);
}

#[test]
fn tool_annotations_match_their_risk() {
    let e = engine();
    let mut c = connect(&e);
    let r = rpc(&e, &mut c, 2, "tools/list", json!({}));
    let tools = r["result"]["tools"].as_array().unwrap();
    let get = |name: &str| tools.iter().find(|t| t["name"] == name).unwrap().clone();
    for t in tools {
        let a = &t["annotations"];
        assert_eq!(a["openWorldHint"], false, "{}", t["name"]);
        assert!(!(a["readOnlyHint"] == true && a["destructiveHint"] == true), "{} cannot be both", t["name"]);
        assert_eq!(t["inputSchema"]["type"], "object");
        assert!(t["description"].as_str().unwrap().len() > 20);
    }
    for name in ["status", "read_table", "read_selection", "simulate_drive", "read_definition"] {
        assert_eq!(get(name)["annotations"]["readOnlyHint"], true, "{name}");
    }
    for name in ["edit_table", "prepare_write", "accept_proposal", "focus"] {
        let a = get(name)["annotations"].clone();
        assert_eq!((a["readOnlyHint"].clone(), a["destructiveHint"].clone()), (json!(false), json!(false)), "{name}");
    }
    assert_eq!(get("write_controller")["annotations"]["destructiveHint"], true);
    // Exactly two tools can change what a controller stores: writing it, clearing its codes.
    let destructive: Vec<_> = tools.iter().filter(|t| t["annotations"]["destructiveHint"] == true).map(|t| t["name"].clone()).collect();
    assert_eq!(destructive, [json!("write_controller"), json!("clear_trouble_codes")]);
    // The write tool's arguments are the whole plan, so a permission prompt shows it.
    let req = get("write_controller")["inputSchema"]["required"].clone();
    for f in ["plan", "role", "summary", "prediction", "controller", "method", "channel", "image", "image_sha256", "backup"] {
        assert!(req.as_array().unwrap().contains(&json!(f)), "{f}");
    }
}

#[test]
fn edits_through_mcp_land_in_the_shared_session() {
    let e = engine();
    let mut c = connect(&e);
    let rx = e.session().subscribe();

    let (bad, msg) = tool(&e, &mut c, "edit_table", json!({ "table": "spark_main", "op": { "op": "add", "delta": 1.0 } }));
    assert!(bad, "rationale is required by the schema and the session");
    assert!(msg.as_str().unwrap().contains("rationale"), "{msg}");

    let (bad, r) = tool(
        &e,
        &mut c,
        "edit_table",
        json!({
            "table": "spark_main",
            "cells": { "row": 7, "col": 4, "rows": 2, "cols": 2 },
            "op": { "op": "scale", "factor": 0.95 },
            "rationale": "knock at 2800-3600 rpm, 90-100 kPa",
            "prediction": "knock count 0 in the next pull"
        }),
    );
    assert!(!bad, "{r}");
    assert_eq!(r["changed_cells"], 4);
    let change = r["change"].as_u64().unwrap();

    let ev: Vec<_> = rx.try_iter().collect();
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].seq, change);
    assert_eq!(ev[0].client, c.client.unwrap());

    // A person in the GUI sees it and selects cells; the AI reads the selection.
    let gui = e.session().connect(ClientKind::Gui, "GUI").unwrap();
    e.session().select(gui, Some(patina_session::Place::table("spark_main", Some(patina_session::Cells::rect(7, 4, 2, 2))))).unwrap();
    let (_, sel) = tool(&e, &mut c, "read_selection", json!({}));
    assert_eq!(sel["table"]["values"].as_array().unwrap().len(), 2);
    assert_eq!(sel["table"]["x"]["breakpoints"], json!([2800.0, 3600.0]));

    let (_, t) = tool(&e, &mut c, "read_table", json!({ "table": "spark_main", "cells": { "row": 7, "col": 4, "rows": 1, "cols": 1 } }));
    assert_eq!(t["recent_changes"][0]["change"], change);
    assert_eq!(t["recent_changes"][0]["by"], "claude-code 2.0");

    let (bad, u) = tool(&e, &mut c, "undo_change", json!({}));
    assert!(!bad, "{u}");
    assert_eq!(u["undid"], change);
}

#[test]
fn tool_failures_are_results_the_ai_can_read() {
    let e = engine();
    let mut c = connect(&e);
    let (bad, msg) = tool(&e, &mut c, "edit_table", json!({ "table": "spark_main", "op": { "op": "add", "delta": 40.0 }, "rationale": "test" }));
    assert!(bad);
    assert!(msg.as_str().unwrap().contains("outside the limits"), "{msg}");
    let (bad, msg) = tool(&e, &mut c, "read_table", json!({ "table": "nope" }));
    assert!(bad && msg.as_str().unwrap().contains("no table"));
    let (bad, msg) = tool(&e, &mut c, "read_table", json!({ "table": "spark_main", "extra": 1 }));
    assert!(bad && msg.as_str().unwrap().contains("unknown field"), "{msg}");
    let r = rpc(&e, &mut c, 5, "tools/call", json!({ "name": "no_such_tool", "arguments": {} }));
    assert_eq!(r["error"]["code"], -32602);
}

#[test]
fn a_write_is_planned_against_an_image_and_the_connection() {
    // The full path (read, plan, write, backup) runs against a fake controller in
    // tests/flash.rs; here only what is refused before any vehicle is reached.
    let e = engine();
    let mut c = connect(&e);
    let (bad, msg) = tool(&e, &mut c, "prepare_write", json!({ "role": "ecm", "summary": "spark -5 % at high load", "prediction": "no knock at WOT" }));
    assert!(bad && msg.as_str().unwrap().contains("image"), "a plan writes an image: {msg}");
    let img = std::env::temp_dir().join(format!("patina-engine-test-{}.bin", std::process::id()));
    std::fs::write(&img, [0u8; 16]).unwrap();
    let (bad, msg) = tool(&e, &mut c, "prepare_write", json!({ "role": "ecm", "summary": "x", "prediction": "y", "image": img }));
    assert!(bad && msg.as_str().unwrap().contains("no vehicle connected"), "{msg}");
    let _ = std::fs::remove_file(&img);
    assert!(e.session().state().writes.is_empty(), "no plan");
    let args = json!({
        "plan": 1, "role": "ecm", "summary": "x", "prediction": "y", "controller": "c", "method": "m",
        "channel": "tcp:127.0.0.1:35000?mode=normal", "image": "x.bin", "image_sha256": "0".repeat(64), "backup": "b.bin",
    });
    let (bad, msg) = tool(&e, &mut c, "write_controller", args);
    assert!(bad && msg.as_str().unwrap().contains("nothing written"), "{msg}");
}

#[test]
fn proposals_through_mcp() {
    let e = engine();
    let mut c = connect(&e);
    let (bad, p) = tool(
        &e,
        &mut c,
        "propose_edits",
        json!({
            "title": "Later 3-4 at full pedal",
            "rationale": "flare at 5600",
            "prediction": "no flare",
            "edits": [{ "table": "upshift_34", "cells": { "row": 0, "col": 4, "rows": 1, "cols": 1 }, "op": { "op": "add", "delta": 200.0 } }]
        }),
    );
    assert!(!bad, "{p}");
    assert_eq!(p["edits"][0]["after"], json!([5800.0]));
    let (bad, a) = tool(&e, &mut c, "accept_proposal", json!({ "proposal": p["proposal"] }));
    assert!(!bad, "{a}");
    assert_eq!(e.session().table("upshift_34").unwrap().get(0, 4), 5800.0);
}

#[test]
fn simulate_and_read_definitions() {
    let e = engine();
    let mut c = connect(&e);
    let (bad, r) = tool(&e, &mut c, "simulate_drive", json!({ "transmission": "jr913e" }));
    assert!(!bad, "{r}");
    assert_eq!(r["highest_gear"], 9);
    assert_eq!(r["torque_cuts_applied"], r["upshifts"], "virtual gears: every cut applied");
    let (_, r) = tool(&e, &mut c, "simulate_drive", json!({ "transmission": "jr913e", "true_gears": true }));
    assert!(r["invalid_gear_codes"].as_u64().unwrap() > 0);

    let (bad, d) = tool(&e, &mut c, "read_definition", json!({ "kind": "transmissions", "id": "jr913e" }));
    assert!(!bad, "{d}");
    assert_eq!(d["id"], "jr913e");
    assert!(d["toml"].as_str().unwrap().contains("forward"));
    let (_, l) = tool(&e, &mut c, "list_definitions", json!({ "kind": "vehicles" }));
    assert_eq!(l.as_object().unwrap().len(), 1);
}

// ---------------------------------------------------------------- over HTTP

fn post(addr: &str, session: Option<&str>, body: &Value, origin: Option<&str>) -> bridge::HttpResponse {
    let mut h = vec![("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")];
    if let Some(s) = session {
        h.push(("Mcp-Session-Id", s));
    }
    if let Some(o) = origin {
        h.push(("Origin", o));
    }
    bridge::http_request(addr, "POST", "/mcp", &h, body.to_string().as_bytes()).unwrap()
}

#[test]
fn mcp_over_http() {
    let e = engine();
    let running = HttpServer::bind(0).unwrap().spawn(e.clone());
    let addr = running.addr.to_string();
    assert!(bridge::engine_alive(&addr));

    let init = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "vscode" } } });
    let r = post(&addr, None, &init, Some("http://localhost:3000"));
    assert_eq!(r.status, 200);
    let sid = r.header("Mcp-Session-Id").expect("a session id").to_string();

    let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    assert_eq!(post(&addr, Some(&sid), &note, None).status, 202);

    let call = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "status", "arguments": {} } });
    let r = post(&addr, Some(&sid), &call, None);
    assert_eq!(r.status, 200);
    let v: Value = serde_json::from_slice(&r.body).unwrap();
    assert_eq!(v["result"]["isError"], false);
    assert!(v["result"]["structuredContent"]["tables"].as_array().unwrap().len() >= 3);

    assert_eq!(post(&addr, None, &call, None).status, 400, "no session");
    assert_eq!(post(&addr, Some("nope"), &call, None).status, 404, "unknown session");
    assert_eq!(post(&addr, None, &init, Some("http://evil.example")).status, 403, "foreign origin");
    let r = bridge::http_request(&addr, "GET", "/mcp", &[], b"").unwrap();
    assert_eq!(r.status, 405);

    let client = e.session().state().clients.values().filter(|c| c.label == "vscode" && c.connected).count();
    assert_eq!(client, 1);
    let r = bridge::http_request(&addr, "DELETE", "/mcp", &[("Mcp-Session-Id", &sid)], b"").unwrap();
    assert_eq!(r.status, 200);
    assert_eq!(post(&addr, Some(&sid), &call, None).status, 404, "closed");
    assert!(e.session().state().clients.values().all(|c| c.label != "vscode" || !c.connected));
}

#[test]
fn event_stream_replays_then_follows() {
    let e = engine();
    let running = HttpServer::bind(0).unwrap().spawn(e.clone());
    let mut s = TcpStream::connect(running.addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    write!(s, "GET /events?since=0 HTTP/1.1\r\nHost: {}\r\n\r\n", running.addr).unwrap();
    let mut r = BufReader::new(s);

    let mut read_event = || -> Value {
        let mut line = String::new();
        loop {
            line.clear();
            r.read_line(&mut line).unwrap();
            if let Some(d) = line.strip_prefix("data: ") {
                return serde_json::from_str(d.trim()).unwrap();
            }
        }
    };
    // Backlog: the engine connecting, then the demo tables.
    assert_eq!(read_event()["type"], "connected");
    for _ in 0..demo_tables() {
        assert_eq!(read_event()["type"], "table_loaded");
    }
    // Live: a person's edit arrives.
    let gui = e.session().connect(ClientKind::Gui, "GUI").unwrap();
    assert_eq!(read_event()["type"], "connected");
    e.session().edit(gui, Edit::new("upshift_34", patina_session::Cells::cell(0, 0), Op::Add { delta: 50.0 })).unwrap();
    let ev = read_event();
    assert_eq!(ev["type"], "edited");
    assert_eq!(ev["change"]["after"], json!([1750.0]));
}

#[test]
fn stdio_bridge_relays_to_the_engine() {
    let e = engine();
    let running = HttpServer::bind(0).unwrap().spawn(e.clone());
    let addr = running.addr.to_string();
    let input = [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "claude-desktop" } } }),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "list_tables", "arguments": {} } }),
    ]
    .iter()
    .map(Value::to_string)
    .collect::<Vec<_>>()
    .join("\n")
        + "\nnot json\n";
    let mut out = Vec::new();
    bridge::run(&addr, None, Cursor::new(input), &mut out).unwrap();
    let lines: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 4, "three answers and one parse error");
    assert_eq!(lines[0]["id"], 1);
    assert_eq!(lines[1]["id"], 2);
    assert!(lines[1]["result"]["tools"].as_array().unwrap().len() >= 15);
    assert_eq!(lines[2]["result"]["structuredContent"]["tables"].as_array().unwrap().len(), demo_tables());
    assert_eq!(lines[3]["error"]["code"], -32700);
    // At the end of input the bridge closed its MCP session.
    let st = e.session();
    assert!(st.state().clients.values().any(|c| c.label == "claude-desktop" && !c.connected));
}

/// Input lines for the bridge, with `hook` run just before line `before` is read: by then the
/// bridge has answered every earlier line.
struct Scripted<F: FnMut()> {
    lines: std::collections::VecDeque<String>,
    read: usize,
    before: usize,
    hook: Option<F>,
    buf: Vec<u8>,
}

impl<F: FnMut()> std::io::Read for Scripted<F> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if self.buf.is_empty() {
            if self.read == self.before
                && let Some(mut h) = self.hook.take()
            {
                h();
            }
            let Some(l) = self.lines.pop_front() else { return Ok(0) };
            self.read += 1;
            self.buf = format!("{l}\n").into_bytes();
        }
        let n = out.len().min(self.buf.len());
        out[..n].copy_from_slice(&self.buf[..n]);
        self.buf.drain(..n);
        Ok(n)
    }
}

#[test]
fn bridge_reconnects_when_the_engine_restarts() {
    let running = HttpServer::bind(0).unwrap().spawn(engine());
    let addr = running.addr;
    let mut running = Some(running);
    let lines = [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "claude-code" } } }),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" }),
        json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "list_tables", "arguments": {} } }),
    ];
    // Before the tool call: the engine stops and a new one starts on the same port (a new
    // build, the GUI opened again), which knows nothing of the bridge's session.
    let second = engine();
    let restart = {
        let second = second.clone();
        move || {
            drop(running.take());
            // The listener lets go of the port shortly after the server stops.
            let server = (0..50)
                .find_map(|_| {
                    HttpServer::bind(addr.port()).ok().or_else(|| {
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        None
                    })
                })
                .expect("the port comes free");
            // Kept running for the rest of the test.
            std::mem::forget(server.spawn(second.clone()));
        }
    };
    let input = Scripted { lines: lines.iter().map(Value::to_string).collect(), read: 0, before: 3, hook: Some(restart), buf: Vec::new() };
    let mut out = Vec::new();
    bridge::run(&addr.to_string(), None, std::io::BufReader::new(input), &mut out).unwrap();
    let lines: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 4, "{lines:?}");
    assert_eq!(lines[1]["id"], 2);
    assert_eq!(lines[2]["method"], "notifications/tools/list_changed", "the client is told its tools may have changed");
    assert_eq!(lines[3]["id"], 3);
    assert_eq!(lines[3]["result"]["structuredContent"]["tables"].as_array().unwrap().len(), demo_tables(), "answered by the new engine");
    assert!(
        second.session().state().clients.values().any(|c| c.label == "claude-code"),
        "the bridge opened a session on the new engine with the client's own name"
    );
}

#[test]
fn bridge_starts_an_engine_when_none_answers() {
    // A port nothing listens on.
    let port = HttpServer::bind(0).unwrap().addr.port();
    let addr = format!("127.0.0.1:{port}");
    let mut started = 0;
    let mut start = || {
        started += 1;
        let server = (0..50)
            .find_map(|_| {
                HttpServer::bind(port).ok().or_else(|| {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    None
                })
            })
            .expect("the port is free");
        std::mem::forget(server.spawn(engine()));
        true
    };
    let input = [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "claude-code" } } }),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "list_tables", "arguments": {} } }),
    ]
    .iter()
    .map(Value::to_string)
    .collect::<Vec<_>>()
    .join("\n");
    let mut out = Vec::new();
    bridge::run(&addr, Some(&mut start), Cursor::new(input), &mut out).unwrap();
    assert_eq!(started, 1, "started once, then reached");
    let lines: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(lines[0]["result"]["serverInfo"]["name"], "patina");
    assert_eq!(lines[1]["result"]["structuredContent"]["tables"].as_array().unwrap().len(), demo_tables());
}

#[test]
fn bridge_without_an_engine_answers_with_an_error() {
    let input = json!({ "jsonrpc": "2.0", "id": 7, "method": "ping" }).to_string();
    let mut out = Vec::new();
    // Port 9 (discard) on localhost: nothing listens there.
    bridge::run("127.0.0.1:9", None, Cursor::new(input), &mut out).unwrap();
    let v: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(v["id"], 7);
    assert!(v["error"]["message"].as_str().unwrap().contains("patina engine"));
}

#[test]
fn one_engine_per_journal() {
    let dir = std::env::temp_dir().join(format!("patina-engine-lock-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let journal = dir.join("session.jsonl");
    let open = || Engine::new(Library::load(repo().join("defs")).unwrap(), patina_vendor::behaviors(&[&patina_nissan::Nissan]), Some(journal.clone()));
    let first = open().unwrap();
    let err = open().err().expect("a second engine on the same journal is refused");
    assert!(err.contains("in use by another Patina engine"), "{err}");
    drop(first);
    // The journal's writer lets go of the file as the first engine's session ends.
    let again = (0..50).find_map(|_| {
        open().ok().or_else(|| {
            std::thread::sleep(std::time::Duration::from_millis(100));
            None
        })
    });
    assert!(again.is_some(), "free again once the first engine has ended");
    drop(again);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_journal_survives_a_restart() {
    let dir = std::env::temp_dir().join(format!("patina-engine-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let journal = dir.join("session.jsonl");
    {
        let e = engine_with(Some(journal.clone()));
        let mut c = connect(&e);
        let (bad, _) = tool(
            &e,
            &mut c,
            "edit_table",
            json!({ "table": "upshift_34", "cells": { "row": 0, "col": 0, "rows": 1, "cols": 1 }, "op": { "op": "fill", "value": 1900.0 }, "rationale": "smoother light-throttle 3-4" }),
        );
        assert!(!bad);
    }
    std::thread::sleep(Duration::from_millis(200)); // the journal thread flushes
    let e = engine_with(Some(journal.clone()));
    assert_eq!(e.session().table("upshift_34").unwrap().get(0, 0), 1900.0, "edit kept, demo not reloaded over it");
    assert!(e.session().state().clients.values().all(|c| c.kind == ClientKind::Engine || !c.connected));
    let mut text = String::new();
    std::fs::File::open(&journal).unwrap().read_to_string(&mut text).unwrap();
    let replayed = patina_session::State::replay(&patina_session::from_jsonl(&text).unwrap()).unwrap();
    assert_eq!(&replayed, e.session().state(), "file and memory agree");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stdio_served_in_process() {
    let e = engine();
    let input = [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "clientInfo": { "name": "desktop" } } }),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "status", "arguments": {} } }),
    ]
    .iter()
    .map(Value::to_string)
    .collect::<Vec<_>>()
    .join("\n");
    let mut out = Vec::new();
    mcp::serve_lines(&e, Cursor::new(input), &mut out).unwrap();
    let lines: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[1]["result"]["structuredContent"]["clients"].as_array().unwrap().len(), 2, "engine + desktop");
    assert!(e.session().state().clients.values().any(|c| c.label == "desktop" && !c.connected), "closed at end of input");
}

// ---------------------------------------------------------------- the desktop app

/// Follow the event stream from `last_event` (as a reconnecting reader would).
fn follow(addr: std::net::SocketAddr, last_event: Option<u64>) -> BufReader<TcpStream> {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let resume = last_event.map(|n| format!("Last-Event-ID: {n}\r\n")).unwrap_or_default();
    write!(s, "GET /events?since=0 HTTP/1.1\r\nHost: {addr}\r\n{resume}\r\n").unwrap();
    BufReader::new(s)
}

fn next_event(r: &mut BufReader<TcpStream>) -> Value {
    let mut line = String::new();
    loop {
        line.clear();
        r.read_line(&mut line).unwrap();
        if let Some(d) = line.strip_prefix("data: ") {
            return serde_json::from_str(d.trim()).unwrap();
        }
    }
}

#[test]
fn the_engine_serves_no_web_page() {
    let running = HttpServer::bind(0).unwrap().spawn(engine());
    let addr = running.addr.to_string();
    assert_eq!(bridge::http_request(&addr, "GET", "/", &[], b"").unwrap().status, 404);
    assert_eq!(bridge::http_request(&addr, "POST", "/gui/command", &[("Content-Type", "application/json")], b"{}").unwrap().status, 404);
}

#[test]
fn the_desktop_app_and_an_ai_share_the_session() {
    // The desktop app hosts the engine and joins it as a person (a Gui client).
    let e = engine();
    let me = e.session().connect(ClientKind::Gui, "Desktop").unwrap();
    e.session().edit(me, Edit::new("upshift_34", patina_session::Cells::cell(0, 1), Op::Add { delta: 50.0 })).unwrap();
    assert_eq!(e.session().table("upshift_34").unwrap().get(0, 1), 2350.0, "a person's edit needs no rationale");
    let refused = e.session().edit(me, Edit::new("upshift_34", patina_session::Cells::cell(0, 0), Op::Fill { value: 99999.0 }));
    assert!(refused.unwrap_err().to_string().contains("outside the limits"), "limits hold for people too");

    // What the person selects is what an AI reads with read_selection.
    e.session().select(me, Some(patina_session::Place::table("spark_main", Some(patina_session::Cells::rect(0, 0, 2, 2))))).unwrap();
    let mut ai = connect(&e);
    let (_, sel) = tool(&e, &mut ai, "read_selection", json!({}));
    assert_eq!(sel["by"], "Desktop");

    // Undo is the person's own last change, not the AI's.
    let (_, _) = tool(
        &e,
        &mut ai,
        "edit_table",
        json!({
            "table": "upshift_34", "cells": { "row": 0, "col": 2, "rows": 1, "cols": 1 },
            "op": { "op": "add", "delta": 100.0 }, "rationale": "test"
        }),
    );
    e.session().undo(me).unwrap();
    let t = e.session().table("upshift_34").unwrap().clone();
    assert_eq!((t.get(0, 1), t.get(0, 2)), (2300.0, 3300.0), "the AI's +100 stays");
}

#[test]
fn a_reconnecting_reader_resumes_where_it_stopped() {
    let e = engine();
    let running = HttpServer::bind(0).unwrap().spawn(e.clone());
    let last = e.session().state().last_seq;
    let gui = e.session().connect(ClientKind::Gui, "other").unwrap();
    e.session().note(gui, patina_session::Place::table("spark_main", None), "after").unwrap();
    let mut r = follow(running.addr, Some(last));
    let first = next_event(&mut r);
    assert_eq!(first["seq"], last + 1, "nothing before Last-Event-ID is sent again");
}

/// An invented image: varied filler, a 4×4 target-lambda map with stored axes from `at`, its
/// ID at 0x10, and a whole-image sum / exclusive-or pair at 0x20 / 0x24.
fn port_image(at: usize, id: &[u8; 5]) -> Vec<u8> {
    let mut img: Vec<u8> = (0..0x10000u32).map(|i| (i.wrapping_mul(2654435761) >> 11) as u8).collect();
    img[0x10..0x15].copy_from_slice(id);
    img[at..at + 4].copy_from_slice(&[20, 40, 60, 80]); // rpm / 50
    img[at + 4..at + 8].copy_from_slice(&[25, 50, 75, 100]); // load
    for k in 0..16u8 {
        img[at + 8 + k as usize] = 128 + 3 * k;
    }
    img[0x20..0x28].fill(0);
    let words = |img: &[u8]| (0..img.len()).step_by(4).map(|i| u32::from_be_bytes(img[i..i + 4].try_into().unwrap())).collect::<Vec<_>>();
    let w = words(&img);
    let s = w.iter().fold(0u32, |a, &x| a.wrapping_add(x));
    let x = w.iter().fold(0u32, |a, &x| a ^ x);
    img[0x20..0x24].copy_from_slice(&s.to_be_bytes());
    img[0x24..0x28].copy_from_slice(&x.to_be_bytes());
    img
}

#[test]
fn a_definition_is_ported_checked_and_made_a_project() {
    let e = engine();
    let mut c = connect(&e);
    let dir = std::env::temp_dir().join(format!("patina-port-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (a, b) = (dir.join("a.bin"), dir.join("b.bin"));
    std::fs::write(&a, port_image(0x4000, b"AAAA1")).unwrap();
    std::fs::write(&b, port_image(0x4400, b"BBBB2")).unwrap();
    let def = dir.join("a.toml");
    std::fs::write(
        &def,
        r#"name = "Invented ECM A"
kind = "ecm"

[identity]
evidence = "W"

[calibration]
size = 65536
endian = "big"
id = { at = 0x10, len = 5, known = ["AAAA1"] }
evidence = "W"

[[calibration.checksum]]
algorithm = "sum32"
range = [0x0, 0x10000]
at = 0x20
skip = [[0x24, 0x28]]

[[calibration.checksum]]
algorithm = "xor32"
range = [0x0, 0x10000]
at = 0x24
skip = [[0x20, 0x24]]

[[calibration.table]]
table = "fuel.lambda_target"
quantity = "lambda"
at = 0x4008
storage = "u8"
scale = 128
x = { quantity = "engine_speed", at = 0x4000, storage = "u8", count = 4, scale = 0.02 }
y = { quantity = "engine_load", at = 0x4004, storage = "u8", count = 4, scale = 0.25 }
evidence = "W"
"#,
    )
    .unwrap();
    let p = |x: &PathBuf| x.to_string_lossy().into_owned();
    let (err, r) = tool(
        &e,
        &mut c,
        "port_definition",
        json!({
            "image": p(&b), "from_definition": p(&def), "from_image": p(&a), "id_at": "0x10", "id_len": 5,
        }),
    );
    assert!(!err, "{r}");
    assert_eq!(r["check"]["ok"], true, "{r}");
    assert_eq!(r["ported"][0]["to"], "0x4408", "{r}");
    let controller = r["controller"].as_str().unwrap().to_string();
    assert!(controller.contains("known = [\"BBBB2\"]"), "{controller}");

    let (err, r) = tool(&e, &mut c, "check_definition", json!({ "image": p(&b), "definition": controller }));
    assert!(!err && r["ok"] == true, "{r}");
    // The original definition does not describe the other image.
    let original = std::fs::read_to_string(&def).unwrap();
    let (_, r) = tool(&e, &mut c, "check_definition", json!({ "image": p(&b), "definition": original }));
    assert_eq!(r["ok"], false, "{r}");

    let project = dir.join("project");
    let (err, r) = tool(&e, &mut c, "create_project", json!({ "image": p(&b), "definition": controller, "project": p(&project) }));
    assert!(!err, "{r}");
    assert_eq!(r["tables"], 1, "{r}");
    assert!(project.join("ecm/stock.bin").is_file() && project.join("ecm/definition/controller.toml").is_file());
    let _ = std::fs::remove_dir_all(&dir);
}
