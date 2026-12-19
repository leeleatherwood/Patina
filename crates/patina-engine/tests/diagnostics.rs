//! The diagnostics tools end to end over MCP, against a fake ECU: an adapter registered from
//! outside (`fakeecu:`) opens an in-memory loopback bus with a thread answering OBD-II
//! requests, the way a vehicle would; `fakeecu29:` the same modules with 29-bit ids. No ROM,
//! no hardware.

use std::{path::PathBuf, sync::Arc, thread, time::Duration};

use patina_defs::Library;
use patina_engine::{Connection, Engine, mcp, tools};
use patina_obd::{
    Obd,
    isotp::{frame, is_on},
    vendor::{EnhancedReading, VendorDiagnostics},
};
use patina_session::{ClientKind, DiagnosticAction, EventKind};
use patina_transport::{AdapterKind, AdapterStatus, CanChannel, ChannelUri, Network, loopback::LoopbackBus};
use serde_json::{Value, json};

/// One fake module's addresses: it hears the broadcast `func` and `req`, answers from `resp`.
#[derive(Clone, Copy)]
struct Addr {
    func: u32,
    req: u32,
    resp: u32,
}

impl Addr {
    fn hears(self, f: &patina_core::CanFrame) -> bool {
        is_on(f, self.func) || is_on(f, self.req)
    }
}

const ECM: Addr = Addr { func: 0x7df, req: 0x7e0, resp: 0x7e8 };
const TCU: Addr = Addr { func: 0x7df, req: 0x7e1, resp: 0x7e9 };
/// The same two on a 29-bit bus, at their conventional addresses (10 and 18).
const ECM29: Addr = Addr { func: 0x18db_33f1, req: 0x18da_10f1, resp: 0x18da_f110 };
const TCU29: Addr = Addr { func: 0x18db_33f1, req: 0x18da_18f1, resp: 0x18da_f118 };

/// Answer with an ISO-TP message (single or multi-frame, waiting for flow control on `a.req`).
fn respond(ch: &mut dyn CanChannel, a: Addr, payload: &[u8]) {
    if payload.len() <= 7 {
        let mut d = vec![payload.len() as u8];
        d.extend_from_slice(payload);
        d.resize(8, 0x55);
        ch.send(&frame(a.resp, &d)).unwrap();
        return;
    }
    let total = payload.len();
    let mut ff = vec![0x10 | ((total >> 8) as u8 & 0x0f), total as u8];
    ff.extend_from_slice(&payload[..6]);
    ch.send(&frame(a.resp, &ff)).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_millis(500);
    loop {
        if let Ok(Some(r)) = ch.recv(Duration::from_millis(20))
            && is_on(&r.frame, a.req)
            && r.frame.payload().first() == Some(&0x30)
        {
            break;
        }
        if std::time::Instant::now() >= deadline {
            return;
        }
    }
    let (mut seq, mut off) = (1u8, 6);
    while off < total {
        let end = (off + 7).min(total);
        let mut cf = vec![0x20 | (seq & 0x0f)];
        cf.extend_from_slice(&payload[off..end]);
        cf.resize(8, 0x55);
        ch.send(&frame(a.resp, &cf)).unwrap();
        off = end;
        seq = seq.wrapping_add(1);
    }
}

