//! Drive the virtual car as fast as the emulator goes (not paced to the clock): an image on
//! its rig with a vehicle's buses, the selector, brake and pedal on a schedule. A command line
//! over [`patina_virtual::session::Session`], which the engine's MCP tools also drive.
//!
//! `cargo run --release -p patina-virtual --example drive -- IMAGE [key=value ...]`
//!
//! - `vehicle=ID` (default `nissan-armada-2011`; `none` for the controller alone);
//! - `pedal=P@MS,...`, `brake=B@MS,...` (0–1), `range=P|R|N|D@MS,...`, `grade=G@MS,...`
//!   (road grade, rise over run, negative downhill): from each time on;
//! - `speed=KMH@MS,...`: from each time on, the pedal holds the vehicle at that road speed
//!   (a simple driver: proportional + integral, every 100 ms); a negative speed hands the
//!   pedal back to `pedal=`;
//! - `ms=N` (default 20000), `every=N` (print every N ms, default 500), `coolant=C@MS,...`,
//!   `intake=C@MS,...` (°C), `leak=MM2@MS,...` (a leak in the EVAP system, mm²);
//! - `state=DIR`: start from the EEPROM / RAM kept there; `save=DIR`: at the end turn the key
//!   off, let the ECM finish its after-run (up to 60 s, or `after`) and keep its EEPROM / RAM
//!   there; `after=MS`: at the end turn the key off and run the after-run up to that long,
//!   a line every `every` ms (the EVAP system, the records with `records`);
//! - `dump=FILE@MS` (repeatable): the RAM (0xFFFF0000–0xFFFFBFFF) at the first line at or
//!   after that time, to a file;
//! - `pin=DR:MASK:LEVEL@MS` (repeatable, hex): from that time on, hold port input bits
//!   (data register, bits, their levels), as a switch wired to them would;
//! - `readiness`: on each line ask the ECM for its monitors over OBD (mode 01 PID 01 on the
//!   diagnostic bus, as a scan tool does) and show those not complete (asking this often
//!   holds up some of the 9GC4B's tests: its EVAP leak test starts later and stops early);
//!   `scan`: ask once, at the end of the drive: the monitors, stored and pending codes;
//! - `watch=ADDR[:SIZE]` (repeatable): RAM (or an on-chip register) shown on each line; `frames=ID` (repeatable, hex):
//!   the last data of that message on the buses; `writes=ADDR` (repeatable): after each line,
//!   every instruction that wrote it in that interval and the last value it wrote;
//!   `stop=ADDR` (repeatable): after each line, the registers the last time it was reached.
//! - `gear_report=true|virtual:N`: how the vehicle's transmission reports gears (default: as
//!   its definition says);
//! - `records`: the fault records as they change, with their codes (the software
//!   definition's `faults`);
//! - `pins`: after each line, the output pins that changed in the interval (not the
//!   injectors' and coils'): a busy one as its changes and share of time high, a quiet one
//!   as each change; `outputs=REG[:MASK]` (repeatable, hex): also log those bits of a port
//!   data register as pins (named `F754.2`); `spi`: the shift registers' latched commands when they change.

use patina_defs::Library;
use patina_re::{Image, rig::EcuState};
use patina_sim::Range;
use patina_virtual::session::{Line, Schedule, Session};

fn num(s: &str) -> u32 {
    u32::from_str_radix(s.trim_start_matches("0x"), 16).expect("hex")
}

/// `V@MS,V@MS,...` as (from ms, value).
fn schedule<T>(v: &str, parse: impl Fn(&str) -> T) -> Vec<(f64, T)> {
    v.split(',')
        .map(|p| {
            let (x, t) = p.split_once('@').unwrap_or((p, "0"));
            (t.parse().expect("ms"), parse(x))
        })
        .collect()
}

