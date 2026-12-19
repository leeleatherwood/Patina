//! Prove the virtual vehicle answers OBD-II through the ordinary CanChannel interface.
//!
//! `cargo run -p patina-virtual --example scan -- ROM [PID_HEX ...]`
//!
//! Sends mode-01 requests for the given PIDs (default 0C 05 11 0E 04) on 0x7DF and prints the
//! firmware's 0x7E8 replies. Nothing here touches the emulator directly — it is all raw CAN
//! over the same trait a CANable uses.

use std::time::Duration;

use patina_core::CanFrame;
use patina_transport::{CanChannel, CanConfig};
use patina_virtual::SimChannel;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rom = std::fs::read(&args[0]).expect("read rom");
    let pids: Vec<u8> = if args.len() > 1 {
        args[1..].iter().map(|s| u8::from_str_radix(s.trim_start_matches("0x"), 16).unwrap()).collect()
    } else {
        vec![0x0c, 0x05, 0x11, 0x0e, 0x04]
    };

    let mut ch = SimChannel::start(rom, "scan-demo", CanConfig::normal(500_000));

    // Let the engine crank and catch.
    println!("starting virtual vehicle; warming up...");
    let warm = std::time::Instant::now();
    while warm.elapsed() < Duration::from_secs(3) {
        let _ = ch.recv(Duration::from_millis(50)); // drain broadcast traffic
    }

    for &pid in &pids {
        // ISO-TP single frame: length 2, service 01, PID.
        let req = CanFrame::new(0x7df, &[0x02, 0x01, pid, 0, 0, 0, 0, 0]);
        ch.send(&req).expect("send");
        // Wait for the 0x7E8 positive response (0x41) for this PID.
        let deadline = std::time::Instant::now() + Duration::from_millis(800);
        let mut got = None;
        while std::time::Instant::now() < deadline {
            if let Ok(Some(r)) = ch.recv(Duration::from_millis(100)) {
                let d = r.frame.payload();
                if r.frame.id == 0x7e8 && d.len() >= 3 && d[1] == 0x41 && d[2] == pid {
                    got = Some(d.to_vec());
                    break;
                }
            }
        }
        match got {
            Some(d) => println!("PID {pid:02X}: {}  ({})", patina_core::hex::spaced(&d), decode(pid, &d[3..])),
            None => println!("PID {pid:02X}: no response"),
        }
    }
    ch.close().expect("close");
}

/// A few standard decodings, just to show the numbers are real.
fn decode(pid: u8, v: &[u8]) -> String {
    let a = v.first().copied().unwrap_or(0) as f64;
    let b = v.get(1).copied().unwrap_or(0) as f64;
    match pid {
        0x0c => format!("{:.0} rpm", (a * 256.0 + b) / 4.0),
        0x05 => format!("{} C coolant", a as i32 - 40),
        0x0f => format!("{} C intake", a as i32 - 40),
        0x11 => format!("{:.1} % throttle", a / 2.55),
        0x04 => format!("{:.1} % load", a / 2.55),
        0x0e => format!("{:.1} deg timing", a / 2.0 - 64.0),
        0x10 => format!("{:.2} g/s MAF", (a * 256.0 + b) / 100.0),
        _ => "raw".into(),
    }
}
