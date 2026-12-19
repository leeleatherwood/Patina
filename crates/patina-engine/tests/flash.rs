//! Reading and writing a controller over MCP through the flash engine, against a fake
//! controller: an adapter registered from outside (`fakeflash:`) opens an in-memory loopback bus
//! with a thread playing a controller with a 4 KB flash and a loader, and a flash method
//! registered from outside talks to it. The whole path — `read_controller`, `prepare_write`,
//! `write_controller`, the backup, the read-back, the session log — runs in milliseconds. The
//! same path against the emulated 9GC4B and its real loader is `nine_gc4b_lockstep` below
//! (`--ignored`).

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
    thread,
    time::Duration,
};

use patina_defs::{Kind, Library};
use patina_engine::{Connection, Engine, mcp};
use patina_flash::method::{Method, Target};
use patina_session::{ClientKind, DiagnosticAction, EventKind, WriteStatus};
use patina_transport::{AdapterKind, AdapterStatus, CanChannel, ChannelUri, Network, loopback::LoopbackBus};
use serde_json::{Value, json};

const REQ: u32 = 0x7e0;
const RESP: u32 = 0x7e8;

/// A controller whose first 0x400 bytes (its loader) the method cannot write, a sum16 at 0x400
/// over the rest, and a record its loader keeps at 0x100.
const DEF: &str = r#"
name = "Fake flash controller (test)"
kind = "ecm"
[flash]
method = "test-fake"
size = 0x1000
match = [{ at = 0x10, text = "SOFT" }]
writes = [0x400, 0x1000]
kept = [[0x100, 0x140]]
evidence = "I"
note = "a test double"
[[flash.checksum]]
algorithm = "sum16"
range = [0x400, 0x1000]
at = 0x400
"#;

fn repo() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

fn image(fill: u8) -> Vec<u8> {
    let mut v = vec![fill; 0x1000];
    v[..0x400].fill(0x11);
    v[0x10..0x14].copy_from_slice(b"SOFT");
    let mut lib = Library::default();
    lib.add(Kind::Controller, "x", DEF).unwrap();
    let f = lib.controller("x").unwrap().flash.clone().unwrap();
    let map = patina_defs::CalibrationMap {
        codec: None,
        size: f.size,
        endian: patina_defs::Endian::Big,
        id: None,
        signature: Vec::new(),
        tables: Vec::new(),
        checksums: f.checksums.clone(),
        provenance: f.provenance.clone(),
    };
    patina_cal::Registry::default().fix_checksums(&map, &mut v).unwrap();
    v
}

/// What the fake controller's flash holds, shared with the test.
fn flash_memory() -> &'static Mutex<Vec<u8>> {
    static M: OnceLock<Mutex<Vec<u8>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(image(0x22)))
}

/// The fake controller: single frames on REQ, answers on RESP.
/// `23 a1 a0 n` → `63` + n bytes (n ≤ 7); `31` erase → `71`; `34 a1 a0` + 4 bytes → `74`;
/// `11` finish → the loader logs a record in its kept span, `51`.
fn controller(mut ch: Box<dyn CanChannel>) {
    loop {
        let Ok(Some(r)) = ch.recv(Duration::from_millis(50)) else { continue };
        if r.frame.id != REQ {
            continue;
        }
        let d = r.frame.payload().to_vec();
        let mut mem = flash_memory().lock().unwrap();
        let answer: Vec<u8> = match d.first() {
            Some(0x23) => {
                let a = usize::from(d[1]) << 8 | usize::from(d[2]);
                let n = usize::from(d[3]);
                let mut x = vec![0x63];
                x.extend_from_slice(&mem[a..a + n]);
                x
            }
            Some(0x31) => {
                mem[0x400..].fill(0xff);
                vec![0x71]
            }
            Some(0x34) => {
                let a = usize::from(d[1]) << 8 | usize::from(d[2]);
                mem[a..a + 4].copy_from_slice(&d[3..7]);
                vec![0x74]
            }
            Some(0x11) => {
                mem[0x120] = 0x42;
                vec![0x51]
            }
            _ => vec![0x7f],
        };
        drop(mem);
        let _ = ch.send(&patina_core::CanFrame::new(RESP, &answer));
    }
}

