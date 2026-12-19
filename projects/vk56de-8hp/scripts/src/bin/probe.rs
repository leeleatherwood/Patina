//! `cargo run --release --bin probe -- IMAGE [maps|checksums|refs ADDR|calls ADDR|dis ADDR N]`
//!
//! `main` reads the subcommand and calls the function of the same name with the arguments
//! after it (`args[0]` is the first argument after the subcommand).
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use patina_re::{
    Image,
    analysis::{can, checksum, code, flow, maps},
    plant::engine::{Controls, Engine, EngineSpec, Wheel},
    rig::Rig,
    sh::{
        self,
        emu::{Machine, Stop},
        sh7058::{
            board::{Board, CPU_HZ, Sim, cycles},
            chip::{CanFrame, IO_BASE, Loopback, RAM_BASE},
        },
    },
};
use vk56de_8hp_scripts::{adc, bytes, image, num, ram, rig};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let image = image(&a[0]);
    let args = a.get(2..).unwrap_or_default();
    match a.get(1).map(String::as_str).unwrap_or("maps") {
        "boot" => boot(&image, args),
        "obd" => obd(&image, args),
        "adsweep" => adsweep(&image, args),
        "maps" => maps(&image),
        "can" => can(&image, args),
        "who" => who(&image, args),
        "sendcalls" => sendcalls(&image, args),
        "argstats" => argstats(&image, args),
        "bufvote" => bufvote(&image, args),
        "flows" => flows(&image, args),
        "dispatch" => dispatch(&image, args),
        "trace" => trace(&image, args),
        "consts" => consts(&image, args),
        "checksums" => checksums(&image),
        "refs" => refs(&image, args),
        "calls" => calls(&image, args),
        // callfn ADDR R0 R1 ... : run the routine with those registers, print r0..r7
        "callfn" => callfn(&image, args),
        "dis" => dis(&image, args),
        x => eprintln!("unknown {x}"),
    }
}

/// Run the image on its rig for `args[0]` cycles, as the options and environment set it up,
/// and report where it stopped and what it did (writes, CAN, pins, I/O).
fn boot(image: &Image, args: &[String]) {
    // args[0] = cycles; args[1..]: pin=DR:MASK:LEVEL, an=CH:VALUE, can=ID:HEX:PERIOD_MS,
    // watch=ADDR (every write to it), at=ADDR (registers each time it is reached)
    let steps: u64 = args.first().map_or(20_000_000, |x| x.parse().unwrap());
    let rig = rig(image);
    let mut o = BootOptions::parse(rig.board.clone(), args.get(1..).unwrap_or_default());
    // EE=path: EEPROM contents; RAM=path: on-chip RAM to start from (a key cycle).
    if let (Ok(p), Some(e)) = (std::env::var("EE"), o.board.eeprom.as_mut()) {
        e.contents = std::fs::read(p).unwrap();
    }
    let mut sim = Sim::new(image, &o.board);
    if let Ok(p) = std::env::var("RAM") {
        sim.machine.set_memory(RAM_BASE, &std::fs::read(p).unwrap());
    }
    for (ha, hm, hv) in &o.holds {
        sim.machine.pin_byte(*ha, *hm, *hv);
    }
    sim.machine.watch.extend(std::mem::take(&mut o.watch));
    sim.machine.watch_reads = std::env::var("WATCH_READS").is_ok();
    if !o.wheels.is_empty() {
        sim.engine = Some(boot_engine(&rig, &mut o, &sim));
    }
    let mut hits: VecDeque<String> = Default::default();
    let stop = match (o.crank_ms, sim.engine.is_some()) {
        (Some(ms), true) => crank(&mut sim, &o, ms, steps),
        _ if o.at.is_empty() => {
            // KEYOFF=CYCLE: port L bit 4 (key on) goes low then.
            match std::env::var("KEYOFF").ok().map(|v| num(&v)) {
                Some(k) if k < steps => key_off(&mut sim, k, steps),
                // SAMPLE=ADDR:SIZE,.. without KEYOFF: print them every SAMPLE_CYCLES.
                _ if std::env::var("SAMPLE").is_ok() => sampled(&mut sim, steps),
                _ => sim.run(steps),
            }
        }
        _ => breakpoints(&mut sim, &o.at, steps, &mut hits),
    };
    boot_report(&sim, stop, &hits, &o.mem);
}

/// What `boot`'s options (`args[1..]`) set: the board's inputs, the engine and what to watch.
struct BootOptions {
    board: Board,
    watch: Vec<u32>,
    at: Vec<u32>,
    wheels: Vec<Wheel>,
    rpm: f64,
    mem: Vec<(u32, u32)>,
    holds: Vec<(u32, u8, u8)>,
    crank_ms: Option<f64>,
    throttle: f64,
    pedal: f64,
    coolant_c: Option<f64>,
    intake_c: Option<f64>,
}

