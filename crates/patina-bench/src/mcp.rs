//! The bench's own MCP endpoint: the person at the bench, for an AI. The driver's seat
//! (`set_controls`), the simulator's inside view (`status`, `read_recording`), saving what the
//! car holds (`save_state`) and the technician checks (`run_checks`). Off unless `--mcp
//! PORT` turns it on; it listens on 127.0.0.1 only.
//!
//! Patina still reaches the car only over its diagnostic wire: this endpoint is not Patina's,
//! and what it shows (the inside view) is what a real car never shows. `run_checks` scans the
//! car as a technician would, over the same wire Patina uses.

use std::{
    collections::HashSet,
    io::Read,
    path::PathBuf,
    sync::{Arc, Mutex},
    thread,
};

use patina_obd::Obd;
use patina_sim::Range;
use patina_transport::{ChannelUri, NetworkFamily, Registry};
use patina_virtual::{
    Car,
    check::{self, Limits},
    recording_csv, snapshot_json,
    vehicle::Drive,
};
use serde_json::{Value, json};
use tiny_http::{Header, Method, Request, Response, Server};

/// The car on the bench now (the window swaps it when another image is opened).
#[derive(Clone)]
pub struct OnBench {
    pub car: Arc<Car>,
    pub image: PathBuf,
    /// The wire's URI as the bench serves it.
    pub wire: String,
    /// Where captures go by default: `captures/` in the state folder.
    pub captures: PathBuf,
}

pub type Shared = Arc<Mutex<Option<OnBench>>>;

const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const SESSION_HEADER: &str = "Mcp-Session-Id";

const INSTRUCTIONS: &str = "\
The Patina bench: a controller image running on its emulated board, turning a simulated engine \
(and transmission) in real time. You are the person at the bench: set_controls is the driver's \
seat (key, starter, pedal, selector, brake, load, conditions); status is the simulator's \
inside view (what the firmware drives and reads, named RAM), which a real car never shows; \
read_recording is its flight recorder (the last minutes, every 100 ms); record_log writes a drive \
to a log file for Patina's log playback and other tools. When something looks wrong, \
save_state before anything else: the car's memory is the evidence and is lost when the car \
is closed. run_checks drives the car through a technician's checks and scans it over its \
diagnostic wire, as Patina does; it takes over the controls for a minute or more and puts them \
back. Patina (its own MCP server) reaches the car only through that wire.";

/// Serve on 127.0.0.1:`port` on a thread of its own.
pub fn serve(port: u16, bench: Shared) -> Result<String, String> {
    let server = Server::http(("127.0.0.1", port)).map_err(|e| format!("bench MCP: cannot listen on 127.0.0.1:{port}: {e}"))?;
    let url = format!("http://127.0.0.1:{port}/mcp");
    let sessions: Arc<Mutex<HashSet<String>>> = Arc::default();
    thread::Builder::new()
        .name("patina-bench-mcp".into())
        .spawn(move || {
            for req in server.incoming_requests() {
                let (bench, sessions) = (bench.clone(), sessions.clone());
                thread::spawn(move || handle(&bench, &sessions, req));
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(url)
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("valid header")
}

fn get_header<'a>(req: &'a Request, name: &str) -> Option<&'a str> {
    req.headers().iter().find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name)).map(|h| h.value.as_str())
}

fn local(host: &str) -> bool {
    let h = host.trim();
    let name = if let Some(rest) = h.strip_prefix('[') {
        rest.split(']').next().map(|n| format!("[{n}]")).unwrap_or_default()
    } else {
        h.split(':').next().unwrap_or("").to_string()
    };
    matches!(name.to_ascii_lowercase().as_str(), "localhost" | "127.0.0.1" | "[::1]")
}

type Reply = Response<std::io::Cursor<Vec<u8>>>;

fn text(status: u16, msg: &str) -> Reply {
    Response::from_string(msg.to_string()).with_status_code(status).with_header(header("Content-Type", "text/plain; charset=utf-8"))
}

fn json_reply(v: &Value) -> Reply {
    Response::from_string(v.to_string()).with_header(header("Content-Type", "application/json"))
}

