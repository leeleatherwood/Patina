//! Simulation sessions over MCP (`sim_*` tools): a tiny SH-2 program on the bare chip (the
//! board runner); with a stock GM P59 image (12587603) in a project, a CPU32 controller
//! cranking, idling, answering OBD-II over J1850 and saving its state; with
//! a 9GC4B image, an SH7058 controller in its vehicle on both runners.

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

/// Call a tool; (is_error, structured result or error text).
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

const COUNTER: u32 = 0xffff_8000;

/// An SH-2 image: reset at 0x100, a loop adding 1 to the long word at COUNTER (one count
/// every 4 instructions: add, store, branch, its delay slot).
fn counter_image() -> PathBuf {
    let mut img = vec![0xffu8; 0x200];
    img[0..4].copy_from_slice(&0x100u32.to_be_bytes()); // reset PC
    img[4..8].copy_from_slice(&0xffff_c000u32.to_be_bytes()); // reset SP
    let code: [u16; 6] = [
        0xd102, // mov.l @(2,pc),r1   r1 = COUNTER (literal at 0x10c)
        0xe000, // mov #0,r0
        0x7001, // 0x104: add #1,r0
        0x2102, // mov.l r0,@r1
        0xaffc, // bra 0x104
        0x0009, // nop
    ];
    for (i, w) in code.iter().enumerate() {
        img[0x100 + 2 * i..0x102 + 2 * i].copy_from_slice(&w.to_be_bytes());
    }
    img[0x10c..0x110].copy_from_slice(&COUNTER.to_be_bytes());
    let dir = std::env::temp_dir().join(format!("patina-sim-session-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("counter.bin");
    std::fs::write(&p, img).unwrap();
    p
}

fn counter(e: &Engine, c: &mut Connection, id: &str) -> f64 {
    let r = tool(e, c, "sim_read", json!({ "session": id, "values": [{ "address": format!("{COUNTER:#x}"), "size": 4 }] }));
    r["values"][0]["value"].as_f64().unwrap()
}

#[test]
/// Every sim tool changes only the simulation (read-only to the world), but sim_save_state,
/// which writes the state folder (draft tier).
fn the_sim_tools_are_analysis_and_read_only_but_the_state_save() {
    let e = engine();
    let mut c = ai(&e);
    let list = mcp::handle(&e, &mut c, &json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" })).unwrap();
    let tools = list["result"]["tools"].as_array().unwrap();
    for n in ["sim_open", "sim_run", "sim_probe", "sim_checkpoint", "sim_restore", "sim_read", "sim_obd", "sim_send", "sim_save_state", "sim_list", "sim_close"]
    {
        let t = tools.iter().find(|t| t["name"] == n).unwrap_or_else(|| panic!("{n} listed"));
        assert_eq!(t["annotations"]["readOnlyHint"], n != "sim_save_state", "{n}");
        assert_eq!(t["annotations"]["destructiveHint"], false, "{n}");
    }
    let mut names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    let n = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), n, "every tool name once");
}

#[test]
fn a_board_session_runs_on_demand_watches_holds_and_restores_exactly() {
    let e = engine();
    let mut c = ai(&e);
    let path = counter_image();
    let r = tool(&e, &mut c, "sim_open", json!({ "image": path, "controller": "bare", "state": "none" }));
    let id = r["session"].as_str().unwrap().to_string();
    assert_eq!(r["runner"], "board");
    assert_eq!(r["status"]["power"], "on");
    assert_eq!(r["status"]["ms"], 0.0);

    // Time moves only when asked: 2 ms at 40 MHz, a count every 4 cycles.
    let r = tool(&e, &mut c, "sim_run", json!({ "session": id, "duration_ms": 2, "every_ms": 1 }));
    assert_eq!(r["ran_ms"], 2.0);
    assert_eq!(r["ended"], "ran the time asked");
    assert_eq!(r["lines"].as_array().unwrap().len(), 1, "lines are at least 10 ms apart");
    let n = counter(&e, &mut c, &id);
    assert!((19_990.0..=20_000.0).contains(&n), "{n}");
    assert_eq!(counter(&e, &mut c, &id), n, "reading does not run it");

    // Until: stops at the first millisecond the condition holds.
    let r = tool(
        &e,
        &mut c,
        "sim_run",
        json!({ "session": id, "duration_ms": 100, "until": { "address": format!("{COUNTER:#x}"), "size": 4, "op": "ge", "value": 50_000 } }),
    );
    assert_eq!(r["ended"], "until held");
    assert_eq!(r["ran_ms"], 3.0, "{r}");
    assert!(r["until_value"].as_f64().unwrap() >= 50_000.0);

    // Probes: a value on every line, and the writes with the instruction that made them.
    tool(
        &e,
        &mut c,
        "sim_probe",
        json!({ "session": id, "watch": [{ "address": format!("{COUNTER:#x}"), "size": 4, "scale": 0.5, "name": "half" }], "writes": [{ "address": format!("{COUNTER:#x}"), "size": 4 }] }),
    );
    let r = tool(&e, &mut c, "sim_run", json!({ "session": id, "duration_ms": 1, "every_ms": 1 }));
    let w = &r["lines"][0]["watch"][0];
    let raw = u32::from_str_radix(w["raw"].as_str().unwrap().trim_start_matches("0x"), 16).unwrap();
    assert_eq!((w["value"].as_f64().unwrap(), w["name"].clone()), (f64::from(raw) * 0.5, json!("half")), "{r}");
    let r = tool(&e, &mut c, "sim_read", json!({ "session": id }));
    let w = r["watched"].as_array().unwrap();
    assert!(!w.is_empty());
    assert!(w.iter().all(|x| x["pc"] == "0x106" && x["address"] == "0xffff8000" && x["access"] == "write"), "{}", w[0]);
    assert!(r["watched_dropped"].as_u64().unwrap() > 0, "only the last writes are kept");
    tool(&e, &mut c, "sim_probe", json!({ "session": id, "clear": true }));
    let (err, msg) = call(&e, &mut c, "sim_probe", json!({ "session": id, "stops": ["0x106"] }));
    assert!(err && msg.as_str().unwrap().contains("vehicle session"), "{msg}");

    // A checkpoint, a run, back to the checkpoint, the same run: the same state.
    let cp = tool(&e, &mut c, "sim_checkpoint", json!({ "session": id, "checkpoint": "warm" }));
    let at = cp["ms"].as_f64().unwrap();
    tool(&e, &mut c, "sim_run", json!({ "session": id, "duration_ms": 5 }));
    let after = counter(&e, &mut c, &id);
    // A hold forces bit 0 of the counter's low byte: every value read is odd.
    tool(&e, &mut c, "sim_run", json!({ "session": id, "duration_ms": 0, "set": { "hold": [{ "address": "0xffff8003", "mask": "0x01", "value": "0x01" }] } }));
    tool(&e, &mut c, "sim_run", json!({ "session": id, "duration_ms": 1 }));
    assert_eq!(counter(&e, &mut c, &id) as u64 % 2, 1);
    let r = tool(&e, &mut c, "sim_restore", json!({ "session": id, "checkpoint": "warm" }));
    assert_eq!(r["status"]["ms"].as_f64().unwrap(), at);
    assert!(r["status"]["holds"].as_array().unwrap().is_empty(), "the hold came after the checkpoint");
    tool(&e, &mut c, "sim_run", json!({ "session": id, "duration_ms": 5 }));
    assert_eq!(counter(&e, &mut c, &id), after);

    // Refusals change nothing.
    let (err, msg) = call(&e, &mut c, "sim_run", json!({ "session": id, "duration_ms": 0, "set": { "pedal": 0.5, "analog": [{ "channel": 3 }] } }));
    assert!(err && msg.as_str().unwrap().contains("analog channel 3"), "{msg}");
    let r = tool(&e, &mut c, "sim_read", json!({ "session": id }));
    assert_eq!(r["status"]["controls"]["pedal"], 0.0);
    let (err, _) = call(&e, &mut c, "sim_run", json!({ "session": "nope", "duration_ms": 1 }));
    assert!(err);
    let (err, msg) = call(&e, &mut c, "sim_obd", json!({ "session": id, "request": "01 00" }));
    assert!(err && msg.as_str().unwrap().contains("diagnostic link"), "{msg}");

    let list = tool(&e, &mut c, "sim_list", json!({}));
    let mine: Vec<&Value> = list["sessions"].as_array().unwrap().iter().filter(|s| s["session"] == id.as_str()).collect();
    assert_eq!(mine[0]["checkpoints"][0]["name"], "warm");
    tool(&e, &mut c, "sim_close", json!({ "session": id }));
    let list = tool(&e, &mut c, "sim_list", json!({}));
    assert!(!list["sessions"].as_array().unwrap().iter().any(|s| s["session"] == id.as_str()));
}

#[test]
fn a_cpu32_controller_cranks_idles_answers_obd_and_restores() {
    let Some(path) = patina_re::rig::find_image(&patina_defs::Library::load_default().unwrap(), "12587603") else {
        eprintln!("no image of software 12587603 in a project's images/: skipped");
        return;
    };
    let e = engine();
    let mut c = ai(&e);
    let r = tool(&e, &mut c, "sim_open", json!({ "image": path, "state": "none" }));
    let id = r["session"].as_str().unwrap().to_string();
    assert_eq!((r["runner"].clone(), r["cpu"].clone()), (json!("board"), json!("mc68336")));
    let r = tool(
        &e,
        &mut c,
        "sim_run",
        json!({ "session": id, "duration_ms": 5000, "set": { "coolant_c": 88, "intake_c": 30, "start": true }, "until": { "name": "rpm", "op": "gt", "value": 600 } }),
    );
    assert_eq!(r["ended"], "until held", "{r}");
    eprintln!("caught after {} ms, {}x real time", r["ran_ms"], r["times_real_time"]);
    tool(&e, &mut c, "sim_run", json!({ "session": id, "duration_ms": 3000 }));
    let r = tool(&e, &mut c, "sim_read", json!({ "session": id, "cylinders": true }));
    let rpm = r["status"]["engine"]["rpm"].as_f64().unwrap();
    assert!((450.0..1300.0).contains(&rpm), "idles: {rpm} rpm");
    assert!(!r["firings"].as_array().unwrap().is_empty());
    tool(&e, &mut c, "sim_checkpoint", json!({ "session": id, "checkpoint": "idle" }));
    let r = tool(&e, &mut c, "sim_run", json!({ "session": id, "duration_ms": 1000, "set": { "pedal": 0.3 } }));
    assert!(r["status"]["engine"]["rpm"].as_f64().unwrap() > rpm + 200.0, "revs on the pedal: {r}");
    let r = tool(&e, &mut c, "sim_restore", json!({ "session": id, "checkpoint": "idle" }));
    eprintln!("idle {rpm} rpm; restore replayed {} inputs in {} s", r["replayed_inputs"], r["replay_s"]);
    assert_eq!(r["status"]["engine"]["rpm"].as_f64().unwrap(), rpm, "back at the same idle");
    assert_eq!(r["status"]["controls"]["pedal"], 0.0);

    // A scan tool on its J1850: engine speed (01 0C, rpm × 4) from its own code.
    let r = tool(&e, &mut c, "sim_obd", json!({ "session": id, "request": "01 0c" }));
    eprintln!("obd: {}", r["answers"]);
    let a = r["answers"].as_array().unwrap().iter().find(|a| a["data"].as_str().unwrap().starts_with("41 0C")).expect("an answer to 01 0C");
    assert_eq!(a["from"], "J1850-10");
    let d = bytes(a["data"].as_str().unwrap());
    let reported = f64::from(u16::from_be_bytes([d[2], d[3]])) / 4.0;
    assert!((reported - rpm).abs() < 200.0, "reports {reported}, idles near {rpm}");

    // Key off: the after-run until it powers down, its state saved.
    let dir = std::env::temp_dir().join(format!("patina-sim-p59-state-{}", std::process::id()));
    let r = tool(&e, &mut c, "sim_save_state", json!({ "session": id, "state": dir.display().to_string() }));
    eprintln!("saved: {}", r["note"]);
    assert!(r["powered_down_ms"].is_number(), "{r}");
    assert!(dir.join("ram.bin").exists() || std::fs::read_dir(&dir).is_ok_and(|d| d.count() > 0));
    tool(&e, &mut c, "sim_close", json!({ "session": id }));
}

fn bytes(h: &str) -> Vec<u8> {
    h.split_whitespace().map(|b| u8::from_str_radix(b, 16).unwrap()).collect()
}

#[test]
fn an_sh7058_controller_runs_in_its_vehicle_on_either_runner() {
    let Some(path) = patina_re::rig::find_image(&patina_defs::Library::load_default().unwrap(), "9GC4B") else {
        eprintln!("no image of software 9GC4B in a project's images/: skipped");
        return;
    };
    let e = engine();
    let mut c = ai(&e);
    // Identified by its signature: the vehicle session, until checked at each line.
    let r = tool(&e, &mut c, "sim_open", json!({ "image": path, "vehicle": "nissan-armada-2011", "state": "none" }));
    let car = r["session"].as_str().unwrap().to_string();
    assert_eq!(r["runner"], "vehicle");
    let r = tool(&e, &mut c, "sim_run", json!({ "session": car, "duration_ms": 5000, "every_ms": 100, "until": { "name": "rpm", "op": "gt", "value": 500 } }));
    eprintln!("vehicle session: {} at {} ms", r["ended"], r["ms"]);
    assert!(r["ended"].as_str().unwrap().starts_with("until held"), "{r}");
    let (err, msg) = call(&e, &mut c, "sim_run", json!({ "session": car, "duration_ms": 0, "set": { "key": false } }));
    assert!(err && msg.as_str().unwrap().contains("board runner"), "{msg}");
    tool(&e, &mut c, "sim_close", json!({ "session": car }));

    // Key on, engine stopped; then started from sim_run as after a stall: the starter turns
    // until the engine runs on its own, lets go, and it idles.
    let car = tool(&e, &mut c, "sim_open", json!({ "image": path, "state": "none", "start": false }))["session"].as_str().unwrap().to_string();
    let r = tool(&e, &mut c, "sim_run", json!({ "session": car, "duration_ms": 1000, "every_ms": 500 }));
    assert!(r["lines"].as_array().unwrap().iter().all(|l| l["rpm"].as_f64().unwrap() < 1.0 && l["cranking"] == false), "{r}");
    let r = tool(&e, &mut c, "sim_run", json!({ "session": car, "duration_ms": 6000, "every_ms": 100, "set": { "start": true } }));
    let lines = r["lines"].as_array().unwrap();
    let caught = lines.iter().position(|l| l["cranking"] == false).expect("the starter lets go");
    assert!(caught > 0 && lines[caught]["rpm"].as_f64().unwrap() > 500.0, "{r}");
    let last = lines.last().unwrap()["rpm"].as_f64().unwrap();
    eprintln!("restart: starter off after {} ms; {last:.0} rpm at the end", 100 * caught);
    assert!(last > 400.0 && lines[caught..].iter().all(|l| l["cranking"] == false), "{r}");
    tool(&e, &mut c, "sim_close", json!({ "session": car }));

    // Its controller named: the board runner, with key cycles.
    let r =
        tool(&e, &mut c, "sim_open", json!({ "image": path, "controller": "nissan-ecm-vk56de-armada-2011", "vehicle": "nissan-armada-2011", "state": "none" }));
    let id = r["session"].as_str().unwrap().to_string();
    assert_eq!((r["runner"].clone(), r["cpu"].clone()), (json!("board"), json!("sh7058")));
    assert!(r["vehicle"].is_string(), "{r}");
    let r = tool(
        &e,
        &mut c,
        "sim_run",
        json!({ "session": id, "duration_ms": 5000, "set": { "coolant_c": 88, "intake_c": 30, "start": true }, "until": { "name": "rpm", "op": "gt", "value": 500 } }),
    );
    eprintln!("{} after {} ms, {}x real time", r["ended"], r["ran_ms"], r["times_real_time"]);
    assert_eq!(r["ended"], "until held", "{r}");
    tool(&e, &mut c, "sim_run", json!({ "session": id, "duration_ms": 2000 }));
    let r = tool(&e, &mut c, "sim_read", json!({ "session": id, "can": true, "pins": true }));
    let rpm = r["status"]["engine"]["rpm"].as_f64().unwrap();
    eprintln!("{rpm} rpm; {} ids sent; buses {}", r["can_sent"].as_array().unwrap().len(), r["buses"].as_array().unwrap().len());
    assert!(rpm > 400.0, "runs: {rpm} rpm");
    assert!(!r["can_sent"].as_array().unwrap().is_empty());
    assert!(!r["buses"].as_array().unwrap().is_empty());
    assert!(!r["pins"].as_array().unwrap().is_empty());
    // Key off: the after-run, then the board powers itself down; key on boots again.
    let r = tool(&e, &mut c, "sim_run", json!({ "session": id, "duration_ms": 60000, "every_ms": 10000, "set": { "key": false } }));
    eprintln!("after-run: {} after {} ms; {}", r["ended"], r["ran_ms"], r["status"]["events"]);
    assert_eq!(r["status"]["power"], "off", "{r}");
    let r = tool(&e, &mut c, "sim_run", json!({ "session": id, "duration_ms": 0, "set": { "key": true } }));
    assert_eq!((r["status"]["power"].clone(), r["status"]["boots"].clone()), (json!("on"), json!(2)));
    tool(&e, &mut c, "sim_close", json!({ "session": id }));
}

/// A controller's state carries from one session to the next, as from one drive to the
/// next: what sim_save_state keeps, the next sim_open loads; fresh and "none" start over.
#[test]
fn a_saved_state_is_the_next_sessions_start() {
    // An invented image that counts its starts in a RAM word, then spins.
    let mut img = vec![0u8; 0x4000];
    img[0..4].copy_from_slice(&0x1000u32.to_be_bytes());
    img[4..8].copy_from_slice(&0xffff_7000u32.to_be_bytes());
    // mov.l @(0x100c),r1; mov.l @r1,r0; add #1,r0; mov.l r0,@r1; bra .; nop; .long 0xffff8000
    img[0x1000..0x1010].copy_from_slice(&[0xd1, 0x02, 0x60, 0x12, 0x70, 0x01, 0x21, 0x02, 0xaf, 0xfe, 0x00, 0x09, 0xff, 0xff, 0x80, 0x00]);
    let dir = std::env::temp_dir().join(format!("patina-sim-state-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("count.bin");
    std::fs::write(&path, &img).unwrap();
    let state = dir.join("ecu");
    let e = engine();
    let mut c = ai(&e);
    let mut drive = |state: &str, fresh: Option<&str>, save: bool| -> String {
        let mut open = json!({ "image": path.to_string_lossy(), "controller": "bare", "state": state });
        if let Some(f) = fresh {
            open["fresh"] = json!(f);
        }
        let id = tool(&e, &mut c, "sim_open", open)["session"].as_str().unwrap().to_string();
        tool(&e, &mut c, "sim_run", json!({ "session": id, "duration_ms": 1 }));
        let r = tool(&e, &mut c, "sim_read", json!({ "session": id, "values": [{ "address": "0xffff8000", "size": 4 }] }));
        if save {
            tool(&e, &mut c, "sim_save_state", json!({ "session": id, "state": state }));
        }
        tool(&e, &mut c, "sim_close", json!({ "session": id }));
        r["values"][0]["raw"].as_str().unwrap_or_default().to_string()
    };
    let s = state.to_string_lossy().to_string();
    assert_eq!(drive(&s, None, true), "0x1");
    assert!(state.join("ram.bin").is_file());
    assert_eq!(drive(&s, None, true), "0x2", "the next drive starts from the RAM the last one left");
    assert_eq!(drive(&s, Some("battery"), false), "0x1", "a battery disconnect loses it");
    assert_eq!(drive("none", None, false), "0x1", "without a state nothing is kept");

    // Who reads and who writes the counter, in time order: the read at 0x1002, the write at
    // 0x1006.
    let id = tool(&e, &mut c, "sim_open", json!({ "image": path.to_string_lossy(), "controller": "bare", "state": "none" }))["session"]
        .as_str()
        .unwrap()
        .to_string();
    let p = tool(&e, &mut c, "sim_probe", json!({ "session": id, "writes": [{ "address": "0xffff8000", "size": 4 }], "reads": ["0xffff8000"] }));
    assert_eq!(p["reads"], json!([{ "address": "0xffff8000", "size": 1 }]), "{p}");
    tool(&e, &mut c, "sim_run", json!({ "session": id, "duration_ms": 1 }));
    let w = tool(&e, &mut c, "sim_read", json!({ "session": id }))["watched"].clone();
    let seen: Vec<(String, String)> = w.as_array().unwrap().iter().map(|x| (x["access"].as_str().unwrap().into(), x["pc"].as_str().unwrap().into())).collect();
    assert_eq!(seen, [("read".to_string(), "0x1002".to_string()), ("write".to_string(), "0x1006".to_string())], "{w}");
    tool(&e, &mut c, "sim_close", json!({ "session": id }));
    std::fs::remove_dir_all(&dir).ok();
}

/// What run_scenario did, as a session: a CPU32 board started, idled and driven off, the
/// controller's air estimate (scaled, named) on each line beside the engine's own, a chip
/// register read, the burns of each interval.
#[test]
fn a_cpu32_board_shows_its_estimates_beside_the_engines_truth() {
    let Some(path) = patina_re::rig::find_image(&patina_defs::Library::load_default().unwrap(), "12587603") else {
        eprintln!("no image of software 12587603 in a project's images/: skipped");
        return;
    };
    let e = engine();
    let mut c = ai(&e);
    let id = tool(&e, &mut c, "sim_open", json!({ "image": path, "state": "none" }))["session"].as_str().unwrap().to_string();
    tool(
        &e,
        &mut c,
        "sim_probe",
        json!({
            "session": id,
            "watch": [{ "name": "air", "address": "0xFFA0E6", "size": 2, "scale": 0.25, "unit": "mg" }, { "name": "eoi", "address": "0xFFE01E", "size": 2 }],
            "engine": ["rpm", "air_mg"],
            "burns": "summary",
        }),
    );
    let r = tool(&e, &mut c, "sim_run", json!({ "session": id, "duration_ms": 2000, "every_ms": 500 }));
    assert!(r["lines"][3]["engine"]["rpm"].as_f64().unwrap() < 1.0, "not started yet: {r}");
    let r = tool(&e, &mut c, "sim_run", json!({ "session": id, "duration_ms": 4000, "every_ms": 500, "set": { "start": true } }));
    let idle = &r["lines"][7];
    let rpm = idle["engine"]["rpm"].as_f64().unwrap();
    assert!((550.0..1000.0).contains(&rpm), "{idle}");
    let air = idle["watch"].as_array().unwrap().iter().find(|w| w["name"] == "air").unwrap();
    let (est, truth) = (air["value"].as_f64().unwrap(), idle["engine"]["air_mg"].as_f64().unwrap());
    assert!((est / truth - 1.0).abs() < 0.15, "air {est} mg, truth {truth} mg");
    assert_eq!(air["unit"], "mg");
    assert_eq!(idle["watch"][1]["value"], json!(5.0));
    assert!(r["lines"].as_array().unwrap().iter().skip(2).all(|l| l["burns"]["count"].as_u64().unwrap() > 0), "{r}");
    tool(&e, &mut c, "sim_run", json!({ "session": id, "duration_ms": 1000, "set": { "selector": "D", "brake": 0.0 } }));
    let r = tool(&e, &mut c, "sim_run", json!({ "session": id, "duration_ms": 2000, "every_ms": 1000, "set": { "pedal": 0.5 } }));
    let last = &r["lines"][1];
    assert_eq!(last["lever"], "D", "{last}");
    assert!(last["engine"]["rpm"].as_f64().unwrap() > 1200.0 && last["speed_kmh"].as_f64().unwrap() > 5.0, "{last}");
    tool(&e, &mut c, "sim_close", json!({ "session": id }));
}

/// An SH7058 controller in its vehicle starts and idles, every burn of each line shown.
#[test]
fn an_sh7058_vehicle_session_shows_every_burn() {
    let Some(path) = patina_re::rig::find_image(&patina_defs::Library::load_default().unwrap(), "9GC4B") else {
        eprintln!("no image of software 9GC4B in a project's images/: skipped");
        return;
    };
    let e = engine();
    let mut c = ai(&e);
    let id = tool(&e, &mut c, "sim_open", json!({ "image": path, "state": "none" }))["session"].as_str().unwrap().to_string();
    tool(&e, &mut c, "sim_probe", json!({ "session": id, "engine": ["rpm", "map_kpa"], "burns": "each" }));
    let r = tool(&e, &mut c, "sim_run", json!({ "session": id, "duration_ms": 6000, "every_ms": 500 }));
    let lines = r["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 12, "{r}");
    assert!(lines[11]["engine"]["rpm"].as_f64().unwrap() > 500.0, "{r}");
    let each: Vec<&Value> = lines.iter().flat_map(|l| l["burns"]["each"].as_array().unwrap()).collect();
    assert!(each.len() > 100 && each.iter().all(|b| b["cylinder"].as_u64().is_some_and(|c| (1..=8).contains(&c))), "{} burns", each.len());
    tool(&e, &mut c, "sim_close", json!({ "session": id }));
}
