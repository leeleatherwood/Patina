//! Probe a Nissan ECM's reprogramming services on the virtual car: memory reads (`10 C0`,
//! `10 FB`, `23`), then the loader hand-off (`10 85`, `27 81`) and the unlock (`27 82`).
//!
//! `cargo run --release --bin ncs_probe -- IMAGE`

use std::time::Duration;

use patina_obd::{Module, isotp};
use patina_transport::CanConfig;
use patina_virtual::SimChannel;
use vk56de_8hp_scripts::hex;

fn main() {
    let path = std::env::args().nth(1).expect("image path");
    let rom = std::fs::read(&path).expect("read image");
    let mut ch = SimChannel::key_on(rom.clone(), "ncs", CanConfig::normal(500_000));
    std::thread::sleep(Duration::from_secs(3));
    // The ECM: physical requests to 7E0, its answers on 7E8. Raw ISO-TP rather than
    // `Obd::request`, which drops leftover frames before each request and skips answers that
    // do not echo it: this probe prints whatever comes back, late answers included.
    let ecm = Module::new(0).expect("module 0");
    let mut ask = |req: &[u8], wait: u64| -> Option<Vec<u8>> {
        isotp::send(&mut ch, ecm.request_id(), req).ok()?;
        let r = isotp::recv(&mut ch, ecm.response_id(), ecm.request_id(), Duration::from_millis(wait)).ok();
        println!("{:<28} -> {}", hex(req), r.as_deref().map(hex).unwrap_or_else(|| "(nothing)".into()));
        r
    };
    ask(&[0x10, 0xc0], 700);
    ask(&[0x10, 0xfb], 700);
    for addr in [0x7000u32, 0x5fe0, 0x8080, 0x20000] {
        if let Some(r) = ask(&[0x23, (addr >> 24) as u8, (addr >> 16) as u8, (addr >> 8) as u8, addr as u8, 0, 0x10], 700) {
            let a = addr as usize;
            println!("    image: {}  {}", hex(&rom[a..a + 16]), if r.get(1..17) == Some(&rom[a..a + 16]) { "same" } else { "DIFFERENT" });
        }
    }
    // The application's `27 81` conditions (0xE9D60) and the cal limit 0x8C96.
    for (addr, n) in [(0xffff47bcu32, 1u8), (0xffff267b, 1), (0xffff11e1, 1), (0xffff260a, 1), (0xffff2672, 1), (0xffffb89c, 4), (0x8c96, 1), (0xffff4050, 4)] {
        ask(&[0x23, (addr >> 24) as u8, (addr >> 16) as u8, (addr >> 8) as u8, addr as u8, 0, n], 700);
    }
    ask(&[0x10, 0x81], 700);
    ask(&[0x10, 0x85], 700);
    ask(&[0x27, 0x81], 2000);
    ask(&[0x27, 0x82, 0x11, 0x22, 0x33, 0x44], 2000);
    ask(&[0x3e, 0x00], 700);
}
