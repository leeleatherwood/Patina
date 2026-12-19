//! The scan tool's virtual vehicle on a controller whose diagnostic link is J1850 VPW: `sim:`
//! opens the GM P59 on its own link, and it answers as the scan tab asks.

use patina_defs::Library;
use patina_engine::{Engine, mcp, mcp::Connection};
use serde_json::{Value, json};

fn tool(e: &Engine, c: &mut Connection, name: &str, args: Value) -> Value {
    let req = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": name, "arguments": args } });
    let r = mcp::handle(e, c, &req).unwrap();
    let text = r["result"]["content"][0]["text"].as_str().unwrap_or_default();
    assert_ne!(r["result"]["isError"], true, "{name}: {text}");
    serde_json::from_str(text).unwrap_or_else(|_| panic!("{name}: {text}"))
}

#[test]
fn a_virtual_p59_answers_the_scan_tool_on_j1850() {
    let lib = Library::load_default().unwrap();
    let Some(path) = patina_re::rig::find_image(&lib, "12587603") else {
        eprintln!("no image of software 12587603 in a project's images/: skipped");
        return;
    };
    let e = Engine::new(lib, patina_vendor::behaviors(&[&patina_nissan::Nissan]), None).unwrap();
    for kind in patina_engine::host::adapters() {
        e.diagnostics().register_adapter(kind);
    }
    let mut c = Connection::default();
    let init = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "claude-code" } } });
    mcp::handle(&e, &mut c, &init).unwrap();
    let conn = tool(&e, &mut c, "connect_vehicle", json!({ "channel": format!("sim:{}?mode=normal", path.display()) }));
    assert_eq!(conn["connection"]["addressing"], "J1850 VPW", "{conn}");
    // As the scan tab asks, once: who it is, then what it reports.
    let info = tool(&e, &mut c, "read_vehicle_info", json!({}));
    assert_eq!(info["vin"].as_str().map(str::len), Some(17), "{info}");
    let pids = tool(&e, &mut c, "read_supported_pids", json!({}));
    let has = |pid: &str| pids["pids"].as_array().unwrap().iter().any(|p| p["pid"] == pid);
    for pid in ["0C", "05", "10", "0D"] {
        assert!(has(pid), "PID {pid} not supported: {pids}");
    }
    // The engine cranks and settles to idle.
    let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let r = tool(&e, &mut c, "read_pids", json!({ "pids": ["0x0C"] }));
        if r["readings"][0]["value"].as_f64().is_some_and(|v| (500.0..1000.0).contains(&v)) {
            break;
        }
        assert!(std::time::Instant::now() < end, "no idle: {r}");
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    // Air flow and engine speed: the operating point's air mass per cylinder follows from them.
    let r = tool(&e, &mut c, "read_pids", json!({ "pids": ["0x0C", "0x10"] }));
    let value = |pid: &str| r["readings"].as_array().unwrap().iter().find(|x| x["pid"] == pid).and_then(|x| x["value"].as_f64());
    let (rpm, maf) = (value("0C").expect("rpm"), value("10").expect("air flow"));
    let mg = maf * 1000.0 * 120.0 / (rpm * 8.0);
    eprintln!("idle: {rpm} rpm, {maf} g/s, {mg:.0} mg/cyl");
    assert!((100.0..400.0).contains(&mg), "{mg} mg a cylinder at idle");
    tool(&e, &mut c, "disconnect_vehicle", json!({}));
}