/// The fake engine controller (7E8): two stored codes, a freeze frame, readiness, a VIN and a
/// vendor session (`10 C0`) behind which DID 1101 answers. While that session is held, mode 01
/// is refused, as on the ECU the Nissan provider was written for. Runs until the test process
/// ends.
fn ecm(mut ch: Box<dyn CanChannel>, a: Addr) {
    let mut dtcs: Vec<(u8, u8)> = vec![(0x01, 0x71), (0x03, 0x00)];
    let mut ready = false;
    let mut session = 0x01u8;
    loop {
        let Ok(Some(r)) = ch.recv(Duration::from_millis(10)) else { continue };
        if !a.hears(&r.frame) {
            continue;
        }
        let d = r.frame.payload().to_vec();
        if d.first().is_some_and(|b| b >> 4 != 0) {
            continue; // a flow-control frame meant for another exchange
        }
        let (svc, p, b) = (d.get(1).copied().unwrap_or(0), d.get(2).copied().unwrap_or(0), d.get(3).copied().unwrap_or(0));
        let ch = &mut *ch;
        match (svc, p) {
            (0x10, sub) => {
                session = sub;
                respond(ch, a, &[0x50, sub]);
            }
            (0x22, hi) if session == 0xc0 && hi == 0x11 && b == 0x01 => respond(ch, a, &[0x62, 0x11, 0x01, 0x8a]),
            (0x22, _) => respond(ch, a, &[0x7f, 0x22, 0x31]),
            (0x01, _) if session == 0xc0 => respond(ch, a, &[0x7f, 0x01, 0x22]),
            (0x01, 0x00) => respond(ch, a, &[0x41, 0x00, 0x88, 0x18, 0x00, 0x00]), // 01 05 0C 0D
            (0x01, 0x01) => {
                // MIL on with the stored count; misfire/fuel/components supported; catalyst
                // supported, complete only once `ready`.
                let m = if dtcs.is_empty() { 0 } else { 0x80 | dtcs.len() as u8 };
                respond(ch, a, &[0x41, 0x01, m, 0x07, 0x01, if ready { 0x00 } else { 0x01 }]);
            }
            (0x01, 0x05) => respond(ch, a, &[0x41, 0x05, 0x7b]),       // 83 °C
            (0x01, 0x0c) => respond(ch, a, &[0x41, 0x0c, 0x0b, 0xb8]), // 750 rpm
            (0x01, 0x0d) => respond(ch, a, &[0x41, 0x0d, 0x00]),
            (0x01, _) => respond(ch, a, &[0x7f, 0x01, 0x31]),
            (0x02, 0x00) => respond(ch, a, &[0x42, 0x00, 0x00, 0x00, 0x10, 0x00, 0x00]),
            (0x02, 0x02) => match dtcs.first() {
                Some(&(h, l)) => respond(ch, a, &[0x42, 0x02, 0x00, h, l]),
                None => respond(ch, a, &[0x42, 0x02, 0x00, 0x00, 0x00]),
            },
            (0x02, 0x0c) => respond(ch, a, &[0x42, 0x0c, 0x00, 0x0f, 0xa0]), // 1000 rpm
            (0x03, _) | (0x07, _) => {
                let mut pl = vec![svc + 0x40, dtcs.len() as u8];
                for (h, l) in &dtcs {
                    pl.extend([*h, *l]);
                }
                respond(ch, a, &pl);
            }
            (0x0a, _) => respond(ch, a, &[0x4a, 0x00]),
            (0x04, _) => {
                dtcs.clear();
                ready = false;
                respond(ch, a, &[0x44]);
            }
            (0x09, 0x02) => {
                let mut pl = vec![0x49, 0x02, 0x01];
                pl.extend_from_slice(b"JN8AZ08W27X000001");
                respond(ch, a, &pl);
            }
            (0x09, 0x0a) => {
                let mut pl = vec![0x49, 0x0a, 0x01];
                pl.extend_from_slice(b"ECM-EngineControl\0\0\0");
                respond(ch, a, &pl);
            }
            (0x09, _) => respond(ch, a, &[0x7f, 0x09, 0x31]),
            _ => respond(ch, a, &[0x7f, svc, 0x11]),
        }
    }
}