impl BootOptions {
    /// `boot`'s options, on the rig's board.
    fn parse(mut board: Board, options: &[String]) -> BootOptions {
        let (mut watch, mut at) = (Vec::new(), Vec::new());
        let (mut wheels, mut rpm) = (Vec::new(), 0.0);
        let mut mem: Vec<(u32, u32)> = Vec::new();
        let mut holds: Vec<(u32, u8, u8)> = Vec::new();
        let (mut crank_ms, mut throttle): (Option<f64>, f64) = (None, 0.0);
        let mut pedal = 0.0;
        let (mut coolant_c, mut intake_c): (Option<f64>, Option<f64>) = (None, None);
        for x in options {
            let v: Vec<&str> = x.split_once('=').map(|p| p.1.split(':').collect()).unwrap_or_default();
            match x.split_once('=').map(|p| p.0) {
                Some("pin") => board.pins.push((num(v[0]) as u32, num(v[1]) as u16, num(v[2]) as u16)),
                // an=CH:VALUE, or an=CH.POSITION:VALUE behind the multiplexer
                Some("an") => match v[0].split_once('.') {
                    Some((c, p)) => board.muxed.push((c.parse().unwrap(), p.parse().unwrap(), num(v[1]) as u16)),
                    None => board.analog.push((num(v[0]) as usize, num(v[1]) as u16)),
                },
                Some("can") => board.can_in.push((1, cycles(50.0), cycles(v[2].parse().unwrap()), num(v[0]) as u16, bytes(v[1]))),
                // wheel=INPUT:POSITIONS:MISSING,MISSING..:WIDTH:RATIO[:OFFSET]
                Some("wheel") => wheels.push(Wheel {
                    input: v[0].into(),
                    positions: v[1].parse().unwrap(),
                    missing: v[2].split(',').filter(|x| !x.is_empty()).map(|x| x.parse().unwrap()).collect(),
                    at: Vec::new(),
                    width: v[3].parse().unwrap(),
                    widths: Vec::new(),
                    ratio: v[4].parse().unwrap(),
                    offset: v.get(5).map_or(0.0, |x| x.parse().unwrap()),
                }),
                // cam=INPUT:ANGLE,ANGLE..:WIDTH[:OFFSET] (cam degrees)
                Some("cam") => wheels.push(Wheel {
                    input: v[0].into(),
                    positions: 0,
                    missing: Vec::new(),
                    at: v[1].split(',').map(|x| x.split('/').next().unwrap().parse().unwrap()).collect(),
                    width: v[2].parse().unwrap(),
                    // ANGLE/WIDTH gives that tooth its own width.
                    widths: v[1].split(',').map(|x| x.split_once('/').map_or(v[2].parse().unwrap(), |(_, w)| w.parse().unwrap())).collect(),
                    ratio: 0.5,
                    offset: v.get(3).map_or(0.0, |x| x.parse().unwrap()),
                }),
                Some("rpm") => rpm = v[0].parse().unwrap(),
                // crank=MS: free-running engine, starter on for MS ms; throttle=X
                Some("crank") => crank_ms = Some(v[0].parse::<f64>().unwrap()),
                Some("throttle") => throttle = v[0].parse().unwrap(),
                // pedal=X: accelerator pedal 0–1 (the ECM moves the throttle from it)
                Some("pedal") => pedal = v[0].parse().unwrap(),
                // coolant=C / intake=C: engine temperatures (default Controls values)
                Some("coolant") => coolant_c = Some(v[0].parse().unwrap()),
                Some("intake") => intake_c = Some(v[0].parse().unwrap()),
                // loop=CH:REG:MASK:HIGH:LOW: analog input CH reads HIGH / LOW as the port bits are set
                Some("loop") => board.looped.push(Loopback {
                    channel: v[0].parse().unwrap(),
                    register: num(v[1]) as u32,
                    mask: num(v[2]) as u32,
                    high: v[3].parse().unwrap(),
                    low: v[4].parse().unwrap(),
                }),
                Some("mem") => mem.push((num(v[0]) as u32, v.get(1).map_or(16, |n| n.parse().unwrap()))),
                Some("watch") => watch.push(num(v[0]) as u32),
                Some("at") => at.push(num(v[0]) as u32),
                // hold=ADDR:MASK:VALUE — pin RAM bits for the run (immobilizer, etc.).
                Some("hold") => holds.push((num(v[0]) as u32, num(v[1]) as u8, num(v[2]) as u8)),
                _ => panic!("unknown option {x}"),
            }
        }
        BootOptions { board, watch, at, wheels, rpm, mem, holds, crank_ms, throttle, pedal, coolant_c, intake_c }
    }
}

/// The rig's engine with `boot`'s wheels (taken from `o`), throttle motor and inputs, turning
/// at `o.rpm`.
fn boot_engine(rig: &Rig, o: &mut BootOptions, sim: &Sim) -> Engine {
    let wheels = std::mem::take(&mut o.wheels);
    let mut spec = rig.engine.clone().expect("the rig's engine");
    // wheel=VK56DE:.. keeps the VK56DE's wheels; others are added to them (or replace them).
    if wheels.iter().any(|w| w.input == "VK56DE") {
        // A wheel on an input the VK56DE already has replaces its own.
        spec.wheels.retain(|x| !wheels.iter().any(|w| w.input == x.input));
        spec.wheels.extend(wheels.into_iter().filter(|w| w.input != "VK56DE"));
    } else {
        spec.wheels = wheels;
    }
    // THROTTLE_MOTOR=GAIN,TAU_MS[,swap]: the throttle body's response (swap: the
    // other output opens it).
    if let (Ok(t), Some(m)) = (std::env::var("THROTTLE_MOTOR"), spec.throttle_motor.as_mut()) {
        let v: Vec<&str> = t.split(',').collect();
        m.gain = v[0].parse().unwrap();
        m.tau_ms = v[1].parse().unwrap();
        if let Some(g) = v.get(3).and_then(|g| g.parse().ok()) {
            m.close_gain = g;
        }
        if v.get(2) == Some(&"swap") {
            std::mem::swap(&mut m.open, &mut m.close);
        }
    }
    // An input set with an= replaces the engine's sensor on that channel.
    let board = &o.board;
    spec.sensors.retain(|s| !board.analog.iter().any(|a| a.0 == s.channel) && !board.muxed.iter().any(|m| (m.0, Some(m.1)) == (s.channel, s.position)));
    let mut e = Engine::new(spec, &sim.chip.borrow(), o.rpm, CPU_HZ).unwrap();
    e.controls.pedal = o.pedal;
    // HOLD=1: hold the engine at rpm, as sim_run set hold_rpm.
    if std::env::var("HOLD").is_ok() {
        e.controls.hold_rpm = Some(o.rpm);
    }
    e
}