fn open_fake(uri: &ChannelUri) -> patina_transport::Result<Box<dyn CanChannel>> {
    let bus = LoopbackBus::new();
    let config = uri.can_config()?;
    let node = Box::new(bus.channel(patina_transport::CanConfig::normal(config.bitrate)));
    thread::spawn(move || controller(node));
    Ok(Box::new(bus.channel(config)))
}

/// The fake method.
struct Fake;

fn ask(ch: &mut dyn CanChannel, req: &[u8]) -> Result<Vec<u8>, String> {
    ch.send(&patina_core::CanFrame::new(REQ, req)).map_err(|e| e.to_string())?;
    let end = std::time::Instant::now() + Duration::from_secs(1);
    while std::time::Instant::now() < end {
        if let Ok(Some(r)) = ch.recv(Duration::from_millis(100)) {
            if r.frame.id == RESP {
                return Ok(r.frame.payload().to_vec());
            }
        }
    }
    Err(format!("no answer to {:02X}", req[0]))
}

impl Method for Fake {
    fn id(&self) -> &'static str {
        "test-fake"
    }
    fn read(&self, ch: &mut dyn CanChannel, _: &Target, addr: u64, len: u64, progress: &mut dyn FnMut(u64)) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        while (out.len() as u64) < len {
            let a = addr + out.len() as u64;
            let n = (len - out.len() as u64).min(7);
            let r = ask(ch, &[0x23, (a >> 8) as u8, a as u8, n as u8])?;
            out.extend_from_slice(&r[1..]);
            progress(out.len() as u64);
        }
        Ok(out)
    }
    fn check(&self, _: &Target, _: &[u8], _: &[u8]) -> Result<(), String> {
        Ok(())
    }
    fn unlock(&self, _: &mut dyn CanChannel, _: &Target, _: &[u8]) -> Result<(), String> {
        Ok(())
    }
    fn erase(&self, ch: &mut dyn CanChannel, _: &Target) -> Result<(), String> {
        ask(ch, &[0x31]).map(|_| ())
    }
    fn write(&self, ch: &mut dyn CanChannel, _: &Target, addr: u64, data: &[u8]) -> Result<(), String> {
        for (i, w) in data.chunks(4).enumerate() {
            let a = addr + 4 * i as u64;
            ask(ch, &[0x34, (a >> 8) as u8, a as u8, w[0], w[1], w[2], w[3]])?;
        }
        Ok(())
    }
    fn block(&self, _: &Target) -> usize {
        0x100
    }
    fn verify(&self, _: &mut dyn CanChannel, _: &Target) -> Result<(), String> {
        Ok(())
    }
    fn finish(&self, ch: &mut dyn CanChannel, _: &Target, _: &[u8]) -> Result<(), String> {
        ask(ch, &[0x11]).map(|_| ())
    }
    fn restart_time(&self) -> Duration {
        Duration::ZERO
    }
}

fn engine() -> Arc<Engine> {
    let mut lib = Library::load(repo().join("defs")).unwrap();
    lib.add(Kind::Controller, "test-fake-controller", DEF).unwrap();
    let e = Engine::new(lib, patina_vendor::behaviors(&[&patina_nissan::Nissan]), None).unwrap();
    e.diagnostics().register_adapter(AdapterKind {
        scheme: "fakeflash",
        name: "Fake flash controller (test)",
        networks: &[Network::HsCan],
        status: AdapterStatus::Available,
        example: "fakeflash:?mode=normal",
        notes: "",
        open_can: Some(open_fake),
        open_kline: None,
        open_j1850: None,
        network_of: None,
    });
    e.flash().register(|m| m.register(Box::new(Fake)));
    e
}

fn rpc(e: &Engine, c: &mut Connection, method: &str, params: Value) -> Value {
    let msg = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    mcp::handle(e, c, &msg).expect("an answer")
}

