//! Watch the electronic throttle's control state while the engine runs and the pedal moves.
//!
//! `cargo run --release --bin throttle -- IMAGE [key=value ...]`
//!
//! - `hold=RPM`: turn the engine at a speed (a motoring dyno) instead of cranking it;
//! - `pedal=P@MS,P@MS,...`: the pedal (0–1) from each time on (default 0 throughout);
//!   `load=NM@MS,...`: a load on the crank the same way (a converter in gear, a dyno);
//! - `ms=N`: how long to run (default 6000); `every=N`: print every N ms (default 250);
//! - `state=DIR`: start from (and leave alone) the EEPROM / RAM kept there;
//! - `noholds`: leave the software's RAM holds off (the immobilizer then cuts the spark);
//! - `coolant=C`; `hold_ram=ADDR:MASK:VALUE` (repeatable; the RAM self-test passes it);
//!   `watch=ADDR[:SIZE]` (repeatable, shown each line; `nodefault` drops the default ones);
//!   `writes=ADDR` (repeatable): each change written to it, with the pc; `reads=ADDR`
//!   (repeatable): who reads and who writes it (a write of the same value too), counted
//!   per pc at the end;
//! - `records`: fault records as they change; `stop=ADDR` (repeatable): each time it is
//!   reached, the registers and the branches that led there;
//! - `keyoff=MS`: turn the key off then (the run ends when the board powers down);
//!   `save=DIR`: keep the EEPROM / RAM there at the end (the next run's `state=DIR`);
//! - `analog=CH:VOLTS` (repeatable): hold an analog input the engine does not drive;
//!   `CH.POS:VOLTS` one position of the board's multiplexer;
//!   `gps=G`: the injectors' flow instead of the engine definition's (a fuel error to correct);
//!   `dump=FILE`: the RAM (0xFFFF0000–0xFFFFBFFF) at the end.
//!
//! A research harness for the VK56DE ECM's 9GC4B: the default watches, the fault records
//! (0xFFFF6098, 3 bytes each; calibration pointers at 0x12F88) and the record search loop left
//! out of `stop`'s branches (0xB7A50) are that image's addresses (notes/KNOWLEDGE.md §2a).

use patina_re::{
    plant::engine::Controls,
    rig::{self, EcuState},
    sh::sh7058::board::{CPU_HZ, cycles},
};
use vk56de_8hp_scripts::{adc, image, ram, rig};