/// `boot` with `crank=MS`: the engine cranked from rest, the starter released after `ms` ms,
/// the pedal and key moved as `PEDALSEQ` and `KEYOFF` say, `SAMPLE` printed on the way.
fn crank(sim: &mut Sim, o: &BootOptions, ms: f64, steps: u64) -> Option<Stop> {
    let mut stop = None;
    let e = sim.engine.as_mut().expect("the engine");
    e.controls = Controls { throttle: o.throttle, starter: true, pedal: o.pedal, ..Default::default() };
    if let Some(c) = o.coolant_c {
        e.controls.coolant_c = c;
    }
    if let Some(c) = o.intake_c {
        e.controls.intake_c = c;
    }
    e.rpm = 0.0;
    let on = cycles(ms);
    // PEDALSEQ="ms:val,ms:val,..": the pedal over time (stepwise, held until the next).
    let pedalseq: Vec<(f64, f64)> = std::env::var("PEDALSEQ")
        .map(|v| {
            v.split(',')
                .map(|x| {
                    let (t, p) = x.split_once(':').unwrap();
                    (t.parse().unwrap(), p.parse().unwrap())
                })
                .collect()
        })
        .unwrap_or_default();
    // KEYOFF=CYCLE: turn the key off then and run the after-run until power-off.
    let keyoff = std::env::var("KEYOFF").ok().map(|v| num(&v));
    let sample = samples();
    let step = if sample.is_empty() { 400_000 } else { std::env::var("SAMPLE_CYCLES").map_or(800_000, |v| v.parse().unwrap()) };
    let mut keyed = false;
    while sim.machine.cycle < steps && stop.is_none() && sim.power_off_ms.is_none() {
        if sim.machine.cycle >= on
            && let Some(e) = sim.engine.as_mut()
        {
            e.controls.starter = false;
        }
        if let Some(k) = keyoff
            && !keyed
            && sim.machine.cycle >= k
        {
            sim.key_off();
            keyed = true;
        }
        if !pedalseq.is_empty() {
            let now = sim.machine.cycle as f64 / 40_000.0;
            if let Some(&(_, p)) = pedalseq.iter().take_while(|&&(t, _)| t <= now).last()
                && let Some(e) = sim.engine.as_mut()
            {
                e.controls.pedal = p;
            }
        }
        let run = step.min(steps - sim.machine.cycle);
        stop = if keyed { sim.run_powered(run) } else { sim.run(run) };
        if !sample.is_empty() {
            println!(
                "  t {:.0} key {} plate {:.3} rpm {:.0} {}",
                sim.machine.cycle as f64 / 40_000.0,
                u8::from(!keyed),
                sim.engine.as_ref().map_or(0.0, |e| e.plate),
                sim.engine.as_ref().map_or(0.0, |e| e.rpm),
                sample_values(sim, &sample)
            );
        }
    }
    if let Some(e) = &sim.engine {
        let trace: Vec<String> = e.log.rpm.iter().step_by(25).map(|(t, r)| format!("{t:.0}:{r:.0}")).collect();
        println!("  rpm trace: {}", trace.join(" "));
    }
    println!("  power off at {:?} ms", sim.power_off_ms);
    stop
}

/// `boot` with `KEYOFF=CYCLE`: run to that cycle, turn the key off, and list the after-run:
/// what the EEPROM gained and every pin that moved until power-off.
fn key_off(sim: &mut Sim, k: u64, steps: u64) -> Option<Stop> {
    let mut stop = sim.run(k);
    sim.key_off();
    let log0 = sim.chip.borrow().pin_log.len();
    let ee0: Vec<u8> = sim.chip.borrow().spi.iter().find_map(|w| w.device.contents()).map(|c| c.to_vec()).unwrap_or_default();
    // SAMPLE=ADDR:SIZE,..: print them (and the throttle plate) every 20 ms.
    let sample = samples();
    let end = steps;
    while stop.is_none() && sim.machine.cycle < end && sim.power_off_ms.is_none() {
        stop = sim.run_powered(if sample.is_empty() {
            end - sim.machine.cycle
        } else {
            (end - sim.machine.cycle).min(std::env::var("SAMPLE_CYCLES").map_or(800_000, |v| v.parse().unwrap()))
        });
        if !sample.is_empty() {
            print_sample(sim, &sample);
        }
    }
    println!("  power off at {:?} ms", sim.power_off_ms);
    let chip = sim.chip.borrow();
    if let Some(ee) = chip.spi.iter().find_map(|w| w.device.contents()) {
        let changed: Vec<String> = ee.iter().zip(&ee0).enumerate().filter(|(_, (a, b))| a != b).map(|(i, (a, b))| format!("{i:#x}:{b:02x}>{a:02x}")).collect();
        println!("  EEPROM changed after key-off: {} bytes {}", changed.len(), changed.iter().take(60).cloned().collect::<Vec<_>>().join(" "));
    }
    for ev in chip
        .pin_log
        .iter()
        .skip(log0)
        .filter(|e| !e.pin.starts_with("TO8") && std::env::var("PIN_SKIP").map_or(true, |k| !k.split(',').any(|p| p == e.pin)))
        .take(400)
    {
        println!("  after key-off: {:.1} ms {} {}", ev.cycle as f64 / 40_000.0, ev.pin, ev.high);
    }
    stop
}

/// `boot` with `SAMPLE` and no `KEYOFF`: run, printing the samples every `SAMPLE_CYCLES`.
fn sampled(sim: &mut Sim, steps: u64) -> Option<Stop> {
    let mut stop = None;
    let sample = samples();
    let every = std::env::var("SAMPLE_CYCLES").map_or(4_000_000, |v| v.parse().unwrap());
    while stop.is_none() && sim.machine.cycle < steps {
        stop = sim.run(every.min(steps - sim.machine.cycle));
        print_sample(sim, &sample);
    }
    stop
}