/// The schedule with its times moved `by` ms earlier (for a run starting at `by`).
fn shifted(s: &Schedule, by: f64) -> Schedule {
    fn sh<T: Copy>(v: &[(f64, T)], by: f64) -> Vec<(f64, T)> {
        v.iter().map(|&(t, x)| (t - by, x)).collect()
    }
    Schedule {
        pedal: sh(&s.pedal, by),
        brake: sh(&s.brake, by),
        range: sh(&s.range, by),
        grade: sh(&s.grade, by),
        speed_kmh: sh(&s.speed_kmh, by),
        coolant_c: sh(&s.coolant_c, by),
        intake_c: sh(&s.intake_c, by),
        evap_leak_mm2: sh(&s.evap_leak_mm2, by),
        pins: s.pins.iter().map(|&(t, a, b, c)| (t - by, a, b, c)).collect(),
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let image = Image::new(std::fs::read(&a[0]).expect("image"));
    let lib = Library::load_default().expect("defs");
    let (mut ms, mut every): (f64, f64) = (20000.0, 500.0);
    let mut plan = Schedule {
        coolant_c: vec![(0.0, patina_re::plant::engine::Controls::WARM_COOLANT_C)],
        intake_c: vec![(0.0, patina_re::plant::engine::Controls::WARM_INTAKE_C)],
        ..Schedule::default()
    };
    let mut save: Option<String> = None;
    let mut after: Option<f64> = None;
    let mut readiness = false;
    let mut scan = false;
    let mut dumps: Vec<(f64, String)> = Vec::new();
    let mut vehicle_id = "nissan-armada-2011".to_string();
    let mut state = EcuState::default();
    let mut watch: Vec<(u32, u8)> = Vec::new();
    let mut records = false;
    let mut show_pins = false;
    let mut show_spi = false;
    let mut frames: Vec<u16> = Vec::new();
    let mut writes: Vec<u32> = Vec::new();
    let mut outputs: Vec<(u32, u16)> = Vec::new();
    let mut stops: Vec<u32> = Vec::new();
    let mut gear_report = None;
    for kv in &a[1..] {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        match k {
            "vehicle" => vehicle_id = v.to_string(),
            "pedal" => plan.pedal = schedule(v, |x| x.parse().expect("pedal")),
            "brake" => plan.brake = schedule(v, |x| x.parse().expect("brake")),
            "grade" => plan.grade = schedule(v, |x| x.parse().expect("grade")),
            "range" => {
                plan.range = schedule(v, |x| match x {
                    "R" => Range::Reverse,
                    "N" => Range::Neutral,
                    "D" => Range::Drive,
                    _ => Range::Park,
                })
            }
            "ms" => ms = v.parse().expect("ms"),
            "every" => every = v.parse().expect("every"),
            "coolant" => plan.coolant_c = schedule(v, |x| x.parse().expect("coolant")),
            "intake" => plan.intake_c = schedule(v, |x| x.parse().expect("intake")),
            "leak" => plan.evap_leak_mm2 = schedule(v, |x| x.parse().expect("leak")),
            "save" => save = Some(v.to_string()),
            "after" => after = Some(v.parse().expect("after=MS")),
            "readiness" => readiness = true,
            "scan" => scan = true,
            "speed" => plan.speed_kmh = schedule(v, |x| x.parse().expect("speed")),
            "dump" => {
                let (file, at) = v.split_once('@').expect("dump=FILE@MS");
                dumps.push((at.parse().expect("ms"), file.to_string()));
            }
            "pin" => {
                let (spec, from) = v.split_once('@').unwrap_or((v, "0"));
                let f: Vec<u32> = spec.split(':').map(num).collect();
                plan.pins.push((from.parse().expect("ms"), f[0], f[1] as u16, f[2] as u16));
            }
            "state" => state = EcuState::load(std::path::Path::new(v)).expect("state"),
            "watch" => watch.push(match v.split_once(':') {
                Some((a, n)) => (num(a), n.parse().expect("size")),
                None => (num(v), 1),
            }),
            "records" => records = true,
            "pins" => show_pins = true,
            "spi" => show_spi = true,
            "gear_report" => {
                gear_report = Some(match v {
                    "true" => patina_core::GearReport::True,
                    _ => patina_core::GearReport::Virtual { cap: v.trim_start_matches("virtual:").parse().expect("virtual:N") },
                })
            }
            "frames" => frames.push(num(v) as u16),
            "writes" => writes.push(num(v)),
            "stop" => stops.push(num(v)),
            "outputs" => {
                let (r, m) = v.split_once(':').unwrap_or((v, "ffff"));
                outputs.push((num(r), num(m) as u16));
            }
            _ => panic!("unknown {k}"),
        }
    }
    let vehicle = (vehicle_id != "none").then_some(vehicle_id.as_str());
    let mut s = Session::open(&lib, &patina_vendor::behaviors(&[&patina_nissan::Nissan]), image, vehicle, &state, gear_report).expect("session");
    s.probes.watch = watch.clone();
    s.probes.records = records;
    s.probes.pins = show_pins;
    s.sim.chip.borrow_mut().outputs.extend(outputs.iter().copied());
    for &w in &writes {
        s.watch_writes(w);
    }
    for &pc in &stops {
        s.stop_at(pc);
    }
    print!("    ms    rpm  pedal  plate  duty  lambda   adv   air  load  ");
    for (w, n) in &watch {
        print!(" {:>w$x}", w & 0xffff, w = 2 * usize::from(*n) + 2);
    }
    println!("  transmission");
    let mut spi_last: Vec<Vec<u8>> = Vec::new();
    let mut asked = 0u8;
    let mut t = 0.0;
    while t < ms {
        let chunk = every.min(ms - t);
        let lines = match s.run(chunk, chunk, &shifted(&plan, t)) {
            Ok(l) => l,
            Err(e) => {
                println!("stopped: {e}");
                return;
            }
        };
        t += chunk;
        for l in &lines {
            print_line(&s, l, &frames);
        }
        for (at, file) in &dumps {
            if *at <= t && *at > t - chunk {
                std::fs::write(file, s.dump(0xffff_0000, 0xc000)).expect("dump");
            }
        }
        if readiness {
            // The monitors, the stored codes and the pending codes in turn, one a line.
            let shown = match asked {
                0 => s.monitors().map(|m| {
                    m.map(|m| {
                        format!(
                            "readiness: MIL {} · {} codes · {}",
                            if m.mil { "on" } else { "off" },
                            m.codes,
                            if m.not_ready.is_empty() { "all ready".into() } else { format!("not ready: {}", m.not_ready.join(", ")) }
                        )
                    })
                }),
                k => s.codes(if k == 1 { 0x03 } else { 0x07 }).map(|c| {
                    let kind = if k == 1 { "stored" } else { "pending" };
                    c.into_iter().find(|(id, _)| *id == 0x7e8).map(|(_, c)| format!("{kind} codes: {}", if c.is_empty() { "none".into() } else { c.join(" ") }))
                }),
            };
            match shown {
                Ok(Some(text)) => println!("        {text}"),
                Ok(None) => {}
                Err(e) => println!("        OBD: {e}"),
            }
            asked = (asked + 1) % 3;
        }
        if show_spi {
            let chip = s.sim.chip.borrow();
            let now: Vec<Vec<u8>> = chip.spi.iter().filter_map(|w| w.device.last_command().map(|c| c.to_vec())).collect();
            for (k, c) in now.iter().enumerate() {
                if spi_last.get(k) != Some(c) {
                    println!("        spi {k}: {}", patina_core::hex::spaced(c));
                }
            }
            spi_last = now;
        }
    }
    if scan {
        match s.monitors() {
            Ok(Some(m)) => println!(
                "readiness: MIL {} · {} codes · {}",
                if m.mil { "on" } else { "off" },
                m.codes,
                if m.not_ready.is_empty() { "all ready".into() } else { format!("not ready: {}", m.not_ready.join(", ")) }
            ),
            Ok(None) => println!("readiness: no answer"),
            Err(e) => println!("readiness: {e}"),
        }
        for (mode, kind) in [(0x03, "stored"), (0x07, "pending")] {
            match s.codes(mode) {
                Ok(c) => {
                    for (id, c) in c {
                        println!("{kind} codes ({id:03X}): {}", if c.is_empty() { "none".into() } else { c.join(" ") });
                    }
                }
                Err(e) => println!("{kind} codes: {e}"),
            }
        }
    }
    if let Some(limit) = after {
        // The after-run, a line at a time: the ECM's tests with the engine stopped.
        s.sim.key_off();
        let mut seen = s.read_records();
        let mut t = 0.0;
        while t < limit && s.sim.power_off_ms.is_none() {
            if let Some(stop) = s.sim.run_powered(patina_re::sh::sh7058::board::cycles(every.min(limit - t))) {
                println!("stopped in the after-run: {stop:?}");
                return;
            }
            t += every;
            let e = s.sim.engine.as_ref().expect("engine");
            print!("{:6.0} key off {:5.1} s  rpm {:4.0}", s.ms(), t / 1000.0, e.rpm);
            if let Some((kpa, purge, vent)) = e.evap() {
                print!("  evap {kpa:6.2} kPa purge {:3.0}% vent {:3.0}%", purge * 100.0, vent * 100.0);
            }
            println!();
            if records {
                let now = s.read_records();
                for (k, (a, b)) in seen.iter().zip(&now).enumerate().filter(|(_, (a, b))| a != b) {
                    println!("        record {k} ({k:#x}): {a:06x} -> {b:06x}");
                }
                seen = now;
            }
        }
        match s.sim.power_off_ms {
            Some(ms) => println!("powered down at {:.1} s", ms / 1000.0),
            None => println!("still powered after {:.0} s", limit / 1000.0),
        }
    }
    if let Some(dir) = save {
        match s.key_off(after.map_or(60_000.0, |_| 0.0)) {
            Ok(off) => {
                s.state().save(std::path::Path::new(&dir)).expect("save");
                let off = off.map_or("still powered after 60 s".to_string(), |ms| format!("powered down at {:.1} s", ms / 1000.0));
                println!("key off: {off}; state saved to {dir}");
            }
            Err(e) => println!("{e}"),
        }
    }
}

fn print_line(s: &Session, l: &Line, frames: &[u16]) {
    print!(
        "{:6.0} {:6.0}  {:4.2}  {:5.3} {:+5.2}  {:6.2} {:5.1} {:5.0} {:5.0}  ",
        l.ms,
        l.rpm,
        l.pedal,
        l.plate,
        l.throttle_duty,
        // A fuel cut's exhaust (air and a trace of fuel from the port film) as "lean".
        l.lambda.map_or(f64::NAN, |x| x.min(99.99)),
        l.advance.unwrap_or(f64::NAN),
        l.air_mg.unwrap_or(f64::NAN),
        l.load_nm
    );
    for w in &l.watch {
        print!("   {:0w$x}", w.value, w = 2 * usize::from(w.size));
    }
    if !l.cams.is_empty() {
        print!("  cams {}", l.cams.iter().map(|(c, d)| format!("{c:4.1}° {:2.0}%", d * 100.0)).collect::<Vec<_>>().join(" / "));
    }
    if !l.o2_stored.is_empty() {
        print!("  O2 stored {}", l.o2_stored.iter().map(|m| format!("{m:3.0}")).collect::<Vec<_>>().join("/"));
    }
    if let Some((kpa, purge, vent)) = l.evap {
        print!("  evap {kpa:6.2} kPa purge {:3.0}% vent {:3.0}%", purge * 100.0, vent * 100.0);
    }
    for id in frames {
        let last = s.buses.iter().find_map(|b| b.borrow().view().traffic.get(id).map(|t| t.last.clone())).unwrap_or_default();
        print!("  {id:03x}:{}", patina_core::hex::compact(&last));
    }
    println!("  {}", l.nodes.join(" | "));
    for st in &l.stops {
        println!("        at {:#07x}: {:x?} pr {:#07x}", st.pc, st.r, st.pr);
    }
    for w in &l.writes {
        println!("        {:#010x} <- {:#x} at {:#07x}", w.address, w.value, w.pc);
    }
    for p in &l.pins {
        if p.changes > 4 {
            println!("        pin {}: {} changes, high {:.1} %", p.pin, p.changes, 100.0 * p.high_share);
        } else {
            let ev: Vec<String> = p.first.iter().map(|(ms, h)| format!("{} at {ms:.1} ms", if *h { "high" } else { "low" })).collect();
            println!("        pin {}: {}", p.pin, ev.join(", "));
        }
    }
    for r in &l.records {
        println!("        record {} ({:#x}) {}: {:06x} -> {:06x}", r.record, r.record, r.code.as_deref().unwrap_or("?"), r.from, r.to);
    }
}