/// The fake transmission controller (7E9): one stored code of its own, vehicle speed, its name.
/// It answers the broadcast too, as a real one does. It switches session when told to (and
/// then refuses mode 01, like the ECM), but has none of the vendor's identifiers: so a session
/// switch that reached it shows, and the vendor provider does not recognize it.
fn tcu(mut ch: Box<dyn CanChannel>, a: Addr) {
    let mut dtcs: Vec<(u8, u8)> = vec![(0x07, 0x31)]; // P0731
    let mut session = 0x01u8;
    loop {
        let Ok(Some(r)) = ch.recv(Duration::from_millis(10)) else { continue };
        if !a.hears(&r.frame) {
            continue;
        }
        let d = r.frame.payload().to_vec();
        if d.first().is_some_and(|b| b >> 4 != 0) {
            continue;
        }
        let (svc, p) = (d.get(1).copied().unwrap_or(0), d.get(2).copied().unwrap_or(0));
        let ch = &mut *ch;
        match (svc, p) {
            (0x10, sub) => {
                session = sub;
                respond(ch, a, &[0x50, sub]);
            }
            (0x01, _) if session == 0xc0 => respond(ch, a, &[0x7f, 0x01, 0x22]),
            (0x01, 0x00) => respond(ch, a, &[0x41, 0x00, 0x00, 0x08, 0x00, 0x00]), // 0D
            (0x01, 0x0d) => respond(ch, a, &[0x41, 0x0d, 0x30]),                   // 48 km/h
            (0x03, _) | (0x07, _) => {
                let mut pl = vec![svc + 0x40, dtcs.len() as u8];
                for (h, l) in &dtcs {
                    pl.extend([*h, *l]);
                }
                respond(ch, a, &pl);
            }
            (0x04, _) => {
                dtcs.clear();
                respond(ch, a, &[0x44]);
            }
            (0x09, 0x0a) => {
                let mut pl = vec![0x49, 0x0a, 0x01];
                pl.extend_from_slice(b"TCM-TransmissionCtl\0");
                respond(ch, a, &pl);
            }
            // Silent to the rest when broadcast (as modules are for services they lack);
            // refuse when asked directly.
            _ if is_on(&r.frame, a.req) => respond(ch, a, &[0x7f, svc, 0x11]),
            _ => {}
        }
    }
}

/// Each open gets its own bus with both modules; they run until the test process ends.
fn open_bus(uri: &ChannelUri, (e_at, t_at): (Addr, Addr)) -> patina_transport::Result<Box<dyn CanChannel>> {
    let bus = LoopbackBus::new();
    let config = uri.can_config()?;
    let node = || Box::new(bus.channel(patina_transport::CanConfig::normal(config.bitrate)));
    let (e, t) = (node(), node());
    thread::spawn(move || ecm(e, e_at));
    thread::spawn(move || tcu(t, t_at));
    Ok(Box::new(bus.channel(config)))
}

fn open_fake(uri: &ChannelUri) -> patina_transport::Result<Box<dyn CanChannel>> {
    open_bus(uri, (ECM, TCU))
}

fn open_fake29(uri: &ChannelUri) -> patina_transport::Result<Box<dyn CanChannel>> {
    open_bus(uri, (ECM29, TCU29))
}

fn fake_adapter(scheme: &'static str, open: patina_transport::adapter::OpenCan) -> AdapterKind {
    AdapterKind {
        scheme,
        name: "Fake ECU (test)",
        networks: &[Network::HsCan],
        status: AdapterStatus::Available,
        example: "fakeecu:?mode=normal",
        notes: "",
        open_can: Some(open),
        open_kline: None,
        open_j1850: None,
        network_of: None,
    }
}

/// A vendor provider registered from outside, as a vendor crate's would be.
struct TestVendor;

impl VendorDiagnostics for TestVendor {
    fn vendor(&self) -> &'static str {
        "Test vendor"
    }
    fn open_session(&self, obd: &mut Obd) -> patina_obd::Result<()> {
        obd.enter_session(0xc0)
    }
    fn detect(&self, obd: &mut Obd) -> bool {
        obd.read_did(0x1101).is_ok()
    }
    fn session_blocks_standard(&self) -> bool {
        true
    }
    fn read(&self, obd: &mut Obd) -> Vec<EnhancedReading> {
        let _ = obd.enter_session(0xc0);
        obd.read_did(0x1101)
            .map(|raw| vec![EnhancedReading { id: "DID 1101".into(), name: Some("Test value"), unit: "", value: Some(f64::from(raw[0])), raw }])
            .unwrap_or_default()
    }
}

fn repo() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

fn engine() -> Arc<Engine> {
    let lib = Library::load(repo().join("defs")).unwrap();
    let e = Engine::new(lib, patina_vendor::behaviors(&[&patina_nissan::Nissan]), None).unwrap();
    e.diagnostics().register_adapter(fake_adapter("fakeecu", open_fake));
    e.diagnostics().register_adapter(fake_adapter("fakeecu29", open_fake29));
    e.diagnostics().register_vendor(Box::new(TestVendor));
    e
}

fn ai(e: &Engine) -> Connection {
    let mut c = Connection::default();
    let msg = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "claude-code" } } });
    assert!(mcp::handle(e, &mut c, &msg).unwrap().get("result").is_some());
    c
}