/// A hexadecimal address, with or without `0x`.
fn num(s: &str) -> u32 {
    u32::try_from(vk56de_8hp_scripts::num(s)).expect("32-bit hex")
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let image = image(&a[0]);
    let mut rig = rig(&image);
    let (mut hold, mut ms, mut every, mut coolant) = (None::<f64>, 6000.0, 250.0, 88.0);
    let mut pedal: Vec<(f64, f64)> = vec![(0.0, 0.0)];
    let mut load: Vec<(f64, f64)> = vec![(0.0, 0.0)];
    let mut state = EcuState::default();
    let mut extra = Vec::new();
    let mut writes: Vec<u32> = Vec::new();
    let mut reads: Vec<u32> = Vec::new();
    let mut records = false;
    let mut stops: Vec<u32> = Vec::new();
    let (mut keyoff, mut save) = (None::<f64>, None::<std::path::PathBuf>);
    let mut analog: Vec<(usize, Option<u32>, f64)> = Vec::new();
    let (mut dump, mut gps) = (None::<std::path::PathBuf>, None::<f64>);
    let mut watch: Vec<(u32, u8)> = [0xffff_4902, 0xffff_4903, 0xffff_47e7, 0xffff_47e2, 0xffff_48c3, 0xffff_6454].map(|a| (a, 1)).to_vec();
    for x in &a[1..] {
        let (k, v) = x.split_once('=').unwrap_or((x, ""));
        match k {
            "hold" => hold = Some(v.parse().unwrap()),
            "ms" => ms = v.parse().unwrap(),
            "every" => every = v.parse().unwrap(),
            "coolant" => coolant = v.parse().unwrap(),
            "pedal" => {
                pedal = v
                    .split(',')
                    .map(|p| {
                        let (p, t) = p.split_once('@').unwrap();
                        (t.parse().unwrap(), p.parse().unwrap())
                    })
                    .collect()
            }
            "load" => {
                load = v
                    .split(',')
                    .map(|p| {
                        let (p, t) = p.split_once('@').unwrap();
                        (t.parse().unwrap(), p.parse().unwrap())
                    })
                    .collect()
            }
            "state" => state = EcuState::load(std::path::Path::new(v)).unwrap(),
            "noholds" => rig.holds.clear(),
            "hold_ram" => {
                let f: Vec<u32> = v.split(':').map(num).collect();
                extra.push(rig::Hold { address: f[0], mask: f[1] as u8, value: f[2] as u8, evidence: String::new(), note: String::new() });
            }
            "watch" => watch.push(match v.split_once(':') {
                Some((a, n)) => (num(a), n.parse().unwrap()),
                None => (num(v), 1),
            }),
            "nodefault" => watch.clear(),
            "writes" => writes.push(num(v)),
            "reads" => reads.push(num(v)),
            "records" => records = true,
            "stop" => stops.push(num(v)),
            "keyoff" => keyoff = Some(v.parse::<f64>().unwrap()),
            "save" => save = Some(std::path::PathBuf::from(v)),
            "analog" => {
                let (c, volts) = v.split_once(':').unwrap();
                let (c, pos) = match c.split_once('.') {
                    Some((c, p)) => (c, Some(p.parse::<u32>().unwrap())),
                    None => (c, None),
                };
                analog.push((c.parse().unwrap(), pos, volts.parse().unwrap()));
            }
            "dump" => dump = Some(std::path::PathBuf::from(v)),
            "gps" => gps = Some(v.parse().unwrap()),
            _ => panic!("unknown {k}"),
        }
    }
    let mut sim = rig.start(&image, &state).expect("start");
    rig.apply_holds(&mut sim, &extra);
    sim.machine.watch.extend(writes.iter().copied());
    sim.machine.watch.extend(reads.iter().copied());
    sim.machine.watch_reads = !reads.is_empty();
    // Who reads each `reads` address: pc → count, printed at the end.
    let mut readers: std::collections::BTreeMap<(u32, u32), u64> = Default::default();
    // And who writes them, changed or not (a copy of the same value included).
    let mut writers: std::collections::BTreeMap<(u32, u32), u64> = Default::default();
    sim.machine.stop_at.extend(stops.iter().copied());
    if !stops.is_empty() {
        sim.machine.history_len = 3000;
    }
    {
        let e = sim.engine.as_mut().expect("engine");
        e.controls = Controls { coolant_c: coolant, intake_c: 30.0, hold_rpm: hold, starter: hold.is_none(), ..Controls::default() };
        if let Some(r) = hold {
            e.rpm = r;
        }
        if let Some(g) = gps {
            e.spec.injector_gps = g;
        }
    }
    for &(c, pos, volts) in &analog {
        let raw = adc(volts);
        match pos {
            Some(p) => {
                sim.chip.borrow_mut().muxed.insert((c, p), raw);
            }
            None => sim.chip.borrow_mut().analog[c] = raw,
        }
    }
    let crank_until = cycles(1500.0);
    print!("    ms    rpm  pedal  plate  duty  lambda  vap  film  adv   air  fuel   maf   comb  misf ");
    for (w, n) in &watch {
        print!(" {:>w$x}", w & 0xffff, w = 2 * usize::from(*n) + 2);
    }
    println!("  28A2  46BE");
    let mut t = 0.0;
    // The last value written to each watched address: only changes are printed.
    let mut prev: std::collections::BTreeMap<u32, u32> = std::collections::BTreeMap::new();
    let mut prev_records: Vec<u32> = Vec::new();
    while t < ms {
        let p = pedal.iter().rev().find(|(at, _)| *at <= t).map_or(0.0, |x| x.1);
        let l = load.iter().rev().find(|(at, _)| *at <= t).map_or(0.0, |x| x.1);
        if let Some(e) = sim.engine.as_mut() {
            e.controls.pedal = p;
            e.controls.load_nm = l;
            if sim.machine.cycle >= crank_until {
                e.controls.starter = false;
            }
        }
        if keyoff.is_some_and(|k| t >= k) && sim.ignition {
            sim.key_off();
            println!("        key off");
        }
        if sim.power_off_ms.is_some() {
            println!("        powered down at {:.0} ms", sim.power_off_ms.unwrap_or(0.0));
            break;
        }
        let end = sim.machine.cycle + cycles(every);
        let mut stopped = false;
        while sim.machine.cycle < end {
            let r = if sim.ignition { sim.run(end - sim.machine.cycle) } else { sim.run_powered(end - sim.machine.cycle) };
            if sim.power_off_ms.is_some() {
                break;
            }
            let Some(s) = r else { break };
            let m = &sim.machine;
            if !m.stop_at.contains(&m.pc) {
                println!("stopped: {s:?}");
                stopped = true;
                break;
            }
            // A stop asked for: where from, then on.
            let h: Vec<u32> = m.history.iter().copied().collect();
            let jumps: Vec<String> =
                h.windows(2).filter(|w| w[1] != w[0] + 2 && !(0xb7a50..0xb7a80).contains(&w[0])).map(|w| format!("{:x}>{:x}", w[0], w[1])).collect();
            println!("        at {:#x}: r0-r15 {:x?} pr {:#x}; branches {}", m.pc, &m.r[..], m.pr, jumps[jumps.len().saturating_sub(24)..].join(" "));
        }
        if stopped {
            break;
        }
        t += every;
        let e = sim.engine.as_ref().unwrap();
        let duty = e.spec.throttle_motor.map_or(0.0, |m| m.duty(&sim.chip.borrow()));
        print!("{:6.0} {:6.0}  {:4.2}  {:5.3} {:+5.2} ", sim.machine.cycle as f64 * 1000.0 / CPU_HZ as f64, e.rpm, p, e.plate, duty);
        let last = e.log.firings.last();
        print!(
            " {:6.2} {:5.2} {:5.0} {:5.1} {:5.0} {:5.1} {:5.1} {:6} {:5} ",
            last.map_or(f64::NAN, |f| f.lambda),
            e.vapor_share(),
            e.film_mg().iter().sum::<f64>() / e.film_mg().len().max(1) as f64,
            last.map_or(f64::NAN, |f| f.advance),
            last.map_or(f64::NAN, |f| f.air_mg),
            last.map_or(f64::NAN, |f| f.fuel_mg),
            e.maf_gps(),
            e.log.combustions,
            e.log.misfires
        );
        for (w, n) in &watch {
            print!("   {:0w$x}", sim.machine.peek(*w, *n).unwrap_or(0), w = 2 * usize::from(*n));
        }
        println!("  {:4x}  {:4x}", sim.machine.peek(0xffff_28a2, 2).unwrap_or(0), sim.machine.peek(0xffff_46be, 2).unwrap_or(0));
        // Fault records (3 bytes each at 0xFFFF6098) that changed.
        if records {
            let now: Vec<u32> =
                (0..270).map(|n| sim.machine.peek(0xffff_6098 + 3 * n, 2).unwrap_or(0) << 8 | sim.machine.peek(0xffff_609a + 3 * n, 1).unwrap_or(0)).collect();
            for (n, (a, b)) in prev_records.iter().zip(&now).enumerate() {
                if a != b {
                    let cal = u32::from_be_bytes(image.bytes[0x12f88 + 4 * n..0x12f8c + 4 * n].try_into().unwrap());
                    println!("        record {n} ({n:#x}): {a:06x} -> {b:06x}   cal {cal:08x}");
                }
            }
            prev_records = now;
        }
        for r in sim.machine.watched_reads.drain(..) {
            if reads.contains(&r.addr) {
                *readers.entry((r.addr, r.pc)).or_default() += 1;
            }
        }
        // Writes that changed a watched byte this step.
        for w in sim.machine.watched.drain(..) {
            if reads.iter().any(|&r| (w.addr..w.addr + u32::from(w.size)).contains(&r)) {
                *writers.entry((w.addr, w.pc)).or_default() += 1;
            }
            if prev.insert(w.addr, w.value) != Some(w.value) {
                println!("        write {:#010x} <- {:#x} ({} bytes) at pc {:#07x}", w.addr, w.value, w.size, w.pc);
            }
        }
    }
    for ((a, pc), n) in &readers {
        println!("read {a:#010x} at pc {pc:#07x}: {n} times");
    }
    for ((a, pc), n) in &writers {
        println!("wrote {a:#010x} at pc {pc:#07x}: {n} times");
    }
    if let Some(d) = dump {
        std::fs::write(&d, ram(&sim)).expect("dump");
    }
    if let Some(d) = save {
        EcuState::of(&sim).save(&d).expect("save");
        println!("state saved to {}", d.display());
    }
}
