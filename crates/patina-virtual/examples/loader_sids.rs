//! Probe whether the 9GC4B's CAN boot loader dispatches the npkern-style kernel-upload SIDs —
//! `34 80` (requestDownload to RAM), `36` (transferData), `37`, and `BF` (the RAM-jump) — plus
//! `23` (read memory). These are the primitive a read kernel needs to be delivered over the wire.
//! The emulator runs the *real* loader firmware, so its answer is authoritative: `7F .. 11`
//! (serviceNotSupported) means the SID is absent; anything else means the loader handles it.
//!
//! `cargo run -p patina-virtual --example loader_sids [-- PATH_TO_9GC4B.bin]`

use std::time::Duration;

use patina_obd::isotp;
use patina_transport::{CanChannel, CanConfig};
use patina_virtual::Lockstep;

const REQ: u32 = 0x7e0;
const RESP: u32 = 0x7e8;

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(" ")
}

fn nrc(c: u8) -> &'static str {
    match c {
        0x11 => "serviceNotSupported — SID ABSENT",
        0x12 => "subFunctionNotSupported",
        0x22 => "conditionsNotCorrect",
        0x31 => "requestOutOfRange",
        0x33 => "securityAccessDenied — SID EXISTS, locked",
        0x7e => "serviceNotSupportedInActiveSession",
        _ => "?",
    }
}

/// Send one request, wait through 7F xx 78 (response pending), return a readable answer.
fn ask(ch: &mut dyn CanChannel, req: &[u8]) -> String {
    if let Err(e) = isotp::send_with_flow(ch, REQ, RESP, req, Duration::from_secs(1)) {
        return format!("send error: {e}");
    }
    let deadline = ch.now() + Duration::from_secs(2);
    loop {
        let left = deadline.saturating_duration_since(ch.now());
        if left.is_zero() {
            return "- (no answer)".into();
        }
        match isotp::recv(ch, RESP, REQ, left) {
            Ok(r) => match r.as_slice() {
                [0x7f, _, 0x78, ..] => continue,
                [0x7f, s, c, ..] => return format!("7F {s:02X} {c:02X}  <- {}", nrc(*c)),
                _ => return format!("{}  (positive)", hex(&r)),
            },
            Err(e) => return format!("recv error: {e}"),
        }
    }
}

fn probe_set(ch: &mut dyn CanChannel, label: &str) {
    println!("\n--- {label} ---");
    let mut block36 = vec![0x36u8, 0x00, 0x00, 0x20];
    block36.extend_from_slice(&[0u8; 32]);
    let probes: Vec<(&str, Vec<u8>)> = vec![
        ("34 80  requestDownload->RAM (npkern)", vec![0x34, 0x80]),
        ("34 00  requestDownload", vec![0x34, 0x00]),
        ("36 ..  transferData (32B)", block36),
        ("37 00 00  transferExit", vec![0x37, 0x00, 0x00]),
        ("BF 00  RAMjumpCheck (npkern)", vec![0xbf, 0x00]),
        ("23 ..  readMemoryByAddress", vec![0x23, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04]),
        ("3E 00  testerPresent", vec![0x3e, 0x00]),
    ];
    for (name, req) in &probes {
        println!("  {name:38} [{}] -> {}", hex(req), ask(ch, req));
    }
}

fn main() {
    let lib = patina_defs::Library::load_default().expect("defs");
    let image = match std::env::args().skip(1).find(|a| !a.starts_with("--")) {
        Some(p) => std::fs::read(&p).expect("image"),
        None => {
            let p = patina_re::rig::find_image(&lib, "9GC4B").expect("a 9GC4B image in a project's images/");
            std::fs::read(p).expect("image")
        }
    };
    let mut ch = Lockstep::start(image, "9GC4B", CanConfig::normal(500_000)).expect("lockstep");
    ch.idle(3000.0).expect("boot");

    println!("application, key on:");
    println!("  10 85                 -> {}", ask(&mut ch, &[0x10, 0x85]));
    println!("  27 81 (-> loader/seed) -> {}", ask(&mut ch, &[0x27, 0x81]));

    probe_set(&mut ch, "loader, LOCKED (before key)");

    println!("\n  27 82 00 00 00 00 (erased slots accept any key) -> {}", ask(&mut ch, &[0x27, 0x82, 0, 0, 0, 0]));

    probe_set(&mut ch, "loader, UNLOCKED (after key)");
}