fn handle(bench: &Shared, sessions: &Mutex<HashSet<String>>, mut req: Request) {
    // DNS-rebinding protection: this computer only.
    let host_ok = get_header(&req, "Host").is_none_or(local);
    let origin_ok = get_header(&req, "Origin")
        .is_none_or(|o| o.strip_prefix("http://").or_else(|| o.strip_prefix("https://")).is_some_and(|r| local(r.split('/').next().unwrap_or(""))));
    if !host_ok || !origin_ok {
        let _ = req.respond(text(403, "the bench only accepts requests from this computer"));
        return;
    }
    let path = req.url().split('?').next().unwrap_or("").to_string();
    let reply = match (req.method().clone(), path.as_str()) {
        (Method::Post, "/mcp") => post(bench, sessions, &mut req),
        (Method::Delete, "/mcp") => {
            let id = get_header(&req, SESSION_HEADER).map(str::to_string);
            match id {
                Some(id) if sessions.lock().is_ok_and(|mut s| s.remove(&id)) => text(200, "closed"),
                _ => text(404, "unknown MCP session"),
            }
        }
        (Method::Get, "/mcp") => text(405, "this server does not open server-initiated streams"),
        (Method::Get, "/health") => json_reply(&json!({ "ok": true, "name": "patina-bench" })),
        _ => text(404, "not found"),
    };
    let _ = req.respond(reply);
}