/// `boot` with `at=ADDR`: run one instruction at a time, keeping the last 24 times one of
/// `at` was reached (registers; `AT_IF_R1`/`R2`/`R4` narrow it, `AT_MEM`, `AT_STACK`,
/// `AT_HIST` and `DEG_PER_MS` add to it).
fn breakpoints(sim: &mut Sim, at: &[u32], steps: u64, hits: &mut VecDeque<String>) -> Option<Stop> {
    let mut stop = None;
    while sim.machine.cycle < steps && stop.is_none() {
        let m = &sim.machine;
        let want = std::env::var("AT_IF_R1").ok().map(|v| num(&v) as u32);
        let want4 = std::env::var("AT_IF_R4").ok().map(|v| num(&v) as u32);
        let want2 = std::env::var("AT_IF_R2").ok().map(|v| num(&v) as u32);
        if at.contains(&m.pc) && want.is_none_or(|w| m.r[1] == w) && want4.is_none_or(|w| m.r[4] == w) && want2.is_none_or(|w| m.r[2] == w) {
            if hits.len() == 24 {
                hits.pop_front();
            }
            let extra = std::env::var("AT_MEM").ok().map(|a| format!(" mem {:#x}", m.peek(num(&a) as u32, 1).unwrap_or(0))).unwrap_or_default();
            let extra = extra
                + &std::env::var("AT_STACK")
                    .ok()
                    .map(|n| {
                        let w: Vec<String> = (0..num(&n) as u32).map(|i| format!("{:x}", m.peek(m.r[15] + 4 * i, 4).unwrap_or(0))).collect();
                        format!(" stack [{}]", w.join(" "))
                    })
                    .unwrap_or_default();
            let extra = extra
                + &std::env::var("AT_HIST")
                    .ok()
                    .map(|n| {
                        let h: Vec<String> = m.history.iter().rev().take(num(&n) as usize).rev().map(|pc| format!("{pc:x}")).collect();
                        format!(" hist [{}]", h.join(" "))
                    })
                    .unwrap_or_default();
            let deg = std::env::var("DEG_PER_MS")
                .ok()
                .map(|d| format!(" deg {:.0}", (m.cycle as f64 / 40_000.0 * d.parse::<f64>().unwrap()) % 720.0))
                .unwrap_or_default();
            hits.push_back(format!("{:#x} cycle {}{deg}{extra} sp {:#x} pr {:#x} r: {:x?} {:x?}", m.pc, m.cycle, m.r[15], m.pr, &m.r[..8], &m.r[8..15]));
        }
        stop = sim.run(1);
    }
    stop
}