/// Call a tool; (is_error, structured result or error text).
fn tool(e: &Engine, c: &mut Connection, name: &str, args: Value) -> (bool, Value) {
    let msg = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": name, "arguments": args } });
    let r = mcp::handle(e, c, &msg).unwrap();
    let res = &r["result"];
    let is_error = res["isError"].as_bool().unwrap();
    (is_error, if is_error { res["content"][0]["text"].clone() } else { res["structuredContent"].clone() })
}

fn ok(e: &Engine, c: &mut Connection, name: &str, args: Value) -> Value {
    let (err, v) = tool(e, c, name, args);
    assert!(!err, "{name}: {v}");
    v
}

fn diagnostic_events(e: &Engine) -> Vec<(DiagnosticAction, bool, String)> {
    e.session()
        .events()
        .iter()
        .filter_map(|ev| match &ev.kind {
            EventKind::Diagnostic { action, ok, detail, .. } => Some((*action, *ok, detail.clone())),
            _ => None,
        })
        .collect()
}

const URI: &str = "fakeecu:?mode=normal";

#[test]
fn diagnostic_tools_have_honest_hints() {
    let tier = |n: &str| tools::all().find(|t| t.name == n).unwrap_or_else(|| panic!("{n} missing")).tier.name();
    for n in [
        "diagnostics_status",
        "list_modules",
        "read_supported_pids",
        "read_pids",
        "read_trouble_codes",
        "read_freeze_frame",
        "read_readiness",
        "read_vehicle_info",
        "read_enhanced",
    ] {
        assert_eq!(tier(n), "observe", "{n}");
    }
    for n in ["connect_vehicle", "disconnect_vehicle", "open_enhanced_session", "close_enhanced_session"] {
        assert_eq!(tier(n), "vehicle", "{n}");
    }
    assert_eq!(tier("clear_trouble_codes"), "write");

    let e = engine();
    let mut c = ai(&e);
    let list = mcp::handle(&e, &mut c, &json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" })).unwrap();
    let tools = list["result"]["tools"].as_array().unwrap();
    let ann = |n: &str| tools.iter().find(|t| t["name"] == n).unwrap()["annotations"].clone();
    assert_eq!(ann("read_pids")["readOnlyHint"], true);
    let connect = ann("connect_vehicle");
    assert_eq!((connect["readOnlyHint"].clone(), connect["destructiveHint"].clone()), (json!(false), json!(false)));
    let session = ann("open_enhanced_session");
    assert_eq!((session["readOnlyHint"].clone(), session["destructiveHint"].clone()), (json!(false), json!(false)));
    assert_eq!(ann("clear_trouble_codes")["destructiveHint"], true);
    // The clear's arguments carry what it does, so the approval prompt shows it.
    let clear = tools.iter().find(|t| t["name"] == "clear_trouble_codes").unwrap();
    assert_eq!(clear["inputSchema"]["required"], json!(["channel", "module", "codes", "erases"]));
    let desc = clear["description"].as_str().unwrap();
    assert!(desc.contains("freeze frame") && desc.contains("readiness"), "{desc}");
}

#[test]
fn connect_read_and_disconnect() {
    let e = engine();
    let mut c = ai(&e);

    // Nothing to read before connecting.
    let (err, msg) = tool(&e, &mut c, "read_pids", json!({ "pids": [12] }));
    assert!(err && msg.as_str().unwrap().contains("connect_vehicle"), "{msg}");
    // Listen-only cannot send requests: refused before anything opens.
    let (err, msg) = tool(&e, &mut c, "connect_vehicle", json!({ "channel": "fakeecu:" }));
    assert!(err && msg.as_str().unwrap().contains("mode=normal"), "{msg}");
    let (err, msg) = tool(&e, &mut c, "connect_vehicle", json!({ "channel": "nosuch:x?mode=normal" }));
    assert!(err, "{msg}");

    let v = ok(&e, &mut c, "connect_vehicle", json!({ "channel": URI }));
    assert_eq!(v["connection"]["connected"], true);
    assert_eq!(v["connection"]["channel"], URI);
    // Same channel again: no-op; another: refused.
    ok(&e, &mut c, "connect_vehicle", json!({ "channel": URI }));
    let (err, _) = tool(&e, &mut c, "connect_vehicle", json!({ "channel": "loopback:?mode=normal" }));
    assert!(err);

    let st = ok(&e, &mut c, "diagnostics_status", json!({}));
    assert_eq!(st["connection"]["channel"], URI);
    assert!(st["adapters"].as_array().unwrap().iter().any(|a| a["scheme"] == "fakeecu"));
    assert_eq!(st["vendors"], json!(["Test vendor"]));

    let pids = ok(&e, &mut c, "read_supported_pids", json!({}));
    let ids: Vec<&str> = pids["pids"].as_array().unwrap().iter().map(|p| p["pid"].as_str().unwrap()).collect();
    assert_eq!(ids, ["01", "05", "0C", "0D"]);

    let r = ok(&e, &mut c, "read_pids", json!({ "pids": [12, "0x05", 0x42] }));
    let r = r["readings"].as_array().unwrap();
    assert_eq!(r[0]["name"], "Engine speed");
    assert_eq!(r[0]["value"], 750.0);
    assert_eq!(r[1]["value"], 83.0);
    assert!(r[2]["error"].as_str().unwrap().contains("refused"), "{}", r[2]);

    let codes = ok(&e, &mut c, "read_trouble_codes", json!({}));
    let stored: Vec<&str> = codes["stored"].as_array().unwrap().iter().map(|d| d["code"].as_str().unwrap()).collect();
    assert_eq!(stored, ["P0171", "P0300"]);
    assert_eq!(codes["permanent"], json!([]));
    let only = ok(&e, &mut c, "read_trouble_codes", json!({ "kinds": ["pending"] }));
    assert!(only.get("stored").is_none() && only.get("pending").is_some());

    let ff = ok(&e, &mut c, "read_freeze_frame", json!({}));
    assert_eq!(ff["captured_for"]["code"], "P0171");
    assert_eq!(ff["readings"][0]["value"], 1000.0);

    let rd = ok(&e, &mut c, "read_readiness", json!({}));
    assert_eq!(rd["mil_on"], true);
    assert_eq!(rd["confirmed_codes"], 2);
    let cat = rd["monitors"].as_array().unwrap().iter().find(|m| m["name"] == "Catalyst").unwrap();
    assert_eq!((cat["supported"].clone(), cat["ready"].clone()), (json!(true), json!(false)));

    let vi = ok(&e, &mut c, "read_vehicle_info", json!({}));
    assert_eq!(vi["vin"], "JN8AZ08W27X000001");

    ok(&e, &mut c, "disconnect_vehicle", json!({}));
    let (err, _) = tool(&e, &mut c, "read_pids", json!({ "pids": [12] }));
    assert!(err);
    // Connecting and disconnecting are in the session log, by the AI client; reads are not.
    let ev = diagnostic_events(&e);
    let actions: Vec<DiagnosticAction> = ev.iter().map(|x| x.0).collect();
    assert_eq!(actions, [DiagnosticAction::Connect, DiagnosticAction::Disconnect]);
    let s = e.session();
    let by = s.events().iter().find(|ev| matches!(ev.kind, EventKind::Diagnostic { .. })).unwrap().client;
    assert_eq!(s.state().clients[&by].kind, ClientKind::Ai);
}

#[test]
fn enhanced_data_needs_its_session_opened_first() {
    let e = engine();
    let mut c = ai(&e);
    ok(&e, &mut c, "connect_vehicle", json!({ "channel": URI }));

    let (err, msg) = tool(&e, &mut c, "read_enhanced", json!({}));
    assert!(err && msg.as_str().unwrap().contains("open_enhanced_session"), "{msg}");
    // The session goes to one named module, never to all of them.
    let (err, msg) = tool(&e, &mut c, "open_enhanced_session", json!({}));
    assert!(err && msg.as_str().unwrap().contains("module"), "{msg}");

    let v = ok(&e, &mut c, "open_enhanced_session", json!({ "module": "7E8" }));
    assert_eq!(v["vendor"], "Test vendor");
    assert_eq!(v["module"], "7E8");
    assert_eq!(v["connection"]["enhanced_open"], true);
    assert_eq!(v["connection"]["enhanced_module"], "7E8");
    assert_eq!(v["connection"]["enhanced_blocks_standard"], true);
    let r = ok(&e, &mut c, "read_enhanced", json!({}));
    assert_eq!(r["module"], "7E8");
    assert_eq!(r["parameters"][0]["id"], "DID 1101");
    assert_eq!(r["parameters"][0]["value"], 138.0);
    assert_eq!(r["parameters"][0]["raw"], "8A");

    // Only the engine controller left its default session: its standard PIDs pause, the
    // transmission's still answer (a broadcast switch would have reached it too).
    let st = e.diagnostics().status();
    let (ecm, tcm) = (patina_obd::Module::new(0), patina_obd::Module::new(1));
    assert!(st.standard_blocked(ecm) && st.standard_blocked(None) && !st.standard_blocked(tcm));
    let r = ok(&e, &mut c, "read_pids", json!({ "module": "7E8", "pids": [12] }));
    assert!(r["readings"][0]["error"].is_string(), "{r}");
    let r = ok(&e, &mut c, "read_pids", json!({ "module": "7E9", "pids": [13] }));
    assert_eq!(r["readings"][0]["value"], 48.0);
    // One enhanced session at a time.
    let (err, msg) = tool(&e, &mut c, "open_enhanced_session", json!({ "module": "7E9" }));
    assert!(err && msg.as_str().unwrap().contains("close_enhanced_session"), "{msg}");

    ok(&e, &mut c, "close_enhanced_session", json!({}));
    let (err, _) = tool(&e, &mut c, "read_enhanced", json!({}));
    assert!(err);
    assert_eq!(e.diagnostics().status().enhanced_module, None);

    // The transmission switches session but has none of the vendor's identifiers.
    let (err, msg) = tool(&e, &mut c, "open_enhanced_session", json!({ "module": "7E9" }));
    assert!(err && msg.as_str().unwrap().contains("7E9"), "{msg}");

    let ev = diagnostic_events(&e);
    let actions: Vec<(DiagnosticAction, bool)> = ev.iter().map(|x| (x.0, x.1)).collect();
    assert_eq!(
        actions,
        [
            (DiagnosticAction::Connect, true),
            (DiagnosticAction::OpenEnhancedSession, true),
            (DiagnosticAction::CloseEnhancedSession, true),
            (DiagnosticAction::OpenEnhancedSession, false),
        ]
    );
    assert!(ev[1].2.contains("7E8") && ev[2].2.contains("7E8") && ev[3].2.contains("7E9"), "{ev:?}");
}

#[test]
fn clearing_codes_takes_exactly_what_was_shown() {
    let e = engine();
    let mut c = ai(&e);
    ok(&e, &mut c, "connect_vehicle", json!({ "channel": URI }));
    let all = json!(["trouble_codes", "freeze_frame", "readiness_monitors"]);

    // Wrong channel, missing acknowledgement, or codes that are not the ECU's: nothing cleared.
    let (err, msg) =
        tool(&e, &mut c, "clear_trouble_codes", json!({ "channel": "slcan:COM9?mode=normal", "module": "7E8", "codes": ["P0171", "P0300"], "erases": all }));
    assert!(err && msg.as_str().unwrap().starts_with("nothing cleared"), "{msg}");
    let (err, msg) =
        tool(&e, &mut c, "clear_trouble_codes", json!({ "channel": URI, "module": "7E8", "codes": ["P0171", "P0300"], "erases": ["trouble_codes"] }));
    assert!(err && msg.as_str().unwrap().contains("freeze_frame"), "{msg}");
    let (err, msg) = tool(&e, &mut c, "clear_trouble_codes", json!({ "channel": URI, "module": "7E8", "codes": ["P0171"], "erases": all }));
    assert!(err && msg.as_str().unwrap().contains("P0300"), "{msg}");
    let codes = ok(&e, &mut c, "read_trouble_codes", json!({ "kinds": ["stored"] }));
    assert_eq!(codes["stored"].as_array().unwrap().len(), 2, "still set");
    assert!(diagnostic_events(&e).iter().all(|x| x.0 != DiagnosticAction::ClearCodes), "refusals before sending are not vehicle actions");

    let v = ok(&e, &mut c, "clear_trouble_codes", json!({ "channel": URI, "module": "7E8", "codes": ["p0300", "P0171"], "erases": all }));
    assert_eq!(v["cleared"], json!(["P0171", "P0300"]));
    assert_eq!(v["codes_now"]["stored"], json!([]));
    assert_eq!(v["readiness_now"]["mil_on"], false);

    let ev = diagnostic_events(&e);
    let (action, ok_, detail) = ev.last().unwrap();
    assert_eq!(*action, DiagnosticAction::ClearCodes);
    assert!(*ok_);
    assert!(detail.contains("7E8") && detail.contains("P0171, P0300") && detail.contains("readiness"), "{detail}");

    // Only the engine controller was cleared: the transmission keeps its code.
    let tcu = ok(&e, &mut c, "read_trouble_codes", json!({ "module": "7E9", "kinds": ["stored"] }));
    assert_eq!(tcu["stored"][0]["code"], "P0731");
}

#[test]
fn several_modules_are_found_and_addressed_one_by_one() {
    let e = engine();
    let mut c = ai(&e);
    ok(&e, &mut c, "connect_vehicle", json!({ "channel": URI }));

    let m = ok(&e, &mut c, "list_modules", json!({}));
    let mods = m["modules"].as_array().unwrap();
    let ids: Vec<&str> = mods.iter().map(|x| x["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["7E8", "7E9"]);
    assert_eq!(mods[0]["name"], "ECM-EngineControl");
    assert_eq!(mods[1]["name"], "TCM-TransmissionCtl");
    assert_eq!(mods[1]["request"], "7E1");
    // Kept in the status, for the scan tab and later calls.
    assert_eq!(ok(&e, &mut c, "diagnostics_status", json!({}))["connection"]["modules"].as_array().unwrap().len(), 2);

    // Each module answers for itself; the request id names the same module.
    let codes = |module: &str| {
        let mut c = ai(&e);
        let v = ok(&e, &mut c, "read_trouble_codes", json!({ "module": module, "kinds": ["stored"] }));
        v["stored"].as_array().unwrap().iter().map(|d| d["code"].as_str().unwrap().to_string()).collect::<Vec<_>>()
    };
    assert_eq!(codes("7E8"), ["P0171", "P0300"]);
    assert_eq!(codes("7E9"), ["P0731"]);
    assert_eq!(codes("0x7e1"), ["P0731"]);
    let pids = ok(&e, &mut c, "read_supported_pids", json!({ "module": "7E9" }));
    assert_eq!(pids["pids"].as_array().unwrap().len(), 1);
    let speed = ok(&e, &mut c, "read_pids", json!({ "module": "7E9", "pids": [13] }));
    assert_eq!(speed["readings"][0]["value"], 48.0);
    // A broadcast (no module) is read from 7E8.
    let speed = ok(&e, &mut c, "read_pids", json!({ "pids": [13] }));
    assert_eq!(speed["readings"][0]["value"], 0.0);
    // Both modules answer a broadcast name request in several frames; each is granted flow
    // control, so the transmission is free again at once rather than waiting for it.
    let vi = ok(&e, &mut c, "read_vehicle_info", json!({}));
    assert_eq!(vi["ecu_name"], "ECM-EngineControl");
    let speed = ok(&e, &mut c, "read_pids", json!({ "module": "7E9", "pids": [13] }));
    assert_eq!(speed["readings"][0]["value"], 48.0, "{speed}");
    // A module the transmission lacks a service for refuses it when asked directly.
    let (err, _) = tool(&e, &mut c, "read_freeze_frame", json!({ "module": "7E9" }));
    assert!(!err, "an empty freeze frame is not an error");
    let (err, msg) = tool(&e, &mut c, "read_pids", json!({ "module": "7F0", "pids": [13] }));
    assert!(err && msg.as_str().unwrap().contains("not a module id"), "{msg}");

    // Clearing the transmission leaves the engine controller's codes.
    let all = json!(["trouble_codes", "freeze_frame", "readiness_monitors"]);
    let v = ok(&e, &mut c, "clear_trouble_codes", json!({ "channel": URI, "module": "7E9", "codes": ["P0731"], "erases": all }));
    assert_eq!(v["module"], "7E9");
    assert_eq!(codes("7E9"), Vec::<String>::new());
    assert_eq!(codes("7E8"), ["P0171", "P0300"]);
}

#[test]
fn a_second_client_shares_the_connection() {
    // The GUI scan tab is a client of the same link: what the AI opened, it reads.
    let e = engine();
    let mut c = ai(&e);
    ok(&e, &mut c, "connect_vehicle", json!({ "channel": URI }));
    let gui = e.session().connect(ClientKind::Gui, "Patina window").unwrap();
    let d = e.diagnostics();
    assert!(d.status().connected);
    assert!((d.read_pid(None, 0x0c).unwrap().value - 750.0).abs() < 1e-9);
    // And the person's disconnect ends it for the AI too.
    d.disconnect(gui).unwrap();
    let (err, _) = tool(&e, &mut c, "read_trouble_codes", json!({}));
    assert!(err);
    let gen1 = d.status().generation;
    ok(&e, &mut c, "connect_vehicle", json!({ "channel": URI }));
    assert_eq!(d.status().generation, gen1 + 1);
    assert_eq!(d.status().connected_by, Some(diag_client(&e)));
}

/// The AI client's id (the first client to connect in these tests).
fn diag_client(e: &Engine) -> u32 {
    let s = e.session();
    s.state().clients.iter().find(|(_, c)| c.kind == ClientKind::Ai).map(|(id, _)| id.0).unwrap()
}

#[test]
fn a_29_bit_vehicle_is_found_and_addressed() {
    let e = engine();
    let mut c = ai(&e);
    let uri = "fakeecu29:?mode=normal";
    ok(&e, &mut c, "connect_vehicle", json!({ "channel": uri }));
    assert_eq!(ok(&e, &mut c, "diagnostics_status", json!({}))["connection"]["addressing"], "11-bit");

    // Nothing answers in 11-bit, so the search moves on to 29-bit and keeps it.
    let m = ok(&e, &mut c, "list_modules", json!({}));
    let mods = m["modules"].as_array().unwrap();
    let ids: Vec<&str> = mods.iter().map(|x| x["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["18DAF110", "18DAF118"]);
    assert_eq!(mods[1]["request"], "18DA18F1");
    assert_eq!(mods[1]["name"], "TCM-TransmissionCtl");
    assert_eq!(ok(&e, &mut c, "diagnostics_status", json!({}))["connection"]["addressing"], "29-bit");

    let codes = |module: &str| {
        let mut c = ai(&e);
        let v = ok(&e, &mut c, "read_trouble_codes", json!({ "module": module, "kinds": ["stored"] }));
        v["stored"].as_array().unwrap().iter().map(|d| d["code"].as_str().unwrap().to_string()).collect::<Vec<_>>()
    };
    assert_eq!(codes("18DAF110"), ["P0171", "P0300"]);
    assert_eq!(codes("18DAF118"), ["P0731"]);
    assert_eq!(codes("0x18da18f1"), ["P0731"]);
    // A broadcast now goes out on 18DB33F1 and is read from 18DAF110.
    let rpm = ok(&e, &mut c, "read_pids", json!({ "pids": [12] }));
    assert_eq!(rpm["readings"][0]["value"], 750.0);
    let vi = ok(&e, &mut c, "read_vehicle_info", json!({}));
    assert_eq!(vi["vin"], "JN8AZ08W27X000001");

    // The enhanced session and a clear go to one 29-bit module each.
    let v = ok(&e, &mut c, "open_enhanced_session", json!({ "module": "18DAF110" }));
    assert_eq!(v["connection"]["enhanced_module"], "18DAF110");
    let r = ok(&e, &mut c, "read_enhanced", json!({}));
    assert_eq!(r["parameters"][0]["raw"], "8A");
    let speed = ok(&e, &mut c, "read_pids", json!({ "module": "18DAF118", "pids": [13] }));
    assert_eq!(speed["readings"][0]["value"], 48.0, "{speed}");
    ok(&e, &mut c, "close_enhanced_session", json!({}));

    let all = json!(["trouble_codes", "freeze_frame", "readiness_monitors"]);
    let v = ok(&e, &mut c, "clear_trouble_codes", json!({ "channel": uri, "module": "18DAF118", "codes": ["P0731"], "erases": all }));
    assert_eq!(v["module"], "18DAF118");
    assert_eq!(codes("18DAF118"), Vec::<String>::new());
    assert_eq!(codes("18DAF110"), ["P0171", "P0300"]);
}
