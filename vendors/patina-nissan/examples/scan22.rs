//! Scan UDS mode-22 DIDs to see whether any enhanced data identifiers answer, or the service
//! is rejected wholesale.
//!
//! `cargo run -p patina-nissan --example scan22 -- ROM [START END]`

use std::{collections::BTreeMap, time::Duration};

use patina_obd::isotp;
use patina_transport::{CanChannel, CanConfig};
use patina_virtual::SimChannel;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rom = std::fs::read(&args[0]).expect("read rom");
    let start = args.get(1).map_or(0x0000, |s| u16::from_str_radix(s, 16).unwrap());
    let end = args.get(2).map_or(0x20ff, |s| u16::from_str_radix(s, 16).unwrap());

    let mut ch = SimChannel::start(rom, "scan22", CanConfig::normal(500_000));
    std::thread::sleep(Duration::from_secs(3));

    let mut positive = Vec::new();
    let mut nrc: BTreeMap<u8, u32> = BTreeMap::new();
    for did in start..=end {
        // Keep the Nissan enhanced session (10 C0) open; it persists a few seconds.
        if did % 20 == 0 {
            let _ = isotp::send(&mut ch, 0x7e0, &[0x10, 0xc0]);
            let _ = isotp::recv(&mut ch, 0x7e8, 0x7e0, Duration::from_millis(250));
        }
        let req = [0x22, (did >> 8) as u8, did as u8];
        if isotp::send(&mut ch, 0x7e0, &req).is_err() {
            break;
        }
        match isotp::recv(&mut ch, 0x7e8, 0x7e0, Duration::from_millis(120)) {
            Ok(r) if r.first() == Some(&0x62) => {
                positive.push((did, r[3..].to_vec()));
                println!("DID {did:04X}: {}", patina_core::hex::spaced(&r[3..]));
            }
            Ok(r) if r.first() == Some(&0x7f) => *nrc.entry(r.get(2).copied().unwrap_or(0)).or_default() += 1,
            Ok(_) => {}
            Err(_) => {}
        }
    }
    println!("\nscanned {:04X}..={:04X}: {} positive", start, end, positive.len());
    for (code, n) in &nrc {
        println!("  NRC {code:02X}: {n} DIDs");
    }
    ch.close().ok();
}
