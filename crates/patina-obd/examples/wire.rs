//! Read live OBD-II data over any CAN channel, as a scan tool on the car's connector.
//!
//! `cargo run -p patina-obd --example wire -- "tcp:127.0.0.1:35000?mode=normal" [SECONDS]`
//!
//! With patina-bench running, `tcp:` reaches the virtual car the way `slcan:COM5?mode=normal`
//! reaches a truck: nothing but CAN frames on a wire. Lists the supported mode-01 PIDs, then
//! the stored and pending trouble codes, then reads engine speed, coolant, intake air, throttle, pedal, battery and spark advance once a
//! second.

use std::time::{Duration, Instant};

use patina_obd::Obd;
use patina_transport::Registry;

fn main() {
    let mut args = std::env::args().skip(1);
    let uri = args.next().expect("a channel URI, e.g. tcp:127.0.0.1:35000?mode=normal");
    let secs: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(5);
    // PIDs to read (hex, comma-separated), else engine speed, coolant, intake air, throttle,
    // pedal, battery, spark advance and baro.
    let pids: Vec<u8> = args
        .next()
        .map_or_else(|| vec![0x0C, 0x05, 0x0F, 0x11, 0x49, 0x42, 0x0E, 0x33], |s| s.split(',').filter_map(|p| u8::from_str_radix(p.trim(), 16).ok()).collect());
    let ch = Registry::with_builtin().open_can(&uri).unwrap_or_else(|e| panic!("{uri}: {e}"));
    let info = ch.info().clone();
    println!("{} {} ({})", info.adapter, info.port, info.settings);
    let mut obd = Obd::new(ch);
    match obd.supported_pids() {
        Ok(p) => println!("supported mode-01 PIDs ({}): {}", p.len(), patina_core::hex::spaced(&p)),
        Err(e) => println!("supported PIDs: {e}"),
    }
    if let Ok(r) = obd.readiness() {
        println!("MIL {} · {} DTCs", if r.mil { "ON" } else { "off" }, r.dtc_count);
    }
    for (service, what) in [(0x03, "stored"), (0x07, "pending")] {
        match obd.read_dtcs(service) {
            Ok(d) => println!("{what} codes: {}", d.iter().map(|c| c.code.clone()).collect::<Vec<_>>().join(" ")),
            Err(e) => println!("{what} codes: {e}"),
        }
    }
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(secs) {
        let line: Vec<String> = pids
            .iter()
            .map(|&pid| match obd.read_pid(pid) {
                Ok(r) => format!("{} {:.1} {}", r.name, r.value, r.unit),
                Err(e) => format!("{pid:02X}: {e}"),
            })
            .collect();
        println!("{:5.1} s  {}", t0.elapsed().as_secs_f64(), line.join(" | "));
        std::thread::sleep(Duration::from_millis(1000));
    }
}
