//! The discovery tools on CPU32 code: a small synthetic image (vector table, a caller passing
//! tables to a lookup routine, RAM variables read and written), and, with a stock GM P59
//! image (software 12587603) in a project's `images/`, the real thing.

use std::{path::PathBuf, sync::Arc};

use patina_defs::Library;
use patina_engine::{Connection, Engine, mcp};
use serde_json::{Value, json};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn engine() -> Arc<Engine> {
    let lib = Library::load(repo().join("defs")).unwrap();
    Engine::new(lib, patina_vendor::behaviors(&[&patina_nissan::Nissan]), None).unwrap()
}

fn ai(e: &Engine) -> Connection {
    let mut c = Connection::default();
    let msg = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "claude-code" } } });
    assert!(mcp::handle(e, &mut c, &msg).unwrap().get("result").is_some());
    c
}

fn call(e: &Engine, c: &mut Connection, name: &str, args: Value) -> (bool, Value) {
    let msg = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": name, "arguments": args } });
    let r = mcp::handle(e, c, &msg).unwrap();
    let res = &r["result"];
    let err = res["isError"].as_bool().unwrap();
    (err, if err { res["content"][0]["text"].clone() } else { res["structuredContent"].clone() })
}

fn tool(e: &Engine, c: &mut Connection, name: &str, args: Value) -> Value {
    let (err, v) = call(e, c, name, args);
    assert!(!err, "{name}: {v}");
    v
}

