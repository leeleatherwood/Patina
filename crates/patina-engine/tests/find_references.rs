//! `find_references` over MCP on an SH-2E image (software 9GC4B, a Nissan VK56DE ECM) and a CPU32
//! one (12587603, a GM P59), found in the projects' `images/`; each is skipped without it.

use std::path::PathBuf;

use patina_defs::Library;
use patina_engine::{Connection, Engine, mcp};
use serde_json::{Value, json};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn find_references(args: Value) -> Value {
    let lib = Library::load(repo().join("defs")).unwrap();
    let e = Engine::new(lib, patina_vendor::behaviors(&[&patina_nissan::Nissan]), None).unwrap();
    let mut c = Connection::default();
    let init = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "0" } } });
    mcp::handle(&e, &mut c, &init).unwrap();
    let msg = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "find_references", "arguments": args } });
    let r = mcp::handle(&e, &mut c, &msg).unwrap();
    let res = &r["result"];
    assert!(!res["isError"].as_bool().unwrap(), "{}", res["content"][0]["text"]);
    res["structuredContent"].clone()
}

fn at(refs: &Value, access: &str) -> Vec<String> {
    refs["references"].as_array().unwrap().iter().filter(|r| r["access"] == access).map(|r| r["at"].as_str().unwrap().to_string()).collect()
}

#[test]
fn a_cpu32_image_variable_its_writers_and_readers_and_a_routine_its_callers() {
    let Some(path) = patina_re::rig::find_image(&patina_defs::Library::load_default().unwrap(), "12587603") else {
        eprintln!("no image of software 12587603 in a project's images/: skipped");
        return;
    };
    // The cylinder air the injection is computed from: written by one routine, read by
    // several, every one reached by the walk.
    let r = find_references(json!({ "image": path, "address": "0xFFA0E6", "size": 2 }));
    assert_eq!(r["cpu"], "cpu32");
    assert!(at(&r, "write").contains(&"0x7a30a".to_string()), "{r}");
    assert!(at(&r, "read").len() >= 6);
    assert!(r["references"].as_array().unwrap().iter().all(|x| x["reached"] == true && x["routine"].is_string()));
    assert_eq!(r["references"][0]["before"].as_array().unwrap().len(), 2);
    // The 2-D lookup routine: its callers, each with its table in a0 and its columns in d2.
    let r = find_references(json!({ "image": path, "address": "0x26994", "limit": 500 }));
    let spark = r["references"].as_array().unwrap().iter().find(|x| x["at"] == "0x39fd4").expect("the high-octane spark lookup");
    assert_eq!(spark["access"], "call");
    let known: Vec<&str> = spark["known"].as_array().unwrap().iter().map(|k| k.as_str().unwrap()).collect();
    assert!(known.contains(&"a0=0x10890") && known.contains(&"d2=0x19"), "{known:?}");
    // The table itself: its address taken where it is passed.
    let r = find_references(json!({ "image": path, "address": "0x10890" }));
    assert_eq!(at(&r, "address"), ["0x39fce", "0x3c97a"]);
    // The injection-timing routine is reached (a task the scheduler is given) and calls the
    // routine writing the angle to the chip.
    let r = find_references(json!({ "image": path, "address": "0xFFE01E", "size": 2 }));
    assert_eq!(r["references"][0]["reached"], true, "{r}");
}

#[test]
fn an_sh2_image_ram_flag_and_its_readers() {
    let Some(path) = patina_re::rig::find_image(&patina_defs::Library::load_default().unwrap(), "9GC4B") else {
        eprintln!("no image of software 9GC4B in a project's images/: skipped");
        return;
    };
    let r = find_references(json!({ "image": path, "address": "0xFFFF47D4", "context": 1 }));
    assert_eq!(r["cpu"], "sh2");
    let reads = at(&r, "read");
    for a in ["0x2c92c", "0x2ca00", "0x2cabc"] {
        assert!(r["references"].as_array().unwrap().iter().any(|x| x["at"].as_str().unwrap().starts_with(&a[..a.len() - 1])), "{a} not in {reads:?}");
    }
    assert!(!at(&r, "write").is_empty(), "{r}");
    // Each read in the routines the definition names: a byte at 7 from a base in r6.
    let read = r["references"].as_array().unwrap().iter().find(|x| x["at"] == "0x2c92e").unwrap();
    assert_eq!((read["size"].as_u64(), read["via"].as_str(), read["routine"].is_string()), (Some(1), Some("r6 = 0xffff47cd"), true), "{read}");
}
