//! `decode_lookup` / `evaluate_lookup` over MCP on a CPU32 image (software 12587603, a GM
//! P59) and an SH-2E one (9GC4B, a Nissan VK56DE ECM), found in the projects' `images/`;
//! each test is skipped without its image.

use std::path::PathBuf;

use patina_defs::Library;
use patina_engine::{Connection, Engine, mcp};
use serde_json::{Value, json};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn call(name: &str, args: Value) -> Value {
    let lib = Library::load(repo().join("defs")).unwrap();
    let e = Engine::new(lib, patina_vendor::behaviors(&[&patina_nissan::Nissan]), None).unwrap();
    let mut c = Connection::default();
    let init = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "0" } } });
    mcp::handle(&e, &mut c, &init).unwrap();
    let msg = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": name, "arguments": args } });
    let r = mcp::handle(&e, &mut c, &msg).unwrap();
    let res = &r["result"];
    assert!(!res["isError"].as_bool().unwrap(), "{name}: {}", res["content"][0]["text"]);
    res["structuredContent"].clone()
}

#[test]
fn a_cpu32_spark_table_its_axes_traced_to_speed_and_load_and_a_value_the_firmware_computes() {
    let Some(path) = patina_re::rig::find_image(&patina_defs::Library::load_default().unwrap(), "12587603") else {
        eprintln!("no image of software 12587603 in a project's images/: skipped");
        return;
    };
    // The high-octane spark table, from its address: the call passing it is found.
    let l = call("decode_lookup", json!({ "image": path, "table": "0x10890" }));
    assert_eq!((l["call"].as_str(), l["routine"].as_str(), l["table_register"].as_str()), (Some("0x39fd4"), Some("0x26994"), Some("a0")));
    assert_eq!((l["rows"].as_u64(), l["columns"].as_u64(), l["element_bytes"].as_u64(), l["signed"].as_bool()), (Some(29), Some(25), Some(2), Some(true)));
    assert_eq!(l["other_calls_with_this_table"], json!(["0x3c980"]));
    // Reaching the call needed a flag the probe set itself.
    assert!(l["assumed"].as_array().unwrap().iter().any(|a| a["address"] == "0xff984e"), "{}", l["assumed"]);
    let rows = &l["axes"][0];
    let cols = &l["axes"][1];
    assert_eq!((rows["count_from"].as_str(), cols["count_from"].as_str()), (Some("clamp"), Some("row length")));
    // The rows' position variable, 256 to a row, computed from load (0.04 g a row).
    let pos = &rows["inputs"][0];
    assert_eq!((pos["input"].as_str(), pos["fit"]["step"].as_f64()), (Some("0xffaedc"), Some(256.0)));
    let load = pos["computed"].as_array().unwrap().iter().flat_map(|w| w["inputs"].as_array().unwrap()).find(|i| i["input"] == "0xffa0ca").expect("load");
    assert!((load["fit"]["step"].as_f64().unwrap() - 327.6).abs() < 1.0, "{load}");
    // The columns' position variable computed from engine speed: 1024 a column to the 10th.
    let pos = &cols["inputs"][0];
    let speed = pos["computed"].as_array().unwrap().iter().flat_map(|w| w["inputs"].as_array().unwrap()).find(|i| i["input"] == "0xffa562").expect("speed");
    assert_eq!(speed["breakpoints"][1], json!([1, 3072]));
    assert_eq!(speed["breakpoints"][10], json!([10, 12288]));
    // Row 2, half way between columns 3 and 4: the firmware's interpolation.
    let v = &l["values"][2];
    let mid = (v[3].as_i64().unwrap() + v[4].as_i64().unwrap()) as f64 / 2.0;
    let r = call(
        "evaluate_lookup",
        json!({ "image": path, "call": "0x39fd4", "inputs": [
        { "address": "0xff984e", "size": 1, "value": 1 },
        { "address": "0xffaeda", "value": 0x380 },
        { "address": "0xffaedc", "value": 0x200 },
    ] }),
    );
    assert_eq!((r["row"].as_f64(), r["column"].as_f64()), (Some(2.0), Some(3.5)));
    assert!((r["value"].as_i64().unwrap() as f64 - mid).abs() <= 1.0, "{r} vs {mid}");
}

#[test]
fn an_sh2_lookup_from_its_breakpoint_arrays() {
    let Some(path) = patina_re::rig::find_image(&patina_defs::Library::load_default().unwrap(), "9GC4B") else {
        eprintln!("no image of software 9GC4B in a project's images/: skipped");
        return;
    };
    let found = call("find_tables", json!({ "image": path }));
    let t = found["tables"].as_array().unwrap().iter().find(|t| t["axes"].as_array().unwrap().len() == 2).expect("a 2-D table");
    let at = t["looked_up_at"][0].as_str().unwrap();
    let l = call("decode_lookup", json!({ "image": path, "call": at }));
    assert_eq!((l["cpu"].as_str(), l["table"].as_str()), (Some("sh2"), t["data"].as_str()));
    let dims = (t["axes"][0]["values"].as_array().unwrap().len(), t["axes"][1]["values"].as_array().unwrap().len());
    assert_eq!((l["rows"].as_u64().unwrap() as usize, l["columns"].as_u64().unwrap() as usize), dims);
    assert_eq!(l["values"].as_array().unwrap().len(), dims.0);
    assert_eq!(l["axes"][0]["breakpoints"], t["axes"][0]["values"]);
    assert!(!l["arguments"].as_array().unwrap().is_empty());
}
