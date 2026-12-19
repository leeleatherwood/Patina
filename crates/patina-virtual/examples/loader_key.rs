//! What the real NCS-family loader firmware does with a WRONG `27 82` key — the risk behind
//! sending a key blind. Run against the 9GC4B's real loader in the emulator.
//!
//! Case 1: stock image (key slots erased, FF) — expect ANY key accepted, no lockout.
//! Case 2: a key slot poked to a programmed value — send WRONG keys repeatedly and watch for a
//! rejection code, an attempt counter, a time delay, or the loader going unresponsive.
//!
//! The TCM is Jatco firmware we do not have, but it answers `27 81` in the NCS style, so this is
//! the closest authoritative proxy for its likely behaviour.
//!
//! `cargo run -p patina-virtual --example loader_key [-- PATH_TO_9GC4B.bin]`

use std::time::Duration;

use patina_obd::isotp;
use patina_transport::{CanChannel, CanConfig};
use patina_virtual::Lockstep;

const REQ: u32 = 0x7e0;
const RESP: u32 = 0x7e8;

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(" ")
}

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
                _ => return hex(&r),
            },
            Err(e) => return format!("recv error: {e}"),
        }
    }
}

fn image() -> Vec<u8> {
    let lib = patina_defs::Library::load_default().expect("defs");
    match std::env::args().skip(1).find(|a| !a.starts_with("--")) {
        Some(p) => std::fs::read(p).expect("image"),
        None => std::fs::read(patina_re::rig::find_image(&lib, "9GC4B").expect("a 9GC4B image in a project's images/")).expect("image"),
    }
}

fn enter_loader(ch: &mut dyn CanChannel) {
    println!("  10 85 -> {}", ask(ch, &[0x10, 0x85]));
    println!("  27 81 -> {}", ask(ch, &[0x27, 0x81]));
}

/// One attempt: fresh seed, then a key; print both answers.
fn attempt(ch: &mut dyn CanChannel, n: usize, key: [u8; 4]) {
    let seed = ask(ch, &[0x27, 0x81]);
    let mut req = vec![0x27u8, 0x82];
    req.extend_from_slice(&key);
    let resp = ask(ch, &req);
    println!("  attempt {n}: seed {seed:<22} key {} -> {resp}", hex(&key));
}

fn main() {
    println!("=== CASE 1: stock image, key slots erased (FF) — any key should be accepted ===");
    {
        let mut ch = Lockstep::start(image(), "9GC4B", CanConfig::normal(500_000)).expect("lockstep");
        ch.idle(3000.0).expect("boot");
        enter_loader(&mut ch);
        for (n, k) in [[0, 0, 0, 0], [0x11, 0x11, 0x11, 0x11], [0xDE, 0xAD, 0xBE, 0xEF]].into_iter().enumerate() {
            attempt(&mut ch, n + 1, k);
        }
    }

    println!("\n=== CASE 2: key slot 0x6280 poked to 0x1234 (programmed) — WRONG keys ===");
    {
        let mut ch = Lockstep::start(image(), "9GC4B", CanConfig::normal(500_000)).expect("lockstep");
        ch.idle(3000.0).expect("boot");
        ch.with(move |sim| sim.machine.set_memory(0x6280, &[0x12, 0x34])).expect("poke slot");
        enter_loader(&mut ch);
        let wrong = [[0, 0, 0, 0], [1, 1, 1, 1], [2, 2, 2, 2], [3, 3, 3, 3], [4, 4, 4, 4], [5, 5, 5, 5]];
        for (n, k) in wrong.into_iter().enumerate() {
            attempt(&mut ch, n + 1, k);
        }
        println!("  liveness after {} wrong keys: 10 85 -> {}", wrong.len(), ask(&mut ch, &[0x10, 0x85]));
        println!("  liveness:                      27 81 -> {}", ask(&mut ch, &[0x27, 0x81]));
    }
}