fn connect(e: &Engine) -> Connection {
    let mut c = Connection::default();
    let r =
        rpc(e, &mut c, "initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "claude-code", "version": "2.0" } }));
    assert!(r.get("result").is_some(), "{r}");
    c
}

fn tool(e: &Engine, c: &mut Connection, name: &str, args: Value) -> (bool, Value) {
    let r = rpc(e, c, "tools/call", json!({ "name": name, "arguments": args }));
    let res = &r["result"];
    let bad = res["isError"].as_bool().unwrap();
    (bad, if bad { res["content"][0]["text"].clone() } else { res["structuredContent"].clone() })
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("patina-flash-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn diagnostic_events(e: &Engine) -> Vec<(DiagnosticAction, bool, String)> {
    e.session()
        .events()
        .iter()
        .filter_map(|x| match &x.kind {
            EventKind::Diagnostic { action, ok, detail, .. } => Some((*action, *ok, detail.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn the_tools_are_tiered_by_risk() {
    let e = engine();
    let mut c = connect(&e);
    let r = rpc(&e, &mut c, "tools/list", json!({}));
    let tools = r["result"]["tools"].as_array().unwrap();
    let get = |n: &str| tools.iter().find(|t| t["name"] == n).unwrap_or_else(|| panic!("{n}")).clone();
    for n in ["read_controller", "read_memory"] {
        let read = get(n);
        assert_eq!((read["annotations"]["readOnlyHint"].clone(), read["annotations"]["destructiveHint"].clone()), (json!(false), json!(false)), "{n}");
    }
    let write = get("write_controller");
    assert_eq!(write["annotations"]["destructiveHint"], true);
    let req: Vec<String> = serde_json::from_value(write["inputSchema"]["required"].clone()).unwrap();
    for f in ["controller", "method", "channel", "image", "image_sha256", "backup", "prediction"] {
        assert!(req.contains(&f.to_string()), "write_controller must carry {f}");
    }
    let (_, st) = tool(&e, &mut c, "diagnostics_status", json!({}));
    assert!(st["flash_methods"].as_array().unwrap().contains(&json!("test-fake")), "{st}");
}

#[test]
fn a_controller_is_read_backed_up_and_written_only_as_planned() {
    let e = engine();
    let mut c = connect(&e);
    let dir = scratch("mcp");
    let stock = flash_memory().lock().unwrap().clone();
    let uri = "fakeflash:?mode=normal";

    // Nothing without a connection; the read names the connected channel.
    let (bad, msg) = tool(&e, &mut c, "read_controller", json!({ "channel": uri, "image": dir.join("read.bin") }));
    assert!(bad && msg.as_str().unwrap().contains("nothing read"), "{msg}");
    let (bad, msg) = tool(&e, &mut c, "connect_vehicle", json!({ "channel": uri }));
    assert!(!bad, "{msg}");
    let (bad, msg) = tool(&e, &mut c, "read_controller", json!({ "channel": "slcan:COM5?mode=normal", "image": dir.join("read.bin") }));
    assert!(bad && msg.as_str().unwrap().contains("not slcan"), "{msg}");

    // Read: found by its software, whole, kept in a new file.
    let (bad, r) = tool(&e, &mut c, "read_controller", json!({ "channel": uri, "image": dir.join("read.bin") }));
    assert!(!bad, "{r}");
    assert_eq!(r["controller"], "test-fake-controller");
    assert_eq!(std::fs::read(dir.join("read.bin")).unwrap(), stock);
    assert_eq!(r["sha256"], patina_cal::sha256_hex(&stock));
    let (bad, msg) = tool(&e, &mut c, "read_controller", json!({ "channel": uri, "image": dir.join("read.bin") }));
    assert!(bad && msg.as_str().unwrap().contains("already exists"), "never over a file: {msg}");

    // A look at its memory: read as a named controller, on the connected channel only.
    let look = json!({ "channel": uri, "controller": "test-fake-controller", "address": "0x10", "size": 4 });
    let (bad, r) = tool(&e, &mut c, "read_memory", look.clone());
    assert!(!bad, "{r}");
    assert_eq!((r["bytes"].as_str(), r["text"].as_str(), r["engine_rpm"].is_null()), (Some("53 4F 46 54"), Some("SOFT"), true));
    let mut elsewhere = look.clone();
    elsewhere["channel"] = json!("slcan:COM5?mode=normal");
    let (bad, msg) = tool(&e, &mut c, "read_memory", elsewhere);
    assert!(bad && msg.as_str().unwrap().contains("not slcan"), "{msg}");
    let mut other = look.clone();
    other["module"] = json!("7E9");
    let (bad, msg) = tool(&e, &mut c, "read_memory", other);
    assert!(bad && msg.as_str().unwrap().contains("cannot be aimed"), "{msg}");
    let mut long = look;
    long["size"] = json!(0x1001);
    let (bad, msg) = tool(&e, &mut c, "read_memory", long);
    assert!(bad && msg.as_str().unwrap().contains("at a time"), "{msg}");

    // An image whose sum does not hold gets no plan.
    let new = image(0x33);
    let mut broken = new.clone();
    broken[0x800] ^= 0xff;
    std::fs::write(dir.join("broken.bin"), &broken).unwrap();
    let (bad, msg) = tool(&e, &mut c, "prepare_write", json!({ "role": "ecm", "summary": "x", "prediction": "y", "image": dir.join("broken.bin") }));
    assert!(bad && msg.as_str().unwrap().contains("checksum"), "{msg}");

    // The plan: controller, method, channel, image, SHA-256, backup.
    let img = dir.join("new.bin");
    std::fs::write(&img, &new).unwrap();
    let backup = dir.join("backup.bin");
    let (bad, plan) =
        tool(&e, &mut c, "prepare_write", json!({ "role": "ecm", "summary": "fill 0x33", "prediction": "it starts", "image": img, "backup": backup }));
    assert!(!bad, "{plan}");
    assert_eq!((plan["controller"].as_str(), plan["method"].as_str(), plan["channel"].as_str()), (Some("test-fake-controller"), Some("test-fake"), Some(uri)));
    assert_eq!(plan["image_sha256"], patina_cal::sha256_hex(&new));
    let mut args = json!({});
    for k in ["plan", "role", "summary", "prediction", "controller", "method", "channel", "image", "image_sha256", "backup"] {
        args[k] = plan[k].clone();
    }
    let id = plan["plan"].as_u64().unwrap();

    // Anything other than what was shown is refused, and the plan stays.
    for (k, v) in [
        ("backup", json!(dir.join("elsewhere.bin"))),
        ("image_sha256", json!("0".repeat(64))),
        ("controller", json!("nissan-ecm-vk56de-armada-2011")),
        ("channel", json!("tcp:127.0.0.1:35000?mode=normal")),
    ] {
        let mut t = args.clone();
        t[k] = v;
        let (bad, msg) = tool(&e, &mut c, "write_controller", t);
        assert!(bad && msg.as_str().unwrap().contains("does not match"), "{k}: {msg}");
    }
    // The file changed since: refused before anything is sent.
    std::fs::write(&img, image(0x44)).unwrap();
    let (bad, msg) = tool(&e, &mut c, "write_controller", args.clone());
    assert!(bad && msg.as_str().unwrap().contains("SHA-256 is now"), "{msg}");
    assert_eq!(e.session().state().writes[&id].status, WriteStatus::Prepared);
    assert_eq!(*flash_memory().lock().unwrap(), stock, "nothing written");
    assert!(!backup.exists());
    std::fs::write(&img, &new).unwrap();

    // Exactly as shown: backup first, then the write, then the read-back.
    let (bad, done) = tool(&e, &mut c, "write_controller", args.clone());
    assert!(!bad, "{done}");
    assert_eq!(std::fs::read(&backup).unwrap(), stock, "the backup is what the controller held");
    assert_eq!(done["kept_differences"], 1, "the record its loader logged");
    let now = flash_memory().lock().unwrap().clone();
    assert_eq!(&now[0x400..], &new[0x400..]);
    assert_eq!(e.session().state().writes[&id].status, WriteStatus::Executed);
    let (bad, msg) = tool(&e, &mut c, "write_controller", args);
    assert!(bad && msg.as_str().unwrap().contains("Executed"), "a plan runs once: {msg}");

    // The log says who read and wrote what.
    let ev = diagnostic_events(&e);
    let actions: Vec<(DiagnosticAction, bool)> = ev.iter().map(|x| (x.0, x.1)).collect();
    assert_eq!(
        actions,
        [
            (DiagnosticAction::Connect, true),
            (DiagnosticAction::ReadController, true),
            (DiagnosticAction::ReadMemory, true),
            (DiagnosticAction::ReadMemory, false),
            (DiagnosticAction::WriteController, true)
        ]
    );
    assert!(ev[4].2.contains(&patina_cal::sha256_hex(&new)) && ev[4].2.contains("backup"), "{}", ev[4].2);
    let ai = e.session().events().iter().find(|x| matches!(&x.kind, EventKind::Connected { kind: ClientKind::Ai, .. })).map(|x| x.client);
    assert!(
        e.session().events().iter().any(|x| matches!(x.kind, EventKind::Diagnostic { action: DiagnosticAction::WriteController, .. }) && Some(x.client) == ai)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The emulated 9GC4B (its image found in a project) over the engine's connection on `lockstep:`:
/// read through `read_controller`, the D-N5 8-gear image written through `prepare_write` /
/// `write_controller` by its own boot loader, the restarted controller read again. About 13
/// minutes with `--release` (read 3, write and read back 7, read again 3).
#[test]
#[ignore = "runs the 9GC4B's loader for minutes; needs a 9GC4B image in a project"]
fn nine_gc4b_lockstep() {
    let Some(stock_path) = patina_re::rig::find_image(&patina_defs::Library::load_default().unwrap(), "9GC4B") else {
        eprintln!("no image of software 9GC4B in a project's images/: skipped");
        return;
    };
    let stock = std::fs::read(&stock_path).unwrap();
    let lib = Library::load(repo().join("defs")).unwrap();
    let patch = lib.patch("nissan-9gc4b-8gear").expect("the D-N5 patch").clone();
    let patched = patina_cal::Registry::new().apply_patch(&patch, &stock).expect("applies").image;
    let e = Engine::new(lib, patina_vendor::behaviors(&[&patina_nissan::Nissan]), None).unwrap();
    e.diagnostics().register_adapter(patina_virtual::lockstep::adapter_kind());
    e.flash().register(|m| patina_vendor::Vendor::flash(&patina_nissan::Nissan, m));
    let mut c = connect(&e);
    let dir = scratch("9gc4b");
    let uri = format!("lockstep:{}?mode=normal", stock_path.display());
    let (bad, msg) = tool(&e, &mut c, "connect_vehicle", json!({ "channel": uri }));
    assert!(!bad, "{msg}");

    let t = std::time::Instant::now();
    let (bad, r) = tool(&e, &mut c, "read_controller", json!({ "channel": uri, "image": dir.join("read.bin") }));
    assert!(!bad, "{r}");
    assert_eq!(r["controller"], "nissan-ecm-vk56de-armada-2011");
    assert_eq!(std::fs::read(dir.join("read.bin")).unwrap(), stock, "the read is the stock image");
    eprintln!("read in {:.0} s", t.elapsed().as_secs_f64());

    let img = dir.join("9GC4B-D-N5.bin");
    std::fs::write(&img, &patched).unwrap();
    let (bad, plan) = tool(
        &e,
        &mut c,
        "prepare_write",
        json!({ "role": "ecm", "summary": "D-N5: the ECM decodes 8 gears", "prediction": "with the 8HP in 8th the ECM reads gear 8", "image": img, "backup": dir.join("backup.bin") }),
    );
    assert!(!bad, "{plan}");
    assert_eq!(plan["method"], "nissan-ncs-can");
    let mut args = json!({});
    for k in ["plan", "role", "summary", "prediction", "controller", "method", "channel", "image", "image_sha256", "backup"] {
        args[k] = plan[k].clone();
    }
    let t = std::time::Instant::now();
    let (bad, done) = tool(&e, &mut c, "write_controller", args);
    assert!(!bad, "{done}");
    eprintln!("written and read back in {:.0} s: {done}", t.elapsed().as_secs_f64());
    assert_eq!(std::fs::read(dir.join("backup.bin")).unwrap(), stock);
    assert!(done["kept_differences"].as_u64().unwrap() > 0);
    assert_eq!(done["image_sha256"], patina_cal::sha256_hex(&patched));

    // Once restarted, the controller holds the patched image.
    let (bad, r) = tool(&e, &mut c, "read_controller", json!({ "channel": uri, "image": dir.join("after.bin") }));
    assert!(!bad, "{r}");
    let after = std::fs::read(dir.join("after.bin")).unwrap();
    let flash = e.library.controller("nissan-ecm-vk56de-armada-2011").unwrap().flash.clone().unwrap();
    for (a, (x, y)) in after.iter().zip(&patched).enumerate() {
        assert!(x == y || flash.is_kept(a as u64), "{a:#x}: {x:02x} read, {y:02x} written");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