/// A CPU32 image: stack pointer 0xffce00 and reset PC 0x400; the reset code looks two tables
/// up through the routine at 0x500 (table in a0, input mem16[0xffa0ce] in d0, row length 25
/// in d2) and stores the results in RAM.
fn image() -> PathBuf {
    let mut img = vec![0u8; 0x2000];
    img[0..4].copy_from_slice(&0x00ff_ce00u32.to_be_bytes());
    img[4..8].copy_from_slice(&0x0000_0400u32.to_be_bytes());
    let put = |img: &mut Vec<u8>, at: usize, words: &[u16]| {
        for (i, w) in words.iter().enumerate() {
            img[at + 2 * i..at + 2 * i + 2].copy_from_slice(&w.to_be_bytes());
        }
    };
    put(
        &mut img,
        0x400,
        &[
            0x41f9, 0x0000, 0x1000, // lea $1000.l,a0
            0x3038, 0xa0ce, // move.w $a0ce.w,d0
            0x7419, // moveq #25,d2
            0x4eb9, 0x0000, 0x0500, // jsr $500.l
            0x31c0, 0xa0d0, // move.w d0,$a0d0.w
            0x41f9, 0x0000, 0x1100, // lea $1100.l,a0
            0x3038, 0xa0ce, // move.w $a0ce.w,d0
            0x7419, // moveq #25,d2
            0x4eb9, 0x0000, 0x0500, // jsr $500.l
            0x31c0, 0xa0d2, // move.w d0,$a0d2.w
            0x31f8, 0xa0ce, 0xa0d4, // move.w $a0ce.w,$a0d4.w
            0x60fe, // bra.s *
        ],
    );
    put(&mut img, 0x500, &[0x3010, 0x4e75]); // move.w (a0),d0 ; rts
    put(&mut img, 0x1000, &[0x1234, 0x1240, 0x1250]);
    put(&mut img, 0x1100, &[0x0100, 0x0200, 0x0300]);
    let dir = std::env::temp_dir().join(format!("patina-cpu32-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("cpu32.bin");
    std::fs::write(&p, img).unwrap();
    p
}

#[test]
fn the_code_tools_read_a_cpu32_image() {
    let e = engine();
    let mut c = ai(&e);
    let path = image();

    let r = tool(&e, &mut c, "inspect_image", json!({ "image": path }));
    assert_eq!(r["cpu"], "cpu32", "{r}");
    assert!(r["cpu_reason"].as_str().unwrap().contains("vector table"));

    let r = tool(&e, &mut c, "disassemble", json!({ "image": path, "address": "0x400", "count": 4 }));
    assert_eq!(r["cpu"], "cpu32");
    let lines = r["lines"].as_array().unwrap();
    assert!(lines[0].as_str().unwrap().contains("lea") && lines[3].as_str().unwrap().contains("jsr"), "{lines:?}");

    // Reads and writes; the calls to a routine with what each is given.
    let r = tool(&e, &mut c, "find_references", json!({ "image": path, "address": "0xffa0ce", "size": 2 }));
    let refs = r["references"].as_array().unwrap();
    assert_eq!(refs.iter().filter(|x| x["access"] == "read").count(), 3, "{refs:?}");
    assert!(refs.iter().all(|x| x["routine"] == "0x400"), "{refs:?}");
    let r = tool(&e, &mut c, "find_references", json!({ "image": path, "address": "0xffa0d4", "size": 2 }));
    assert!(r["references"].as_array().unwrap().iter().any(|x| x["access"] == "write"), "{r}");

    let r = tool(&e, &mut c, "find_references", json!({ "image": path, "address": "0x500" }));
    let calls: Vec<&Value> = r["references"].as_array().unwrap().iter().filter(|x| x["access"] == "call").collect();
    assert_eq!(calls.len(), 2, "{r}");
    let known = calls[0]["known"].as_array().unwrap();
    for want in ["a0", "0x1000", "d2", "0x19"] {
        assert!(known.iter().any(|a| a.as_str().unwrap_or_default().contains(want)), "{want} in {known:?}");
    }

    let r = tool(&e, &mut c, "find_tables", json!({ "image": path }));
    assert_eq!(r["lookup_routines"][0]["routine"], "0x500", "{r}");
    assert_eq!(r["lookup_routines"][0]["table_register"], "a0");
    let tables = r["tables"].as_array().unwrap();
    assert_eq!(tables.iter().map(|t| t["data"].as_str().unwrap()).collect::<Vec<_>>(), ["0x1000", "0x1100"]);
    assert_eq!(tables[0]["inputs"], json!(["d0=mem16[0xffa0ce]"]));
    assert_eq!(tables[0]["constant_arguments"], json!(["d2=0x19"]));

    let r = tool(&e, &mut c, "trace_variable", json!({ "image": path, "address": "0xffa0d4", "depth": 2 }));
    let vars = r["variables"].as_array().unwrap();
    assert_eq!(vars[0]["written"][0]["value"], "mem16[0xffa0ce]");
    assert_eq!(vars[1]["address"], "0xffa0ce", "depth follows the store's source");
    assert_eq!(vars[1]["read"].as_array().unwrap().len(), 3);

    let r = tool(&e, &mut c, "run_routine", json!({ "image": path, "start": "0x500", "registers": { "a0": "0x1000" } }));
    assert_eq!(r["stop"]["kind"], "returned", "{r}");
    assert_eq!(r["registers"]["d0"], "0x1234");

    // An explicit cpu wins; the tools that read SH-2 code only refuse.
    let r = tool(&e, &mut c, "disassemble", json!({ "image": path, "address": "0x400", "count": 1, "cpu": "sh2" }));
    assert_eq!(r["cpu"], "sh2");
    let (err, msg) = call(&e, &mut c, "compare_images", json!({ "image": path, "other_image": path }));
    assert!(err && msg.as_str().unwrap().contains("cpu32"), "{msg}");
}

#[test]
fn the_code_tools_read_the_p59() {
    let Some(path) = patina_re::rig::find_image(&patina_defs::Library::load_default().unwrap(), "12587603") else {
        eprintln!("no image of software 12587603 in a project's images/: skipped");
        return;
    };
    let e = engine();
    let mut c = ai(&e);
    let r = tool(&e, &mut c, "inspect_image", json!({ "image": path }));
    assert_eq!(r["cpu"], "cpu32");
    assert!(r["cpu_reason"].as_str().unwrap().contains("gm-pcm-p59"), "{}", r["cpu_reason"]);

    // The learned MAF / speed-density correction (KNOWLEDGE §2b): written and read.
    let r = tool(&e, &mut c, "find_references", json!({ "image": path, "address": "0xffa0ce", "size": 2 }));
    let refs = r["references"].as_array().unwrap();
    eprintln!("0xffa0ce: {} references; coverage {}", refs.len(), r["coverage"]);
    assert!(refs.iter().any(|x| x["at"] == "0x79dba" && x["access"] == "write"), "{refs:?}");
    assert!(refs.iter().filter(|x| x["access"] == "read").count() >= 4);

    // The high-octane spark table and the VE table through their lookup routines; the
    // cranking injection angle through a tblu.
    let r = tool(&e, &mut c, "find_tables", json!({ "image": path }));
    let tables = r["tables"].as_array().unwrap();
    eprintln!("{} tables, {} lookup routines", tables.len(), r["lookup_routines"].as_array().unwrap().len());
    let at = |a: &str| tables.iter().find(|t| t["data"] == a).unwrap_or_else(|| panic!("table {a}"));
    assert!(at("0x10890")["looked_up_by"].as_str().unwrap().contains("a0"));
    assert!(at("0x8442")["looked_up_by"].as_str().unwrap().contains("0x16d6"));
    assert_eq!(at("0xe27c")["element_bytes"], 2);
    assert!(tables.len() > 100);

    let r = tool(&e, &mut c, "find_references", json!({ "image": path, "address": "0x16d6", "limit": 500 }));
    let calls = r["references"].as_array().unwrap().iter().filter(|x| x["access"] == "call");
    assert!(calls.clone().any(|x| x["known"].as_array().unwrap().iter().any(|a| a.as_str().unwrap_or_default().contains("0x8442"))), "{r}");

    // Pages: a reference past the limit is reached with offset, each page saying where the
    // next starts.
    let both = tool(&e, &mut c, "find_references", json!({ "image": path, "address": "0x16d6", "limit": 2 }));
    let first = tool(&e, &mut c, "find_references", json!({ "image": path, "address": "0x16d6", "limit": 1 }));
    let second = tool(&e, &mut c, "find_references", json!({ "image": path, "address": "0x16d6", "limit": 1, "offset": 1 }));
    assert_eq!(both["references"][0], first["references"][0]);
    assert_eq!(both["references"][1], second["references"][0]);
    assert!(first["truncated"].as_str().unwrap().contains("offset 1"), "{first}");
    assert_eq!(second["offset"], 1);
}
