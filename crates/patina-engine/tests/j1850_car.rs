//! Over MCP to a J1850 vehicle: the GM P59 image (a stock P59 bin in a project's `images/`:
//! the 2004 LQ4, OS 12587603) running in the virtual car, its data link served on
//! a `vpw:` wire as the bench serves it, and `connect_vehicle` reaching it there.

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use patina_defs::Library;
use patina_engine::{Connection, Engine, mcp};
use patina_re::plant::engine::Controls;
use patina_transport::{J1850Channel, J1850Config, J1850Variant, vpw::VpwServer};
use patina_virtual::{Car, CarSpec};
use serde_json::{Value, json};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn tool(e: &Engine, c: &mut Connection, name: &str, args: Value) -> Value {
    let msg = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": name, "arguments": args } });
    let r = mcp::handle(e, c, &msg).unwrap();
    let res = &r["result"];
    assert!(!res["isError"].as_bool().unwrap(), "{name}: {}", res["content"][0]["text"]);
    res["structuredContent"].clone()
}

#[test]
fn connect_vehicle_reads_rpm_and_coolant_from_the_lq4_over_j1850() {
    let Some(path) = patina_re::rig::find_image(&patina_defs::Library::load_default().unwrap(), "12587603") else {
        eprintln!("no image of software 12587603 in a project's images/: skipped");
        return;
    };
    let lib = Library::load(repo().join("defs")).unwrap();
    let image = std::fs::read(path).unwrap();
    let rig = patina_re::rig::for_image(&lib, &image).unwrap();
    let car = Arc::new(Car::start(CarSpec {
        image,
        rig,
        state_dir: None,
        auto_start: true,
        controls: Controls { coolant_c: 88.0, intake_c: 30.0, ..Controls::default() },
        vehicle: None,
        buses: Vec::new(),
    }));
    // The wire, as the bench serves it: the car's J1850 frames both ways.
    let config = J1850Config { variant: J1850Variant::Vpw, high_speed: false, listen_only: false };
    let mut server = VpwServer::serve("127.0.0.1:0", config).unwrap();
    let port = server.local_addr().port();
    let stop = Arc::new(AtomicBool::new(false));
    let carry = {
        let (car, stop) = (car.clone(), stop.clone());
        thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                if let Ok(Some(f)) = server.recv(Duration::from_millis(1)) {
                    car.to_ecm_j1850(f);
                }
                while let Some(f) = car.from_ecm_j1850(Duration::ZERO) {
                    let _ = server.send(&f);
                }
            }
        })
    };
    // Let it start and idle.
    let end = Instant::now() + Duration::from_secs(20);
    while car.snapshot().rpm < 600.0 || car.snapshot().ms < 4000.0 {
        assert!(Instant::now() < end, "{:?}", car.snapshot().events);
        thread::sleep(Duration::from_millis(100));
    }

    let e = Engine::new(lib, patina_vendor::behaviors(&[&patina_nissan::Nissan]), None).unwrap();
    let mut c = Connection::default();
    let init = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "claude-code" } } });
    mcp::handle(&e, &mut c, &init).unwrap();
    let conn = tool(&e, &mut c, "connect_vehicle", json!({ "channel": format!("vpw:127.0.0.1:{port}?mode=normal") }));
    assert_eq!(conn["connection"]["addressing"], "J1850 VPW", "{conn}");
    let modules = tool(&e, &mut c, "list_modules", json!({}));
    assert_eq!(modules["modules"][0]["id"], "J1850-10", "{modules}");
    let r = tool(&e, &mut c, "read_pids", json!({ "pids": ["0x0C", "0x05"], "module": "J1850-10" }));
    eprintln!("{r}");
    let value = |pid: &str| {
        r["readings"].as_array().unwrap().iter().find(|x| x["pid"] == pid).and_then(|x| x["value"].as_f64()).unwrap_or_else(|| panic!("PID {pid}: {r}"))
    };
    let (rpm, coolant) = (value("0C"), value("05"));
    let turning = car.snapshot().rpm;
    assert!((rpm - turning).abs() < 120.0, "PCM says {rpm} rpm, the engine turns {turning}");
    assert!((coolant - 88.0).abs() < 4.0, "PCM says coolant {coolant} °C, the engine is at 88");
    // Six PIDs in one read, again and again, as the scan tab polls: every one answers, also
    // when a request follows the PCM's own frame on the bus.
    for round in 0..12 {
        let r = tool(&e, &mut c, "read_pids", json!({ "pids": ["0x0C", "0x05", "0x10", "0x0B", "0x0E", "0x11"] }));
        let missing: Vec<&Value> = r["readings"].as_array().unwrap().iter().filter(|x| x["value"].is_null()).collect();
        assert!(missing.is_empty(), "round {round}: {missing:?}");
        thread::sleep(Duration::from_millis(37 * (round % 4)));
    }
    // Nothing stored: the PCM keeps quiet to mode 03, which is "no codes".
    let codes = tool(&e, &mut c, "read_trouble_codes", json!({ "kinds": ["stored"] }));
    assert_eq!(codes["stored"], json!([]), "{codes}");
    // Mode 09 in several frames, the PCM's broadcasts among them: the VIN whole, the
    // calibration IDs (32 frames, 0.6 s or more) all there.
    let info = tool(&e, &mut c, "read_vehicle_info", json!({}));
    assert_eq!(info["vin"].as_str().map(str::len), Some(17), "VIN read short");
    let cals = info["calibration_ids"].as_array().map_or(0, Vec::len);
    assert!(cals >= 8, "{cals} calibration ids");
    tool(&e, &mut c, "disconnect_vehicle", json!({}));
    stop.store(true, Ordering::Relaxed);
    carry.join().unwrap();
}
