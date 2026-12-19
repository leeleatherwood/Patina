//! Drive the OBD client against the virtual vehicle (the real ROM).
//!
//! `cargo run -p patina-virtual --example live -- ROM`
//!
//! Discovers the supported mode-01 PIDs, then reads and decodes a live snapshot — the same
//! client that will run against a CANable on the car.

use std::time::Duration;

use patina_obd::Obd;
use patina_transport::CanConfig;
use patina_virtual::SimChannel;

fn main() {
    let rom = std::fs::read(std::env::args().nth(1).expect("rom path")).expect("read rom");
    let ch = SimChannel::start(rom, "live-demo", CanConfig::normal(500_000));
    let mut obd = Obd::new(Box::new(ch));

    // Let the engine crank and catch.
    std::thread::sleep(Duration::from_secs(3));

    match obd.supported_pids() {
        Ok(pids) => {
            println!("supported mode-01 PIDs ({}): {}", pids.len(), patina_core::hex::spaced(&pids));
            println!("\nlive snapshot:");
            for pid in pids {
                match obd.read_pid(pid) {
                    Ok(r) if !r.value.is_nan() => println!("  {:<20} {:>8.1} {}", r.name, r.value, r.unit),
                    Ok(r) => println!("  PID {pid:02X} (unknown)    raw {:02X?}", r.raw),
                    Err(e) => println!("  PID {pid:02X}: {e}"),
                }
            }
        }
        Err(e) => println!("could not read supported PIDs: {e}"),
    }

    if let Ok(r) = obd.readiness() {
        println!("\nreadiness: MIL {} · {} DTCs", if r.mil { "ON" } else { "off" }, r.dtc_count);
        for m in r.monitors.iter().filter(|m| m.supported) {
            println!("  {:<22} {}", m.name, if m.complete { "ready" } else { "NOT ready" });
        }
    }

    match obd.freeze_frame(0) {
        Ok(ff) => {
            println!("\nfreeze frame (triggered by {}):", ff.dtc.map_or("—".into(), |d| d.code));
            for r in ff.readings {
                if !r.value.is_nan() {
                    println!("  {:<20} {:>8.1} {}", r.name, r.value, r.unit);
                }
            }
        }
        Err(e) => println!("\nno freeze frame: {e}"),
    }
}
