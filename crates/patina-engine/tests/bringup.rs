//! The bring-up tools over MCP: `check_board` and the simulation session (`sim_open`, `sim_send`
//! … `sim_close`). Needs an image in a project's `images/`: software 9GC4B (a Nissan VK56DE ECM, SH7058
//! board) or 12587603 (a GM P59, CPU32); each test is skipped without its image.

use std::path::PathBuf;

use patina_defs::Library;
use patina_engine::{Connection, Engine, mcp};
use serde_json::{Value, json};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

struct Client {
    e: std::sync::Arc<Engine>,
    c: Connection,
    n: u64,
}

impl Client {
    fn new() -> Client {
        let lib = Library::load(repo().join("defs")).unwrap();
        let e = Engine::new(lib, patina_vendor::behaviors(&[&patina_nissan::Nissan]), None).unwrap();
        let mut c = Connection::default();
        let init = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "0" } } });
        mcp::handle(&e, &mut c, &init).unwrap();
        Client { e, c, n: 1 }
    }

    /// Call a tool: its result, or the error text.
    fn call(&mut self, name: &str, args: Value) -> Result<Value, String> {
        self.n += 1;
        let msg = json!({ "jsonrpc": "2.0", "id": self.n, "method": "tools/call", "params": { "name": name, "arguments": args } });
        let r = mcp::handle(&self.e, &mut self.c, &msg).unwrap();
        let res = &r["result"];
        assert!(res.is_object(), "{r}");
        if res["isError"].as_bool().unwrap() { Err(res["content"][0]["text"].as_str().unwrap_or("").to_string()) } else { Ok(res["structuredContent"].clone()) }
    }

    fn ok(&mut self, name: &str, args: Value) -> Value {
        self.call(name, args).unwrap_or_else(|e| panic!("{name}: {e}"))
    }
}

/// The 9GC4B handed to its boot loader with ATU channel 1's counter B taken off the chip:
/// the report names the loader's tick, vector 96 (handler 0xCF0), as installed and never taken.
#[test]
fn check_board_names_the_loaders_missing_tick() {
    let Some(path) = patina_re::rig::find_image(&patina_defs::Library::load_default().unwrap(), "9GC4B") else {
        eprintln!("no image of software 9GC4B in a project's images/: skipped");
        return;
    };
    let mut c = Client::new();
    let r = c.ok(
        "check_board",
        json!({
            "image": path,
            "duration_ms": 3000,
            "without_timers": ["1B"],
            "frames": [{ "at_ms": 2000, "request": "1085" }, { "at_ms": 2100, "request": "2781" }],
            "codes": false,
        }),
    );
    assert_eq!(r["without_timers"], json!(["1B"]));
    let never = r["never_taken"].as_array().unwrap();
    assert!(never.iter().any(|v| v["vector"] == 96 && v["vbr"] == "0x0" && v["handler"] == "0xcf0"), "{never:#?}");
    // The application answered the hand-off before the loader took over.
    assert!(r["sent"].as_array().unwrap().iter().any(|s| s["frame"]["id"] == "0x7e8"), "{}", r["sent"]);
    assert!(!r["spins"].as_array().unwrap().is_empty());

    // Unknown timers are refused, naming those the chip has.
    let e = c.call("check_board", json!({ "image": path, "duration_ms": 10, "without_timers": ["9Z"] })).unwrap_err();
    assert!(e.contains("1B"), "{e}");
}

