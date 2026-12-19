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
    call("map_obd_pids", args)
}

fn call(tool: &str, args: Value) -> Value {
    let lib = Library::load(repo().join("defs")).unwrap();
    let e = Engine::new(lib, patina_vendor::behaviors(&[&patina_nissan::Nissan]), None).unwrap();
    let mut c = Connection::default();
    let init = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "0" } } });
    mcp::handle(&e, &mut c, &init).unwrap();
    let msg = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": tool, "arguments": args } });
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

/// `map_analog_inputs` finds the 9GC4B's sensor wiring as its definition has it from the sweep
/// done by hand (KNOWLEDGE §2a): pedal D on AN5, throttle A on AN6, the battery on AN14, coolant
/// at position 0 of the multiplexer in front of AN3; AN0 is wired back from a port.
#[test]
fn analog_inputs_are_found_by_what_follows_them() {
    let Some(path) = patina_re::rig::find_image(&patina_defs::Library::load_default().unwrap(), "9GC4B") else {
        eprintln!("no image of software 9GC4B in a project's images/: skipped");
        return;
    };
    let m = call("map_analog_inputs", json!({ "image": path, "channels": [0, 3, 5, 6, 9, 14], "pids": [0x05, 0x0f, 0x11, 0x42, 0x49] }));
    let inputs = m["inputs"].as_array().unwrap();
    let follows = |input: &str| -> Vec<String> {
        inputs.iter().filter(|i| i["input"] == input).flat_map(|i| i["pids"].as_array().unwrap().iter().map(|p| p["pid"].as_str().unwrap().to_string())).collect()
    };
    assert_eq!(follows("AN5"), ["49"], "{m}");
    assert!(follows("AN6").contains(&"11".to_string()), "{m}");
    assert_eq!(follows("AN14"), ["42"], "{m}");
    assert_eq!(follows("AN3 at position 0"), ["05"], "{m}");
    assert_eq!(follows("AN3 at position 1"), ["0F"], "{m}");
    assert!(m["quiet"].as_array().unwrap().iter().any(|q| q["input"] == "AN9"), "{m}");
    assert_eq!(m["looped"], json!(["AN0"]));
    let an5 = inputs.iter().find(|i| i["input"] == "AN5").unwrap();
    assert_eq!(an5["wired"], json!(["pedal"]));
    // Pedal D as the 9GC4B reads it: 0 % at 1 V (released), rising with the voltage.
    let points = an5["pids"][0]["points"].as_array().unwrap();
    let at = |v: f64| points.iter().find(|p| p[0].as_f64() == Some(v)).unwrap()[1].as_f64().unwrap();
    assert!(at(1.0) < 2.0 && at(4.0) > at(2.0), "{an5}");
}