fn post(bench: &Shared, sessions: &Mutex<HashSet<String>>, req: &mut Request) -> Reply {
    let mut body = Vec::new();
    if req.as_reader().take(1 << 20).read_to_end(&mut body).is_err() {
        return text(400, "could not read the request body");
    }
    let msg: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => return json_reply(&json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": format!("parse error: {e}") } })),
    };
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let session = get_header(req, SESSION_HEADER).map(str::to_string);
    let mut new_session = None;
    if method == "initialize" {
        let id = format!("{:x}{:x}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
        if let Ok(mut s) = sessions.lock() {
            s.insert(id.clone());
        }
        new_session = Some(id);
    } else if !session.as_ref().is_some_and(|s| sessions.lock().is_ok_and(|x| x.contains(s))) {
        return text(if session.is_some() { 404 } else { 400 }, "initialize first (Mcp-Session-Id)");
    }
    let Some(id) = msg.get("id").cloned() else {
        // A notification.
        return Response::from_string(String::new()).with_status_code(202);
    };
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str);
            let version = asked.filter(|v| VERSIONS.contains(v)).unwrap_or(VERSIONS[1]);
            Ok(json!({
                "protocolVersion": version,
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": "patina-bench", "title": "Patina Bench (virtual car)", "version": env!("CARGO_PKG_VERSION") },
                "instructions": INSTRUCTIONS,
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            match call(bench, name, &args) {
                Some(Ok(v)) => Ok(
                    json!({ "content": [{ "type": "text", "text": serde_json::to_string_pretty(&v).unwrap_or_default() }], "structuredContent": v, "isError": false }),
                ),
                Some(Err(e)) => Ok(json!({ "content": [{ "type": "text", "text": e }], "isError": true })),
                None => Err((-32602, format!("unknown tool: {name}"))),
            }
        }
        other => Err((-32601, format!("method not found: {other}"))),
    };
    let body = match result {
        Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
        Err((code, m)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": m } }),
    };
    let r = json_reply(&body);
    match new_session {
        Some(s) => r.with_header(header(SESSION_HEADER, &s)),
        None => r,
    }
}

fn tool(name: &str, title: &str, description: &str, read_only: bool, idempotent: bool, schema: Value) -> Value {
    json!({
        "name": name, "title": title, "description": description, "inputSchema": schema,
        "annotations": { "title": title, "readOnlyHint": read_only, "destructiveHint": false, "idempotentHint": idempotent, "openWorldHint": false },
    })
}

fn tools() -> Vec<Value> {
    let num = |d: &str| json!({ "type": "number", "description": d });
    vec![
        tool(
            "status",
            "Car status",
            "The simulator's inside view of the car on the bench: power, emulated time, real-time speed and headroom, rpm, throttle plate and the controller's throttle motor duty, the driver's controls, selector and brake, the transmission (gear, speed, converter, limp), the controller's named RAM values and recent events. detail adds per-cylinder firing, output pins, CAN traffic per id and the buses.",
            true,
            true,
            json!({ "type": "object", "properties": { "detail": { "type": "boolean", "description": "Add cylinders, pins, CAN traffic and buses (long)." } }, "additionalProperties": false }),
        ),
        tool(
            "set_controls",
            "Set the driver's controls",
            "The driver's seat. Every field is optional; the others stay as they are. Returns the controls as they now stand. The window's sliders follow.",
            false,
            false,
            json!({ "type": "object", "properties": {
                "key": { "type": "boolean", "description": "Key on (true), or off (false: the controller's after-run, then power-down)." },
                "start": { "type": "boolean", "description": "true: crank until the engine runs (up to 4 s)." },
                "starter": { "type": "boolean", "description": "Hold the starter (true) or let it go (false)." },
                "pedal": num("Accelerator pedal, 0-1."),
                "selector": { "type": "string", "description": "P, R, N or D, or another position the transmission has (a manual 3, 2, 1)." },
                "brake": num("Service brake, 0-1."),
                "grade": num("Road grade, rise over run (negative downhill)."),
                "load_nm": num("Torque the crank turns against (a dyno, accessories), N·m."),
                "steering_mpa": num("Power steering pressure, MPa."),
                "coolant_c": num("Coolant temperature, °C."),
                "intake_c": num("Intake air temperature, °C."),
                "fuel_c": num("Fuel temperature, °C."),
                "battery_rest_v": num("The battery's own voltage, engine stopped, V."),
                "battery_v": num("The charging voltage with the engine running, V."),
                "battery_a": num("Charging current, A."),
                "baro_kpa": num("Barometric pressure, kPa."),
                "connect": { "type": "object", "description": "Plug a module of the vehicle into its bus (on true) or pull it (false).", "properties": { "node": { "type": "string" }, "on": { "type": "boolean" } }, "required": ["node", "on"], "additionalProperties": false },
            }, "additionalProperties": false }),
        ),
        tool(
            "read_recording",
            "Read the flight recorder",
            "The car's last minutes, a line every 100 ms of emulated time (boot, time, power, rpm, plate, throttle duty, pedal, load, coolant, selector, brake, gear, road speed, and the controller's named RAM values), as CSV.",
            true,
            true,
            json!({ "type": "object", "properties": { "duration_ms": { "type": "number", "description": "How far back, emulated ms (default 30000, at most 300000)." }, "every_ms": { "type": "number", "description": "One line per this many ms (default 100)." } }, "additionalProperties": false }),
        ),
        tool(
            "record_log",
            "Record a log",
            "Start writing a log of the car to an MDF 4 file (.mf4), until stop: every frame on its buses, its values every 100 ms of emulated time (engine speed, throttle plate and motor duty, pedal, load, coolant, brake, gear, road speed) and the controller's named RAM values. Patina's log playback places the engine on tables from it; asammdf and python-can read it. Starting again finishes the log being written first.",
            false,
            false,
            json!({ "type": "object", "properties": { "file": { "type": "string", "description": "The .mf4 file to write (default captures/<image>-<time>.mf4 in the project's .patina folder)." }, "stop": { "type": "boolean", "description": "Finish the log being written instead of starting one." } }, "additionalProperties": false }),
        ),
        tool(
            "save_state",
            "Save the car's state",
            "Write what the car holds now to a folder: the controller's EEPROM and RAM as it keeps them (eeprom.bin, ram.bin: give the folder to the bench as --state to start a car from this moment), the CPU's registers, the inside view (snapshot.json), the flight recorder (recording.csv) and a summary. The car runs on; its own state folder is untouched. Use it first when something looks wrong.",
            false,
            false,
            json!({ "type": "object", "properties": { "state": { "type": "string", "description": "The folder to write (default captures/<image>-<time> in the project's .patina folder)." }, "note": { "type": "string", "description": "What was happening, for the summary." } }, "additionalProperties": false }),
        ),
        tool(
            "run_checks",
            "Run the technician checks",
            "Drive the car through a technician's checks and scan it over its diagnostic wire, as Patina would: start, idle, free_rev (neutral, full pedal), stall (drive, brake held, full pedal), pull (drive, full pedal from rest for 30 s), diagnostics (every PID alone and in bursts, a multi-PID request on CAN, codes, freeze frame, readiness, mode 09) and no_pending_codes. Each result gives what was measured, and the limit and its source when the controller definition gives one. Takes the controls for a minute or more of real time and puts them back.",
            false,
            false,
            json!({ "type": "object", "properties": { "checks": { "type": "array", "items": { "type": "string", "enum": check::CHECKS }, "description": "Which (default all)." } }, "additionalProperties": false }),
        ),
    ]
}

fn call(bench: &Shared, name: &str, args: &Value) -> Option<Result<Value, String>> {
    let on = bench.lock().ok().and_then(|b| b.clone());
    let Some(b) = on else {
        return Some(Err("no car on the bench: open an image first".into()));
    };
    Some(match name {
        "status" => {
            let mut v = snapshot_json(&b.car.snapshot(), args.get("detail").and_then(Value::as_bool).unwrap_or(false));
            v["image"] = json!(b.image.display().to_string());
            v["controller"] = json!(b.car.rig().controller_name);
            v["wire"] = json!(b.wire);
            Ok(v)
        }
        "set_controls" => set_controls(&b.car, args),
        "read_recording" => {
            let secs = args.get("duration_ms").and_then(Value::as_f64).unwrap_or(30_000.0).clamp(100.0, 300_000.0) / 1000.0;
            let every = args.get("every_ms").and_then(Value::as_f64).unwrap_or(100.0).max(100.0);
            // A record every 100 ms of emulated time: the last `secs` are the last secs x 10.
            let all = b.car.recording();
            let n = (secs * 10.0).round() as usize;
            let step = (every / 100.0).round().max(1.0) as usize;
            let picked: Vec<_> = all[all.len().saturating_sub(n)..].iter().step_by(step).cloned().collect();
            Ok(json!({ "lines": picked.len(), "csv": recording_csv(&b.car.ram_names(), &picked) }))
        }
        "save_state" => {
            let note = args.get("note").and_then(Value::as_str).unwrap_or("saved over the bench's MCP endpoint");
            let dir = match args.get("state").and_then(Value::as_str) {
                Some(f) => PathBuf::from(f),
                None => {
                    let stem = b.image.file_stem().map_or("car".into(), |s| s.to_string_lossy().into_owned());
                    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
                    b.captures.join(format!("{stem}-{secs}"))
                }
            };
            b.car.capture(&dir, note).map(|files| json!({ "state": dir.display().to_string(), "files": files.iter().map(|f| f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()).collect::<Vec<_>>() }))
        }
        "record_log" => {
            if args.get("stop").and_then(Value::as_bool).unwrap_or(false) {
                b.car.log_to(None).map(|()| json!({ "logging": false }))
            } else {
                let file = match args.get("file").and_then(Value::as_str) {
                    Some(f) => PathBuf::from(f),
                    None => {
                        let stem = b.image.file_stem().map_or("car".into(), |s| s.to_string_lossy().into_owned());
                        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
                        b.captures.join(format!("{stem}-{secs}.mf4"))
                    }
                };
                let dir = file.parent().filter(|d| !d.as_os_str().is_empty());
                dir.map_or(Ok(()), |d| std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display())))
                    .and_then(|()| b.car.log_to(Some(&file)))
                    .map(|()| json!({ "logging": true, "file": file.display().to_string() }))
            }
        }
        "run_checks" => run_checks(&b, args),
        _ => return None,
    })
}

