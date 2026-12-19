//! Probe which diagnostic services the controller answers, and on which address.
//!
//! `cargo run -p patina-nissan --example services -- ROM`

use std::time::Duration;

use patina_obd::isotp;
use patina_transport::{CanChannel, CanConfig};
use patina_virtual::SimChannel;

fn main() {
    let rom = std::fs::read(std::env::args().nth(1).expect("rom path")).expect("read rom");
    let mut ch = SimChannel::start(rom, "probe", CanConfig::normal(500_000));
    std::thread::sleep(Duration::from_secs(3));

    // (label, request-id, payload). 0x7DF functional, 0x7E0 physical to the first ECU.
    let tries: &[(&str, u32, &[u8])] = &[
        ("mode 01 PID 00 (supported)", 0x7df, &[0x01, 0x00]),
        ("mode 02 PID 00 frame 00 (FF supported)", 0x7df, &[0x02, 0x00, 0x00]),
        ("mode 02 PID 02 frame 00 (trigger DTC)", 0x7df, &[0x02, 0x02, 0x00]),
        ("mode 02 PID 0C frame 00 (frozen rpm)", 0x7df, &[0x02, 0x0c, 0x00]),
        ("mode 03 (stored DTCs)", 0x7df, &[0x03]),
        ("mode 07 (pending DTCs)", 0x7df, &[0x07]),
        ("mode 0A (permanent DTCs)", 0x7df, &[0x0a]),
        ("mode 09 PID 00 (info supported)", 0x7df, &[0x09, 0x00]),
        ("mode 09 PID 02 (VIN)", 0x7df, &[0x09, 0x02]),
        ("mode 09 PID 04 (CAL ID)", 0x7df, &[0x09, 0x04]),
        ("mode 09 PID 0A (ECU name)", 0x7df, &[0x09, 0x0a]),
        ("UDS 10 03 (extended session)", 0x7e0, &[0x10, 0x03]),
        ("UDS 22 F190 (VIN DID)", 0x7e0, &[0x22, 0xf1, 0x90]),
        ("UDS 22 1101", 0x7e0, &[0x22, 0x11, 0x01]),
        ("Nissan 21 01", 0x7e0, &[0x21, 0x01]),
        ("Nissan 21 0B", 0x7e0, &[0x21, 0x0b]),
        ("UDS 10 01 (default session)", 0x7e0, &[0x10, 0x01]),
        ("UDS 10 02 (programming)", 0x7e0, &[0x10, 0x02]),
        ("Nissan 10 85", 0x7e0, &[0x10, 0x85]),
        ("Nissan 10 C0", 0x7e0, &[0x10, 0xc0]),
        ("UDS 3E 00 (tester present)", 0x7e0, &[0x3e, 0x00]),
        ("UDS 27 01 (security seed)", 0x7e0, &[0x27, 0x01]),
        ("Nissan 1A 80 (read ECU id)", 0x7e0, &[0x1a, 0x80]),
        ("Nissan 1A 8B", 0x7e0, &[0x1a, 0x8b]),
        ("UDS 2F (io control)", 0x7e0, &[0x2f, 0x00, 0x00, 0x00]),
        // Try mode 22 right after opening sessions.
        ("10 85 then 22 1101", 0x7e0, &[0x22, 0x11, 0x01]),
    ];
    // Open a few sessions first so the last 22 probe sees any session state.
    let _ = isotp::send(&mut ch, 0x7e0, &[0x10, 0x85]);
    let _ = isotp::recv(&mut ch, 0x7e8, 0x7e0, std::time::Duration::from_millis(300));

    for (label, id, payload) in tries {
        if isotp::send(&mut ch, *id, payload).is_err() {
            println!("{label:<34} send failed");
            continue;
        }
        match isotp::recv(&mut ch, 0x7e8, 0x7e0, Duration::from_millis(700)) {
            Ok(resp) => {
                let kind = match resp.first() {
                    Some(0x7f) => format!("NEGATIVE (nrc {:02X})", resp.get(2).copied().unwrap_or(0)),
                    Some(s) => format!("OK (0x{s:02X})"),
                    None => "empty".into(),
                };
                println!("{label:<34} {kind}  {}", hex(&resp));
            }
            Err(e) => println!("{label:<34} {e}"),
        }
    }
    ch.close().ok();
}

fn hex(b: &[u8]) -> String {
    b.iter().take(32).map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(" ")
}