/// A simulation session: after a 3 s idle the 9GC4B's application takes `10 85`, then `27 81`
/// hands it to the boot loader, which answers `67 81` and a seed.
#[test]
fn a_sim_session_reaches_the_loaders_seed() {
    let Some(path) = patina_re::rig::find_image(&patina_defs::Library::load_default().unwrap(), "9GC4B") else {
        eprintln!("no image of software 9GC4B in a project's images/: skipped");
        return;
    };
    let mut c = Client::new();
    let open = c.ok("sim_open", json!({ "image": path, "vehicle": "none", "state": "none", "start": false }));
    let s = open["session"].as_str().unwrap().to_string();
    assert_eq!(open["runner"], "vehicle");
    let idle = c.ok("sim_run", json!({ "session": s, "duration_ms": 3000, "every_ms": 1000 }));
    assert!((idle["ms"].as_f64().unwrap() - 3000.0).abs() < 1.0, "{idle}");

    let a = c.ok("sim_obd", json!({ "session": s, "request": "10 85", "module": "7E0", "timeout_ms": 500 }));
    let f = &a["answers"].as_array().unwrap()[0];
    assert_eq!(f["from"], "0x7e8");
    assert!(f["data"].as_str().unwrap().starts_with("50 85"), "{a}");
    let a = c.ok("sim_obd", json!({ "session": s, "request": "27 81", "module": "7E0" }));
    let f = &a["answers"].as_array().unwrap()[0];
    let data = f["data"].as_str().unwrap();
    assert!(data.starts_with("67 81"), "{a}");
    assert_ne!(&data[6..17], "00 00 00 00", "a seed: {a}");

    // The loader runs with VBR 0, from its RAM copy.
    let regs = c.ok("sim_read", json!({ "session": s, "registers": true, "mailboxes": true, "dump": { "address": "0xffff0800", "size": 16 } }));
    assert_eq!(regs["registers"]["vbr"], "0x0", "{regs}");
    assert_eq!(regs["dump"].as_array().unwrap().len(), 1);
    let boxes = regs["mailboxes"][1]["boxes"].as_array().unwrap();
    assert!(boxes.iter().any(|b| b["id"] == "0x7e0" && b["receives"] == true), "{boxes:?}");

    c.ok("sim_close", json!({ "session": s }));
    assert!(c.call("sim_run", json!({ "session": s, "duration_ms": 1 })).is_err());
}

/// Watches see the hand-off: the application sets 0xFFFFB89F bit 5 when 27 81 hands over.
#[test]
fn a_sim_watch_sees_the_handoff_flag() {
    let Some(path) = patina_re::rig::find_image(&patina_defs::Library::load_default().unwrap(), "9GC4B") else {
        eprintln!("no image of software 9GC4B in a project's images/: skipped");
        return;
    };
    let mut c = Client::new();
    let s = c.ok("sim_open", json!({ "image": path, "vehicle": "none", "state": "none", "start": false }))["session"].as_str().unwrap().to_string();
    c.ok("sim_run", json!({ "session": s, "duration_ms": 3000, "every_ms": 3000 }));
    c.ok("sim_send", json!({ "session": s, "data": "02 10 85", "timeout_ms": 500 }));
    c.ok("sim_probe", json!({ "session": s, "writes": ["0xffffb89f"], "reads": ["0xffffb89f"] }));
    c.ok("sim_send", json!({ "session": s, "data": "02 27 81" }));
    let r = c.ok("sim_run", json!({ "session": s, "duration_ms": 1000, "every_ms": 1000 }));
    let line = &r["lines"][0];
    let w = line["writes"].as_array().unwrap();
    assert!(w.iter().any(|x| x["pc"] == 0xe9dcc && x["value"].as_u64().unwrap_or(0) & 0x20 != 0 && x["count"].as_u64() >= Some(1)), "{w:#?}");
    // And who reads it: the loader hand-off's test of the flag.
    assert!(!line["reads"].as_array().unwrap().is_empty(), "{line}");
    c.ok("sim_close", json!({ "session": s }));
}

/// The same report on a CPU32 board.
#[test]
fn check_board_runs_a_cpu32_board() {
    let Some(path) = patina_re::rig::find_image(&patina_defs::Library::load_default().unwrap(), "12587603") else {
        eprintln!("no image of software 12587603 in a project's images/: skipped");
        return;
    };
    let mut c = Client::new();
    let r = c.ok("check_board", json!({ "image": path, "duration_ms": 1000 }));
    assert!(r["stop"].is_null(), "{r}");
    assert!(!r["taken"].as_array().unwrap().is_empty());
    assert!(r["codes"]["stored"].is_array(), "{}", r["codes"]);
    assert!(r["sent"].as_array().unwrap().iter().all(|s| s["frame"].is_string()));
    // A CPU32 image opens on the board runner; its writes are traced from reset.
    let o = c.ok("sim_open", json!({ "image": path, "state": "none" }));
    assert_eq!((o["runner"].clone(), o["cpu"].clone()), (json!("board"), json!("mc68336")));
    c.ok("sim_probe", json!({ "session": o["session"], "writes": [{ "address": "0xfffa00", "size": 2 }] }));
    c.ok("sim_run", json!({ "session": o["session"], "duration_ms": 50 }));
    let w = c.ok("sim_read", json!({ "session": o["session"] }))["watched"].clone();
    assert!(w.as_array().is_some_and(|w| !w.is_empty()), "the SCIM's configuration register is written at reset: {w}");
    let r = c.ok("sim_read", json!({ "session": o["session"], "registers": true, "interrupts": true }));
    assert!(r["registers"]["pc"].is_string() && r["interrupts"].is_array(), "{r}");
    c.ok("sim_close", json!({ "session": o["session"] }));
}