fn set_controls(car: &Car, a: &Value) -> Result<Value, String> {
    const KNOWN: [&str; 17] = [
        "key",
        "start",
        "starter",
        "pedal",
        "selector",
        "brake",
        "grade",
        "load_nm",
        "steering_mpa",
        "coolant_c",
        "intake_c",
        "fuel_c",
        "battery_rest_v",
        "battery_v",
        "battery_a",
        "baro_kpa",
        "connect",
    ];
    if let Some(bad) = a.as_object().and_then(|o| o.keys().find(|k| !KNOWN.contains(&k.as_str()))) {
        return Err(format!("set_controls: no control named '{bad}' (pedal, brake and grade are 0-1)"));
    }
    let f = |k: &str| a.get(k).and_then(Value::as_f64);
    if let Some(k) = a.get("key") {
        car.key(k.as_bool().ok_or("key: true (on) or false (off)")?);
    }
    let mut c = car.controls();
    let before = serde_json::to_value(c).unwrap_or_default();
    if let Some(x) = f("pedal") {
        c.pedal = x.clamp(0.0, 1.0);
    }
    for (k, slot) in [
        ("load_nm", &mut c.load_nm),
        ("steering_mpa", &mut c.steering_mpa),
        ("coolant_c", &mut c.coolant_c),
        ("intake_c", &mut c.intake_c),
        ("fuel_c", &mut c.fuel_c),
        ("battery_rest_v", &mut c.battery_rest_v),
        ("battery_v", &mut c.battery_v),
        ("battery_a", &mut c.battery_a),
        ("baro_kpa", &mut c.baro_kpa),
    ] {
        if let Some(x) = f(k) {
            *slot = x;
        }
    }
    if serde_json::to_value(c).unwrap_or_default() != before {
        car.set_controls(c);
    }
    let mut d = car.drive_state();
    let mut drive_changed = false;
    if let Some(x) = f("brake") {
        d.brake = x.clamp(0.0, 1.0);
        drive_changed = true;
    }
    if let Some(x) = f("grade") {
        d.grade = x;
        drive_changed = true;
    }
    match a.get("selector").and_then(Value::as_str) {
        Some(s @ ("P" | "R" | "N" | "D")) => {
            d.range = Range::from_lever(s);
            car.drive(d);
        }
        Some(other) => {
            if drive_changed {
                car.drive(d);
            }
            car.lever(other);
        }
        None if drive_changed => car.drive(d),
        None => {}
    }
    if let Some(p) = a.get("connect") {
        let node = p.get("node").and_then(Value::as_str).ok_or("connect: needs node")?;
        let on = p.get("on").and_then(Value::as_bool).ok_or("connect: needs on")?;
        car.connect(node, on);
    }
    if a.get("start").and_then(Value::as_bool) == Some(true) {
        car.start_engine();
    }
    if let Some(on) = a.get("starter").and_then(Value::as_bool) {
        car.starter(on);
    }
    let d: Drive = car.drive_state();
    Ok(
        json!({ "controls": serde_json::to_value(car.controls()).unwrap_or_default(), "drive": { "range": format!("{:?}", d.range), "brake": d.brake, "grade": d.grade } }),
    )
}

