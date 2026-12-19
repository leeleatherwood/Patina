//! Boot a GM P01 / P59 image on its board (its rig, from the definitions; `RIG=id` to name
//! the controller): `cpu32_boot IMAGE SECONDS`.
//! Prints why it stopped, the last instructions run, the exceptions taken and what the
//! peripherals saw.
//!
//! Environment:
//! - `J1850=SECS:HEX;SECS:HEX…` frames for the data link controller to receive at those
//!   emulated times (e.g. `5:686af10100`, mode 01 PID 00);
//! - `WATCH=addr,addr…` addresses whose writes (and with `WATCH_READS`, reads) are kept;
//! - `ANALOG=ch:counts,…` A/D readings (0–1023) by QADC channel;
//! - `RPM=SECS:rpm,…` engine held at a speed from those emulated times (0: let go);
//! - `CTRL=SECS:name=value,…;SECS:…` the driver's controls at those times: `starter` (0 / 1),
//!   `throttle` (0–1), `load` (N·m), `coolant`, `intake` (°C), `hold` (rpm, 0 lets go);
//! - `FIRINGS=FROM:TO` the engine's firings between those times (fuel, air, λ, work);
//! - `SHOW=SECS` the engine every that many emulated seconds (rpm, plate, manifold, air);
//! - `PEEK=addr:size,…` memory to print at the end (size 1, 2 or 4);
//! - `TRACE=addr,…` 16-bit words printed with each `SHOW` line;
//! - `DLCCMD=N` the data link controller's last N commands, with their times;
//! - `WRITES_FROM=SECS` writes to each external register from that time: count, distinct values;
//! - `QSPI_LOG=N` the first N QSPI transfers after `QSPI_FROM` seconds (default 0), and the
//!   words sent per chip select (`QSPI_CS=f`: only that chip select's transfers);
//! - `FREQ=name:hz,…` frequency inputs (e.g. `mass air flow:2800`);
//! - `HOLD=addr:value,…` RAM bytes held at a value for the run (`UNPIN=pc,…`: instructions
//!   whose stores pass the holds, a RAM self-test's);
//! - `ASIC_LOG` the last value written to each register of the external chips.
use patina_re::{Image, cpu32, rig};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let image = Image::new(std::fs::read(&args[1]).expect("image"));
    let secs: f64 = args[2].parse().expect("seconds");
    let lib = patina_defs::Library::load_default().expect("definitions");
    let r = match std::env::var("RIG") {
        Ok(id) => rig::Rig::load(&lib, &id, None),
        Err(_) => rig::for_image(&lib, &image.bytes),
    };
    let mut rig = r.and_then(|r| r.start32(&image)).expect("rig");
    rig.machine.history_len = 40;
    if let Ok(w) = std::env::var("WATCH") {
        for a in w.split(',') {
            let a = u32::from_str_radix(a.trim_start_matches("0x"), 16).expect("address");
            for i in 0..4 {
                rig.machine.watch.insert(a + i);
            }
        }
    }
    rig.machine.watch_reads = std::env::var("WATCH_READS").is_ok();
    if let Ok(a) = std::env::var("ANALOG") {
        for p in a.split(',') {
            let (c, v) = p.split_once(':').unwrap_or(("", ""));
            if !p.is_empty() {
                rig.chip.borrow_mut().analog[c.parse::<usize>().expect("channel")] = v.parse().expect("counts");
            }
        }
    }
    let mut inject: Vec<(f64, Vec<u8>)> = std::env::var("J1850")
        .map(|v| {
            v.split(';')
                .map(|f| {
                    let (c, b) = f.split_once(':').expect("SECS:BYTES");
                    let b = b.replace(' ', "");
                    (c.parse().expect("seconds"), (0..b.len() / 2).map(|i| u8::from_str_radix(&b[2 * i..2 * i + 2], 16).unwrap()).collect())
                })
                .collect()
        })
        .unwrap_or_default();
    inject.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut speeds: Vec<(f64, f64)> = std::env::var("RPM")
        .map(|v| v.split(',').map(|p| p.split_once(':').map(|(t, r)| (t.parse().expect("seconds"), r.parse().expect("rpm"))).expect("SECS:RPM")).collect())
        .unwrap_or_default();
    speeds.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut ctrl: Vec<(f64, String)> = std::env::var("CTRL")
        .map(|v| {
            v.split(';')
                .filter(|p| !p.is_empty())
                .map(|p| p.split_once(':').map(|(t, c)| (t.parse().expect("seconds"), c.to_string())).expect("SECS:NAME=VALUE"))
                .collect()
        })
        .unwrap_or_default();
    ctrl.sort_by(|a, b| b.0.total_cmp(&a.0));
    let show: f64 = std::env::var("SHOW").map_or(0.0, |v| v.parse().expect("seconds"));
    let mut next_show = 0.0;
    if let Ok(f) = std::env::var("FREQ") {
        for p in f.split(',') {
            let (n, hz) = p.rsplit_once(':').expect("NAME:HZ");
            rig.frequency(n).expect("no such frequency input").borrow_mut().hz = hz.parse().expect("hz");
        }
    }
    if let Ok(h) = std::env::var("HOLD") {
        for p in h.split(',') {
            let (a, v) = p.split_once(':').expect("ADDR:VALUE");
            rig.machine.pin_byte(u32::from_str_radix(a, 16).expect("address"), 0xff, u8::from_str_radix(v, 16).expect("value"));
        }
    }
    if let Ok(u) = std::env::var("UNPIN") {
        for pc in u.split(',') {
            rig.machine.unpinned_at(u32::from_str_radix(pc, 16).expect("pc"));
        }
    }
    let qspi_from: f64 = std::env::var("QSPI_FROM").map_or(0.0, |v| v.parse().expect("seconds"));
    let qspi_n: usize = std::env::var("QSPI_LOG").map_or(0, |v| v.parse().expect("count"));
    let t = std::time::Instant::now();
    let mut stop = patina_re::sh::emu::Stop::StepLimit;
    while rig.seconds() < secs {
        while inject.last().is_some_and(|(c, _)| *c <= rig.seconds()) {
            let (_, f) = inject.pop().unwrap();
            println!("{:.3} s: J1850 in  {}", rig.seconds(), patina_core::hex::spaced(&f));
            rig.receive(&f);
        }
        while speeds.last().is_some_and(|(c, _)| *c <= rig.seconds()) {
            let (_, r) = speeds.pop().unwrap();
            println!("{:.3} s: engine at {r} rpm", rig.seconds());
            rig.engine.as_mut().expect("the board has no engine").controls.hold_rpm = (r > 0.0).then_some(r);
        }
        while ctrl.last().is_some_and(|(c, _)| *c <= rig.seconds()) {
            let (_, c) = ctrl.pop().unwrap();
            println!("{:.3} s: {c}", rig.seconds());
            let e = rig.engine.as_mut().expect("the board has no engine");
            for kv in c.split(',') {
                let (k, v) = kv.split_once('=').expect("NAME=VALUE");
                let v: f64 = v.parse().expect("value");
                match k {
                    "starter" => e.controls.starter = v != 0.0,
                    "throttle" => e.controls.throttle = v,
                    "load" => e.controls.load_nm = v,
                    "coolant" => e.controls.coolant_c = v,
                    "intake" => e.controls.intake_c = v,
                    "hold" => e.controls.hold_rpm = (v > 0.0).then_some(v),
                    _ => panic!("unknown control {k}"),
                }
            }
        }
        if show > 0.0 && rig.seconds() >= next_show {
            next_show += show;
            if let Some(e) = &rig.engine {
                let f = e.log.firings.last();
                println!(
                    "{:6.2} s: {:6.0} rpm  plate {:.3}  map {:5.1} kPa  air {:6.2} g/s  {} burns {} misfires  last: cyl {} adv {:.1} fuel {:.1} mg air {:.0} mg λ {:.2}",
                    rig.seconds(),
                    e.rpm,
                    e.plate,
                    e.quantity(&patina_re::plant::engine::Sensor {
                        channel: 0,
                        frequency: None,
                        position: None,
                        quantity: "map_kpa".into(),
                        curve: vec![],
                        cylinders: vec![]
                    })
                    .unwrap_or(0.0),
                    e.maf_gps(),
                    e.log.combustions,
                    e.log.misfires,
                    f.map_or(0, |f| f.cylinder),
                    f.map_or(0.0, |f| f.advance),
                    f.map_or(0.0, |f| f.fuel_mg),
                    f.map_or(0.0, |f| f.air_mg),
                    f.map_or(0.0, |f| f.lambda),
                );
            }
            if let Ok(t) = std::env::var("TRACE") {
                let words: Vec<String> = t
                    .split(',')
                    .map(|a| {
                        let a = u32::from_str_radix(a.trim_start_matches("0x"), 16).expect("address");
                        format!("{:x}={}", a & 0xffff, rig.machine.peek(a, 2).unwrap_or(0))
                    })
                    .collect();
                println!("          {}", words.join(" "));
            }
        }
        let mut next = inject.last().map_or(secs, |(c, _)| c.min(secs)).min(speeds.last().map_or(secs, |(c, _)| *c)).min(ctrl.last().map_or(secs, |(c, _)| *c));
        if show > 0.0 {
            next = next.min(next_show);
        }
        if qspi_n > 0 && rig.seconds() >= qspi_from {
            rig.chip.borrow_mut().qsm.log_limit = qspi_n;
        }
        stop = rig.run_for((next - rig.seconds()).clamp(0.001, 0.05));
        if stop != patina_re::sh::emu::Stop::StepLimit {
            break;
        }
    }
    let m = &rig.machine;
    let el = t.elapsed().as_secs_f64();
    println!("stop: {stop:?} at {:.3} s emulated, {} instructions ({:.1} M/s), pc {:#x}", rig.seconds(), m.cycle, m.cycle as f64 / el / 1e6, m.pc);
    for &pc in &m.history {
        let t = cpu32::decode(&image, u64::from(pc)).map_or_else(|| "?".into(), |i| i.text);
        println!("  {pc:06x} {t}");
    }
    println!("taken: {:?}", m.taken);
    if !m.watch.is_empty() {
        let r = m.watched_reads.len();
        println!("watched reads ({r}), first / last:");
        for w in m.watched_reads.iter().take(8).chain(m.watched_reads[r.saturating_sub(8)..].iter()) {
            println!("  pc {:06x} [{:06x}] -> {:#x} ({})", w.pc, w.addr, w.value, w.size);
        }
        let n = m.watched.len();
        println!("watched writes ({n}), first / last:");
        for w in m.watched.iter().take(16).chain(m.watched[n.saturating_sub(16).max(16.min(n))..].iter()) {
            println!("  pc {:06x} [{:06x}] = {:#x} ({})", w.pc, w.addr, w.value, w.size);
        }
    }
    println!("d: {:x?}\na: {:x?} sr {:#06x}", m.d, m.a, m.sr);
    if let Some(e) = &rig.engine {
        // The last second's burns: mean mixture and spark, by fuel and air summed.
        let from = rig.machine.cycle.saturating_sub(rig.hz() as u64);
        let last: Vec<_> = e.log.firings.iter().filter(|f| f.cycle >= from && f.fuel_mg > 0.0).collect();
        if !last.is_empty() {
            let (fuel, air): (f64, f64) = last.iter().fold((0.0, 0.0), |a, f| (a.0 + f.fuel_mg, a.1 + f.air_mg));
            let adv = last.iter().map(|f| f.advance).sum::<f64>() / last.len() as f64;
            println!(
                "last second: {} burns, mean λ {:.3} (fuel {:.2} mg, air {:.0} mg a burn), spark {adv:.1}°",
                last.len(),
                air / fuel / 14.7,
                fuel / last.len() as f64,
                air / last.len() as f64
            );
            println!(
                "  injections {} in all, burns {}; film {:?} mg; dead {:.2} ms at {:.1} V",
                e.log.injections.iter().sum::<u64>(),
                e.log.firings.len(),
                e.film_mg().iter().map(|x| (x * 10.0).round() / 10.0).collect::<Vec<_>>(),
                e.injector_dead_ms(),
                e.supply_v()
            );
        }
    }
    if let Some(t) = &rig.throttle {
        println!(
            "{}: {} commands, {} answers, rotation {:.3} (commanded {:.3}), opening {:.3}, last command {:02x?}",
            t.spec.name,
            t.commands,
            t.answers,
            t.rotation,
            t.target,
            t.opening(),
            t.last_command
        );
    }
    if let Ok(p) = std::env::var("PEEK") {
        for q in p.split(',') {
            let (a, n) = q.split_once(':').unwrap_or((q, "2"));
            let a = u32::from_str_radix(a.trim_start_matches("0x"), 16).expect("address");
            let n: u32 = n.parse().expect("size");
            let v = m.peek(a, n as u8).unwrap_or(0);
            println!("  [{a:06x}] = {v:#x} ({v})");
        }
    }
    if let (Ok(w), Some(e)) = (std::env::var("FIRINGS"), &rig.engine) {
        let (a, b) = w.split_once(':').expect("FROM:TO");
        let (a, b): (f64, f64) = (a.parse().expect("seconds"), b.parse().expect("seconds"));
        let ips = rig.chip.borrow().ips;
        for f in e.log.firings.iter().filter(|f| (a..b).contains(&(f.cycle as f64 / ips))) {
            println!(
                "  {:.4} s: cylinder {}: advance {:.1}, fuel {:.1} mg, air {:.0} mg, λ {:.2}, work {:.0} J",
                f.cycle as f64 / ips,
                f.cylinder,
                f.advance,
                f.fuel_mg,
                f.air_mg,
                f.lambda,
                f.work_j
            );
        }
    }
    if let Some(c) = &rig.crank {
        let c = c.borrow();
        println!("crank: {} rpm, {} teeth, {} references, {} firings", c.rpm, c.teeth, c.references, c.firings.len());
        for f in c.firings.iter().rev().take(9).collect::<Vec<_>>().into_iter().rev() {
            println!("  {:.4} s: cylinder {} (index {}): injector {:.2} ms, spark {:.1} deg BTDC", f.at, f.cylinder, f.index, f.injector_ms, f.spark_btdc);
        }
    }
    let c = rig.chip.borrow();
    println!("PICR {:02x}{:02x} PITR {:02x}{:02x}", c.scim[0x22], c.scim[0x23], c.scim[0x24], c.scim[0x25]);
    println!("watchdog services {}, PIT {}, QSPI queues {} {:?}", c.watchdog_services, c.pit_count, c.qsm.queues, c.qsm.transfers);
    println!("TPU functions {:?} CIER {:04x} CISR {:04x}", (0..16).map(|ch| c.tpu.function(ch)).collect::<Vec<_>>(), c.tpu.regs[0x0a / 2], c.tpu.regs[0x10]);
    println!("QADC regs {:04x?} ccw {:?}", &c.qadc.regs[..0x18], &c.qadc.ccw[..40]);
    println!("QADC scans {:?}; TPU host requests {}, with no model {:?}", c.qadc.scans, c.tpu.requests.len(), rig.tpu.borrow().unmodelled);
    println!("J1850 frames sent ({}):", c.dlc.sent.len());
    for f in &c.dlc.sent {
        println!("  {}", patina_core::hex::spaced(f));
    }
    if std::env::var("DLCCMD").is_ok() {
        let n: usize = std::env::var("DLCCMD").unwrap().parse().unwrap_or(60);
        for &(cy, cmd, d) in c.dlc.commands.iter().rev().take(n).collect::<Vec<_>>().into_iter().rev() {
            println!("  dlc {:10.3} ms cmd {cmd:02x} data {d:02x}", cy as f64 / c.ips as f64 * 1000.0);
        }
    }
    println!("unknown module registers: {:x?}", c.unknown);
    if qspi_n > 0 {
        let ips = c.ips;
        let mut words: std::collections::BTreeMap<(u8, u16), u64> = std::collections::BTreeMap::new();
        for &(_, pcs, _, tx, _, _) in &c.qsm.log {
            *words.entry((pcs, tx)).or_default() += 1;
        }
        println!("QSPI words sent (chip select, word: count):");
        for ((pcs, tx), n) in words {
            println!("  cs {pcs:x} {tx:04x}: {n}");
        }
        println!("QSPI transfers:");
        let only: Option<u8> = std::env::var("QSPI_CS").ok().map(|v| u8::from_str_radix(&v, 16).expect("chip select"));
        for &(cycle, pcs, bits, tx, rx, cont) in c.qsm.log.iter().filter(|t| only.is_none_or(|o| t.1 == o)).take(200) {
            println!("  {:.6} cs {pcs:x} {bits:2} {tx:04x} -> {rx:04x}{}", cycle as f64 / ips, if cont { " +" } else { "" });
        }
    }
    for d in &rig.chips {
        let d = d.borrow();
        if std::env::var("ASIC_LOG").is_ok() {
            let mut last = std::collections::BTreeMap::new();
            for &(_, addr, size, v) in &d.log {
                last.insert(addr, (size, v));
            }
            println!("{}: last value written:", d.name);
            for (addr, (size, v)) in last {
                print!("{addr:06x}={:0w$x} ", v, w = usize::from(size) * 2);
            }
            println!();
        }
        if let Ok(t) = std::env::var("WRITES_FROM") {
            let from = (t.parse::<f64>().expect("seconds") * rig.chip.borrow().ips) as u64;
            let mut by: std::collections::BTreeMap<u32, Vec<u32>> = std::collections::BTreeMap::new();
            for &(cycle, addr, _, v) in &d.log {
                if cycle >= from {
                    by.entry(addr).or_default().push(v);
                }
            }
            println!("{}: writes from {t} s:", d.name);
            for (a, vs) in by {
                let mut distinct: Vec<u32> = vs.clone();
                distinct.sort_unstable();
                distinct.dedup();
                let first: Vec<String> = distinct.iter().take(10).map(|v| format!("{v:x}")).collect();
                println!("  {a:06x} x{:<6} {}", vs.len(), first.join(" "));
            }
        }
        let reads: Vec<_> = d.uses.iter().filter(|(_, u)| u.0 > 0).map(|(a, u)| format!("{a:06x}:{}", u.0)).collect();
        println!("{}: {} registers used, read: {}", d.name, d.uses.len(), reads.join(" "));
    }
}
