//! `map_obd_pids` over MCP: the GM P59 (software 12587603, J1850) and the Nissan VK56DE ECM
//! (9GC4B, CAN) asked on their rigs, images from the projects' `images/`; each test is
//! skipped without its image.

use std::path::PathBuf;

use patina_defs::Library;
use patina_engine::{Connection, Engine, mcp};
use serde_json::{Value, json};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn map(args: Value) -> Value {
    let lib = Library::load(repo().join("defs")).unwrap();
    let e = Engine::new(lib, patina_vendor::behaviors(&[&patina_nissan::Nissan]), None).unwrap();
    let mut c = Connection::default();
    let init = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "0" } } });
    mcp::handle(&e, &mut c, &init).unwrap();
    let msg = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "map_obd_pids", "arguments": args } });
    let r = mcp::handle(&e, &mut c, &msg).unwrap();
    let res = &r["result"];
    assert!(!res["isError"].as_bool().unwrap(), "{}", res["content"][0]["text"]);
    res["structuredContent"].clone()
}

/// The one variable a PID was mapped to: (address, counts per unit, offset).
fn var(m: &Value, p: &str) -> (String, f64, f64) {
    let e = m["pids"].as_array().unwrap().iter().find(|x| x["pid"] == p).unwrap_or_else(|| panic!("no PID {p}"));
    let v = e["variables"].as_array().unwrap_or_else(|| panic!("{e}"));
    assert_eq!(v.len(), 1, "{e}");
    (v[0]["address"].as_str().unwrap().to_string(), v[0]["counts_per_unit"].as_f64().unwrap(), v[0]["offset"].as_f64().unwrap())
}

fn near(x: f64, want: f64, tol: f64) -> bool {
    (x - want).abs() <= tol
}

#[test]
fn a_j1850_controller_s_pids_name_its_variables() {
    let Some(path) = patina_re::rig::find_image(&patina_defs::Library::load_default().unwrap(), "12587603") else {
        eprintln!("no image of software 12587603 in a project's images/: skipped");
        return;
    };
    let m = map(json!({ "image": path, "pids": [0x05, 0x0c, 0x0d, 0x10, 0x11] }));
    assert_eq!(m["network"], "J1850 VPW");
    assert!(m["supported"].as_array().unwrap().iter().any(|p| p == "0C"));
    // As KNOWLEDGE §2b has them from the code: speed 5.12 a rpm, coolant 0xFFADB8, MAF
    // × 128, throttle 0x1400 = 100 %, vehicle speed 128 a mph.
    let (a, k, _) = var(&m, "0C");
    assert!(a == "0xffa562" && near(k, 5.12, 0.01), "{a} {k}");
    let (a, k, _) = var(&m, "05");
    assert!(a == "0xffadb8" && near(k, 25.6, 0.1), "{a} {k}");
    let (a, k, _) = var(&m, "10");
    assert!(a == "0xffac82" && near(k, 128.0, 0.5), "{a} {k}");
    let (a, k, _) = var(&m, "11");
    assert!(a == "0xffa598" && near(k, 51.2, 0.3), "{a} {k}");
    let (a, k, _) = var(&m, "0D");
    assert!(a == "0xffaec0" && near(k, 128.0 / 1.609, 0.3), "{a} {k}");
}

#[test]
fn a_can_controller_s_pids_name_its_variables() {
    let Some(path) = patina_re::rig::find_image(&patina_defs::Library::load_default().unwrap(), "9GC4B") else {
        eprintln!("no image of software 9GC4B in a project's images/: skipped");
        return;
    };
    let m = map(json!({ "image": path, "pids": [0x05, 0x0c, 0x0d] }));
    assert_eq!(m["network"], "CAN");
    let (a, k, _) = var(&m, "0C");
    assert!(a == "0xffff1254" && near(k, 0.08, 0.001), "{a} {k}");
    let (a, k, o) = var(&m, "05");
    assert!(a == "0xffff4724" && near(k, 1.0, 0.01) && near(o, -40.0, 0.1), "{a} {k} {o}");
    let (a, k, _) = var(&m, "0D");
    assert!(a == "0xffff11e8" && near(k, 0.5, 0.01), "{a} {k}");
}

#[test]
fn status_pids_are_answered_not_mapped() {
    let Some(path) = patina_re::rig::find_image(&patina_defs::Library::load_default().unwrap(), "12587603") else {
        eprintln!("no image of software 12587603 in a project's images/: skipped");
        return;
    };
    let m = map(json!({ "image": path, "pids": [0x01] }));
    let e = &m["pids"][0];
    assert!(e["answer"].is_string() && e["variables"].is_null() && e["note"].as_str().unwrap().contains("status"), "{e}");
}