/// The wire's client URI: the served URI without `serve` (Patina's own way in).
fn client_uri(wire: &str) -> Result<String, String> {
    let parsed = ChannelUri::parse(wire).map_err(|e| e.to_string())?;
    if parsed.param("serve").is_none() {
        return Err(format!("run_checks scans over the bench's served wire (tcp: or vpw: with ?serve); this bench's wire is {wire}"));
    }
    let (base, query) = wire.split_once('?').unwrap_or((wire, ""));
    let rest: Vec<&str> = query.split('&').filter(|kv| !kv.is_empty() && kv.split('=').next() != Some("serve")).collect();
    let mut q = rest.join("&");
    if !q.contains("mode=") {
        q = if q.is_empty() { "mode=normal".into() } else { format!("{q}&mode=normal") };
    }
    Ok(format!("{base}?{q}"))
}

fn run_checks(b: &OnBench, a: &Value) -> Result<Value, String> {
    let which: Vec<String> =
        a.get("checks").and_then(Value::as_array).map(|v| v.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
    if let Some(bad) = which.iter().find(|w| !check::CHECKS.contains(&w.as_str())) {
        return Err(format!("unknown check '{bad}' (checks: {})", check::CHECKS.join(", ")));
    }
    let limits = Limits::of(b.car.rig())?;
    let uri = client_uri(&b.wire)?;
    let reg = Registry::with_builtin();
    let mut obd = if b.car.network().family() == NetworkFamily::J1850 {
        Obd::j1850(reg.open_j1850(&uri).map_err(|e| format!("{uri}: {e}"))?)
    } else {
        Obd::new(reg.open_can(&uri).map_err(|e| format!("{uri}: {e}"))?)
    };
    let report = check::run(&b.car, &mut obd, &which, &limits);
    let _ = obd.close();
    let mut v = serde_json::to_value(&report).map_err(|e| e.to_string())?;
    v["text"] = json!(report.text());
    v["scanned_over"] = json!(uri);
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::client_uri;

    #[test]
    fn the_check_scans_as_a_client_of_the_served_wire() {
        assert_eq!(client_uri("tcp:127.0.0.1:35000?serve&mode=normal").unwrap(), "tcp:127.0.0.1:35000?mode=normal");
        assert_eq!(client_uri("vpw:127.0.0.1:35001?serve").unwrap(), "vpw:127.0.0.1:35001?mode=normal");
        assert!(client_uri("slcan:COM5?mode=normal").is_err());
    }
}