/// `SAMPLE=ADDR:SIZE,..`: what to print as `boot` runs (an A/D channel below 0x100, an I/O
/// register, or memory; two bytes by default). Empty without it.
fn samples() -> Vec<(u32, u8)> {
    std::env::var("SAMPLE")
        .map(|v| {
            v.split(',')
                .map(|x| {
                    let p: Vec<&str> = x.split(':').collect();
                    (num(p[0]) as u32, p.get(1).map_or(2, |n| n.parse().unwrap()))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The samples' values now, in hexadecimal.
fn sample_values(sim: &Sim, sample: &[(u32, u8)]) -> String {
    let v: Vec<String> = sample
        .iter()
        .map(|&(a, n)| {
            format!(
                "{:x}",
                if a < 0x100 {
                    u32::from(sim.chip.borrow().reading(a as usize))
                } else if a >= IO_BASE {
                    sim.chip.borrow().io.get(a, n)
                } else {
                    sim.machine.peek(a, n).unwrap_or(0)
                }
            )
        })
        .collect();
    v.join(" ")
}

/// One line of samples: the time, the throttle plate, the engine speed and their values.
fn print_sample(sim: &Sim, sample: &[(u32, u8)]) {
    println!(
        "  t {:.0} plate {:.3} rpm {:.0} {}",
        sim.machine.cycle as f64 / 40_000.0,
        sim.engine.as_ref().map_or(0.0, |e| e.plate),
        sim.engine.as_ref().map_or(0.0, |e| e.rpm),
        sample_values(sim, sample)
    );
}

/// What `boot`'s run did: where it stopped, the breakpoint hits, writes and reads watched,
/// the engine, memory asked for (`mem=`), CAN, serial, pins and I/O registers.
fn boot_report(sim: &Sim, stop: Option<Stop>, hits: &VecDeque<String>, mem: &[(u32, u32)]) {
    let r = sim.report(stop);
    println!("stop {:?} at pc {:#x} after {} ms; interrupts {:?}", r.stop, r.pc, r.ms, r.interrupts);
    for h in hits {
        println!("  at {h}");
    }
    for w in sim.machine.watched.iter().take(std::env::var("WATCH_N").map_or(30, |n| n.parse().unwrap())) {
        println!("  watch: {:#x} <- {:#x} (size {}) at pc {:#x}", w.addr, w.value, w.size, w.pc);
    }
    if std::env::var("SERIAL").is_ok() {
        for (k, ser) in sim.chip.borrow().serial.iter().enumerate() {
            if !ser.sent.is_empty() && k != 2 {
                println!("  sci{k} sent {:02x?}", &ser.sent[..ser.sent.len().min(64)]);
            }
        }
    }
    if let Ok(path) = std::env::var("DUMP_RAM") {
        std::fs::write(path, ram(sim)).unwrap();
    }
    let mut read_at: BTreeMap<(u32, u32), usize> = Default::default();
    for w in &sim.machine.watched_reads {
        *read_at.entry((w.addr, w.pc)).or_default() += 1;
    }
    for ((addr, pc), n) in read_at {
        println!("  read: {addr:#x} at pc {pc:#x} x{n}");
    }
    if !r.last_pcs.is_empty() {
        println!("  last pcs: {:x?}", r.last_pcs);
    }
    if let Some(e) = &sim.engine {
        let t: Vec<String> =
            e.log.throttle.iter().step_by(std::env::var("THROTTLE_STEP").map_or(25, |s| s.parse().unwrap())).map(|(ms, p)| format!("{:.0}:{p}", ms)).collect();
        println!("  throttle (ms:opening): {}", t.join(" "));
        println!(
            "  engine: rpm {:.0}, {} combustions, {} misfires, injections {:?}, stray sparks {}",
            e.rpm, e.log.combustions, e.log.misfires, e.log.injections, e.log.stray_sparks
        );
        for f in e.log.firings.iter().rev().take(9).rev() {
            println!("    cyl {} adv {:.1} fuel {:.1}mg air {:.0}mg lambda {:.2} work {:.0}J", f.cylinder, f.advance, f.fuel_mg, f.air_mg, f.lambda, f.work_j);
        }
    }
    for &(addr, n) in mem {
        let bytes: Vec<u8> = (0..n).map(|i| sim.machine.peek(addr + i, 1).unwrap_or(0) as u8).collect();
        println!("  mem {addr:#x}: {bytes:02x?}");
    }
    for x in &r.can_sent {
        println!("  can{} sent {:#05x} x{} every {} ms, last {:02x?}", x.controller, x.id, x.count, x.period_ms, x.last);
    }
    println!("  can dropped {}; mailboxes {:x?}", r.can_dropped, r.mailboxes);
    println!("  serial bytes sent {:?}", r.serial_sent);
    pin_report(sim);
    if let Ok(range) = std::env::var("IO_RANGE") {
        let (lo, hi) = range.split_once('-').unwrap();
        let chip = sim.chip.borrow();
        for (addr, u) in chip.io.uses.range(num(lo) as u32..=num(hi) as u32) {
            println!("  reg {addr:#x}: {} reads, {} writes, last {:x?}", u.reads, u.writes, u.last);
        }
    }
    for (addr, rd, wr) in r.registers.iter().take(20) {
        println!("  io {addr:#x}: {rd} reads, {wr} writes");
    }
}

/// The pins `boot`'s run moved: changes per pin, `PIN_DUMP`'s last edges, and the pulses.
fn pin_report(sim: &Sim) {
    let chip = sim.chip.borrow();
    let mut pins: BTreeMap<&str, (usize, u64)> = Default::default();
    for e in &chip.pin_log {
        let p = pins.entry(e.pin.as_str()).or_default();
        p.0 += 1;
        p.1 = e.cycle;
    }
    println!("  pins ({} changes): {:?}", chip.pin_events, pins);
    if let Ok(name) = std::env::var("PIN_DUMP") {
        let ev: Vec<String> =
            chip.pin_log.iter().filter(|e| e.pin == name).rev().take(24).map(|e| format!("{}@{:.3}", u8::from(e.high), e.cycle as f64 / 40_000.0)).collect();
        println!("  {name}: {}", ev.join(" "));
    }
    // Per pin: high time (ms) of the last pulses, and when each rose.
    for pin in pins.keys() {
        let ev: Vec<_> = chip.pin_log.iter().filter(|e| e.pin == *pin).collect();
        let mut pulses = Vec::new();
        for w in ev.windows(2) {
            if w[0].high && !w[1].high {
                pulses.push((w[0].cycle as f64 / 40_000.0, (w[1].cycle - w[0].cycle) as f64 / 40_000.0));
            }
        }
        let last: Vec<String> = pulses.iter().rev().take(3).map(|p| format!("{:.2}ms@{:.1}", p.1, p.0)).collect();
        println!("    {pin}: {} pulses, last {}", pulses.len(), last.join(" "));
        if let Ok(deg) = std::env::var("DEG_PER_MS") {
            let d: f64 = deg.parse().unwrap();
            let tail: Vec<String> =
                ev.iter().rev().take(8).rev().map(|e| format!("{}{:.0}", if e.high { "^" } else { "v" }, (e.cycle as f64 / 40_000.0 * d) % 720.0)).collect();
            println!("      {}", tail.join(" "));
        }
    }
}

/// Sweep A/D inputs and list the OBD service 01 PIDs (or raw requests' answers) that move.
fn obd(image: &Image, args: &[String]) {
    // args[0] = channels (e.g. 0,1,2), args[1] = volts (e.g. 1.0,4.0), args[2] = OBD service 01
    // PIDs in hex (e.g. 0f,42). The engine held at 650 rpm with its sensors, except on
    // the channel swept; each PID asked on 0x7DF after 1.5 s and the 0x7E8 answers listed.
    // A channel, or CHANNEL.POSITION behind the multiplexer.
    type Input = (usize, Option<u32>);
    let chans: Vec<Input> = args[0]
        .split(',')
        .map(|c| match c.split_once('.') {
            Some((c, p)) => (c.parse().unwrap(), Some(p.parse().unwrap())),
            None => (c.parse().unwrap(), None),
        })
        .collect();
    let volts: Vec<f64> = args[1].split(',').map(|c| c.parse().unwrap()).collect();
    // args[2] "raw:HEX/HEX/..": these frames sent instead (40 ms apart), every 0x7E8 frame
    // after them listed.
    let raw: Vec<Vec<u8>> = args[2].strip_prefix("raw:").map_or(Vec::new(), |r| r.split('/').map(bytes).collect());
    let pids: Vec<u8> = if raw.is_empty() { args[2].split(',').map(|c| u8::from_str_radix(c, 16).unwrap()).collect() } else { vec![0; raw.len()] };
    let at_ms: f64 = std::env::var("ASK_MS").map_or(1500.0, |m| m.parse().unwrap());
    let rig = rig(image);
    let ask = |ch: Option<(Input, f64)>| -> Vec<String> {
        let mut board = rig.board.clone();
        let mut spec = rig.engine.clone().expect("the rig's engine");
        if let Some(((c, p), v)) = ch {
            let raw = adc(v);
            match p {
                Some(p) => board.muxed.push((c, p, raw)),
                None => board.analog.push((c, raw)),
            }
            spec.sensors.retain(|s| s.channel != c || (p.is_some() && s.position != p));
        }
        for (i, &p) in pids.iter().enumerate() {
            let f = raw.get(i).cloned().unwrap_or_else(|| vec![2, 1, p, 0, 0, 0, 0, 0]);
            board.can_in.push((1, cycles(at_ms + 40.0 * i as f64), 0, if raw.is_empty() { 0x7df } else { 0x7e0 }, f));
        }
        let mut sim = Sim::new(image, &board);
        sim.engine = Some(Engine::new(spec, &sim.chip.borrow(), 650.0, CPU_HZ).unwrap());
        sim.run(cycles(at_ms + 40.0 * pids.len() as f64 + 100.0));
        let sent: Vec<CanFrame> = sim.chip.borrow().can[1].sent.iter().filter(|f| f.id == 0x7e8).cloned().collect();
        if !raw.is_empty() {
            let from = cycles(at_ms);
            let all: String =
                sent.iter().filter(|f| f.cycle >= from).map(|f| f.data.iter().map(|b| format!("{b:02x}")).collect::<String>()).collect::<Vec<_>>().join(" ");
            return vec![all];
        }
        pids.iter()
            .map(|&p| {
                sent.iter().rev().find(|f| f.data.get(2) == Some(&p) && f.data.get(1) == Some(&0x41)).map_or("-".into(), |f| {
                    let n = (f.data[0] as usize).min(7);
                    f.data[3..=n].iter().map(|b| format!("{b:02x}")).collect::<String>()
                })
            })
            .collect()
    };
    let base = ask(None);
    println!(
        "base: {}",
        pids.iter().zip(base.iter().chain(std::iter::repeat(&String::new()))).map(|(p, v)| format!("{p:02x}={v}")).collect::<Vec<_>>().join(" ")
    );
    let runs: Vec<(Input, Vec<Vec<String>>)> = std::thread::scope(|sc| {
        let hs: Vec<_> = chans
            .iter()
            .map(|&c| {
                let (ask, volts) = (&ask, &volts);
                sc.spawn(move || (c, volts.iter().map(|&v| ask(Some((c, v)))).collect()))
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for (c, rs) in runs {
        let moved: Vec<String> = (0..rs[0].len())
            .filter(|&i| rs.iter().any(|r| r[i] != rs[0][i]))
            .map(|i| format!("{:02x}: {}", pids[i], rs.iter().map(|r| r[i].clone()).collect::<Vec<_>>().join(" / ")))
            .collect();
        let name = match c.1 {
            Some(p) => format!("AN{}.{p}", c.0),
            None => format!("AN{}", c.0),
        };
        println!("{name}: {}", if moved.is_empty() { "-".into() } else { moved.join(", ") });
    }
}

/// Sweep each A/D channel and list the RAM words that follow it.
fn adsweep(image: &Image, args: &[String]) {
    // For each A/D channel (args[0], default 0-31), set it to 0.5/1.5/3.5/4.5 V after
    // 1 s (engine held at 650 rpm, everything else 2.5 V), run 300 ms more, and list
    // the RAM words that follow it monotonically, with their values at each voltage.
    let chans: Vec<usize> = args.first().map_or((0..32).collect(), |x| x.split(',').map(|c| c.parse().unwrap()).collect());
    let levels: Vec<u16> = std::env::var("LEVELS").map_or(vec![102, 307, 512, 716, 921], |l| l.split(',').map(|x| x.parse().unwrap()).collect());
    let after: f64 = std::env::var("AFTER_MS").map_or(300.0, |m| m.parse().unwrap());
    let only: Vec<u32> = std::env::var("ONLY").map_or(Vec::new(), |l| l.split(',').map(num).map(|x| x as u32).collect());
    let rig = rig(image);
    let snapshot = |ch: Option<(usize, u16)>| -> Vec<u16> {
        let mut sim = Sim::new(image, &rig.board);
        let mechanics = EngineSpec { sensors: Vec::new(), throttle_motor: None, ..rig.engine.clone().expect("the rig's engine") };
        let e = Engine::new(mechanics, &sim.chip.borrow(), 650.0, CPU_HZ).unwrap();
        sim.engine = Some(e);
        sim.run(cycles(1000.0));
        if let Some((c, v)) = ch {
            sim.chip.borrow_mut().analog[c] = v;
        }
        sim.run(cycles(after));
        (0xffff_0000u32..0xffff_c000).step_by(2).map(|ad| sim.machine.peek(ad, 2).unwrap_or(0) as u16).collect()
    };
    let levels = &levels;
    let only = &only;
    let results: Vec<(usize, Vec<String>)> = std::thread::scope(|sc| {
        let hs: Vec<_> = chans
            .iter()
            .map(|&ch| {
                let snapshot = &snapshot;
                sc.spawn(move || {
                    let runs: Vec<Vec<u16>> = levels.iter().map(|&v| snapshot(Some((ch, v)))).collect();
                    let mut lines = Vec::new();
                    for i in 0..runs[0].len() {
                        let v: Vec<i64> = runs.iter().map(|r| i64::from(r[i])).collect();
                        let up = v.windows(2).all(|w| w[1] > w[0]);
                        let down = v.windows(2).all(|w| w[1] < w[0]);
                        let ad = 0xffff_0000u32 + 2 * i as u32;
                        if (up || down || only.contains(&ad)) && (only.is_empty() || only.contains(&ad)) {
                            lines.push(format!("{:#x}: {:?}", 0xffff_0000u32 + 2 * i as u32, v));
                        }
                    }
                    (ch, lines)
                })
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for (ch, lines) in results {
        println!("ch {ch}: {} words follow it", lines.len());
        for l in lines.iter().take(100000) {
            println!("   {l}");
        }
    }
}

/// List the map-lookup routines and the maps they read.
fn maps(image: &Image) {
    let (conv, found) = maps::find(image);
    for c in &conv {
        println!("routine {:#x}: table r{}, axes {:?} ({} calls)", c.routine, c.data, c.axes, c.calls);
    }
    for m in &found {
        let ax: Vec<String> = m.axes.iter().map(|x| format!("{:#x} u{}x{}", x.addr, 8 * x.size as u32, x.values.len())).collect();
        println!("{:#07x} axes [{}] element {:?} routine {:#x} inputs {:?}", m.data, ax.join(", "), m.element, m.routine, m.inputs);
    }
    println!("{} maps", found.len());
}

/// The CAN identifiers `args` name (`id[:s|r[:dlc]]`: s = this controller sends it, r = it
/// receives it).
fn known_ids(args: &[String]) -> Vec<can::Known> {
    args.iter()
        .map(|x| {
            let p: Vec<&str> = x.split(':').collect();
            can::Known { id: num(p[0]) as u16, sent: p.get(1).map(|d| *d == "s"), dlc: p.get(2).map(|d| num(d) as u8) }
        })
        .collect()
}

/// List the image's CAN identifier tables, matched against the known identifiers in `args`.
fn can(image: &Image, args: &[String]) {
    // Known identifiers: id[:s|r[:dlc]] (s = this controller sends it, r = receives).
    let known = known_ids(args);
    for t in can::find(image, &known) {
        let ids: Vec<String> = t
            .entries
            .iter()
            .map(|e| {
                format!(
                    "{:03x}{}{}",
                    e.id,
                    match e.sent {
                        Some(true) => ">",
                        Some(false) => "<",
                        None => "",
                    },
                    e.dlc.map_or(String::new(), |d| d.to_string())
                )
            })
            .collect();
        println!("{:#07x} {:?} stride {} known {} empty {} fields {:?}\n   [{}]", t.at, t.encoding, t.stride, t.known, t.empty, t.fields, ids.join(" "));
    }
}

/// List the routines that read or write a RAM range.
fn who(image: &Image, args: &[String]) {
    // Routines reading / writing addr..addr+len (known addresses), code outside args[2]..args[3].
    let (lo, len) = (num(&args[0]) as u32, num(&args[1]) as u32);
    let span = (num(&args[2]), num(&args[3]));
    let idx = flow::index(image, span);
    for (name, m) in [("read", &idx.reads), ("write", &idx.writes)] {
        for (ad, v) in m.range(lo..lo + len) {
            let r: Vec<String> = v.iter().map(|(r, at)| format!("{r:x}@{at:x}")).collect();
            println!("{name} {ad:#x}: {}", r.join(" "));
        }
    }
}

/// List the routines called with one of the constants in `args` and a RAM address.
fn sendcalls(image: &Image, args: &[String]) {
    // Calls given one of the small constants args[..] and a RAM address: (target, regs).
    let want: Vec<u32> = args.iter().map(|x| num(x) as u32).collect();
    let mut by: BTreeMap<u64, Vec<String>> = Default::default();
    for c in code::call_sites(image) {
        let Some(t) = c.target else { continue };
        let small = c.regs.iter().any(|(r, v)| (4..=7).contains(r) && v.constant().is_some_and(|x| want.contains(&x)));
        let ram = c.regs.iter().any(|(r, v)| (4..=7).contains(r) && v.constant().is_some_and(|x| x >= 0xfffe_0000));
        if small && ram {
            by.entry(t).or_default().push(format!("@{:#x} {}", c.at, c.describe().join(" ")));
        }
    }
    for (t, v) in by.iter().filter(|(_, v)| v.len() >= 2) {
        println!("{t:#x} x{}", v.len());
        for x in v.iter().take(12) {
            println!("   {x}");
        }
    }
}

/// List the routines called with many different small constants in one argument register.
fn argstats(image: &Image, args: &[String]) {
    // Routines called with many different small constants in one argument register.
    let mut m: BTreeMap<(u64, u8), BTreeMap<u32, usize>> = Default::default();
    for c in code::call_sites(image) {
        let Some(t) = c.target else { continue };
        for (r, v) in &c.regs {
            if let (4..=7, Some(x)) = (*r, v.constant())
                && x < 64
            {
                *m.entry((t, *r)).or_default().entry(x).or_default() += 1;
            }
        }
    }
    let (lo, hi, min) = (args.first().map_or(0, |x| num(x)), args.get(1).map_or(u64::MAX, |x| num(x)), args.get(2).map_or(8, |x| num(x) as usize));
    let mut v: Vec<_> = m.into_iter().filter(|((t, _), s)| s.len() >= min && (lo..hi).contains(t)).collect();
    v.sort_by_key(|(_, s)| std::cmp::Reverse(s.len()));
    for ((t, r), s) in v.iter().take(25) {
        println!("{t:#07x} r{r}: {} values {:?}", s.len(), s.keys().collect::<Vec<_>>());
    }
}

/// Vote for the RAM buffers of the CAN mailboxes a mailbox table uses.
fn bufvote(image: &Image, args: &[String]) {
    // args[0] = table base, args[1] = stride: vote for per-mailbox RAM buffers.
    let (base, stride) = (num(&args[0]), num(&args[1]));
    let mut idx = Vec::new();
    for i in 0..64u64 {
        if let Some(w) = image.u16(base + stride * i + 2)
            && w != 0
            && w & 0x1f == 0
        {
            idx.push(i);
        }
    }
    let consts: Vec<u32> = code::constants_in(image, 0xffff0000, 0xffffbfff).iter().filter(|c| c.at >= 0x20000).map(|c| c.value).collect();
    let mut votes: BTreeMap<(u32, u32), BTreeSet<u64>> = Default::default();
    for &c in &consts {
        for size in [8u32, 10, 12, 16] {
            for &i in &idx {
                for k in 0..size {
                    if let Some(b) = c.checked_sub(size * i as u32 + k) {
                        votes.entry((b, size)).or_default().insert(i);
                    }
                }
            }
        }
    }
    let mut v: Vec<_> = votes.into_iter().collect();
    v.sort_by_key(|(_, s)| std::cmp::Reverse(s.len()));
    println!("{} mailboxes in use: {idx:?}", idx.len());
    for ((b, size), s) in v.iter().take(12) {
        println!("base {b:#x} size {size}: {} mailboxes {:?}", s.len(), s);
    }
}

/// Trace the CAN messages of the best identifier table: handlers, buffers, signals, writes.
fn flows(image: &Image, args: &[String]) {
    // args[..] = known ids as for "can"; traces the transmission messages.
    let known = known_ids(args);
    let tables = can::find(image, &known);
    let Some(t) = tables.iter().max_by_key(|t| (t.fields.len(), t.known)) else { return };
    println!("table {:#x} base {:#x}", t.at, can::table_base(image, t));
    let rx: Vec<u16> = t.entries.iter().filter(|e| e.sent.is_some()).map(|e| e.id).collect();
    let span = can::data_span(image, t);
    println!("data span {:#x}..{:#x}", span.0, span.1);
    let idx = flow::index(image, span);
    for f in can::message_flows(image, t, &rx, span, &idx) {
        println!("{:03x} mailbox {:?} handlers {:x?} buffer {:x?} ({}) unused {:?}", f.id, f.mailbox, f.handlers, f.buffer, f.buffer_from, f.unused);
        for x in can::sent_signals(&f) {
            let m: Vec<String> = x.masks.iter().map(|m| format!("{m:02x}")).collect();
            println!("     B{:?} [{}] = {}   ~ {}", x.bytes, m.join(" "), x.value, can::shape(&x.value));
        }
        for w in &f.writes {
            println!("     {:#010x} {}B <- {:?}  @{:#x}", w.addr.unwrap_or(0), w.size, w.from, w.at);
        }
    }
}

/// List where the code compares a value with the word `args[0]` and where it goes when equal.
fn dispatch(image: &Image, args: &[String]) {
    for d in flow::dispatch(image, (0, 0x20000), num(&args[0]) as u32) {
        println!("{d:x?}");
    }
}

/// Trace a routine: what it reads, writes, fills and calls.
fn trace(image: &Image, args: &[String]) {
    // args[0] = routine, args[1] = buffer, args[2] = length (0: none)
    let len = num(&args[2]) as u8;
    let buf = (len > 0).then(|| (num(&args[1]) as u32, len));
    let t = flow::trace(image, num(&args[0]), buf, &[]);
    println!("ends {:#x}; reads {:x?}", t.end, t.reads);
    for w in &t.writes {
        println!("  write {:#x} {} <- bytes {:?}   ({:#x} {})", w.addr.unwrap_or(0), w.size, w.from, w.at, w.text);
    }
    for f in &t.fills {
        println!("  fill {:?} at {:#x} = {}", f.bytes, f.at, f.value);
    }
    for c in &t.calls {
        println!("  call {:x?} at {:#x} args {:?}", c.target, c.at, c.args);
    }
    if buf.is_none() {
        println!("  other reads: {:x?}", t.other_reads);
    }
}

/// List the constants the code loads that fall between `args[0]` and `args[1]`.
fn consts(image: &Image, args: &[String]) {
    for c in code::constants_in(image, num(&args[0]) as u32, num(&args[1]) as u32) {
        println!("{:#07x} {:#010x} {}", c.at, c.value, c.text);
    }
}

/// List the checksums found in the image.
fn checksums(image: &Image) {
    for f in checksum::find(image) {
        println!("{f:?}");
    }
}

/// List the literal-pool slots holding the address `args[0]` and the code that loads them.
fn refs(image: &Image, args: &[String]) {
    for r in code::references(image, num(&args[0]) as u32) {
        println!("{r:?}");
    }
}

/// List the calls to the routine at `args[0]`, with their arguments.
fn calls(image: &Image, args: &[String]) {
    let t = num(&args[0]);
    for c in code::call_sites(image).into_iter().filter(|c| c.target == Some(t)) {
        println!("{:#x}: {}", c.at, c.describe().join("  "));
    }
}

/// Run the routine at `args[0]` with r0, r1, .. set from `args[1..]` and print r0..r7.
fn callfn(image: &Image, args: &[String]) {
    let mut m = Machine::new(image);
    m.r[15] = 0xffff_7f00;
    for (i, v) in args[1..].iter().enumerate() {
        m.r[i] = num(v) as u32;
    }
    m.history_len = 200;
    m.call(num(&args[0]) as u32);
    let s = m.run(100_000);
    println!("path {:x?}", m.history);
    println!("{s:?} r0..r7 {:x?}", &m.r[..8]);
}

/// Disassemble `args[1]` instructions from `args[0]`.
fn dis(image: &Image, args: &[String]) {
    for i in sh::disassemble(image, num(&args[0]), args[1].parse().unwrap()) {
        println!("{:#07x} {}", i.addr, i.text);
    }
}
