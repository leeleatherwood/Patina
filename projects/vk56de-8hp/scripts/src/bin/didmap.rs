//! Map Nissan enhanced DIDs (mode 22, after the 10 C0 session) to the RAM they read, by
//! driving the emulated ECM directly: inject each request, read the reply off the CAN
//! controller, and snapshot RAM in the same run so the correlation is consistent.
//!
//! `cargo run --release --bin didmap -- ROM [START END]`

use patina_re::{
    plant::engine::Controls,
    rig::EcuState,
    sh::sh7058::board::{Sim, cycles},
    sh::sh7058::chip::CanFrame,
};
use vk56de_8hp_scripts::{hex, image, ram, rig};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let image = image(&args[0]);
    let start = args.get(1).and_then(|s| u16::from_str_radix(s, 16).ok()).unwrap_or(0x1100u16);
    let end = args.get(2).and_then(|s| u16::from_str_radix(s, 16).ok()).unwrap_or(0x15ffu16);

    // The image's board and engine, its software's holds applied (a valid key: it runs).
    let rig = rig(&image);
    let mut sim = rig.start(&image, &EcuState::default()).expect("start");
    if let Some(e) = sim.engine.as_mut() {
        e.controls = Controls { starter: true, coolant_c: 88.0, intake_c: 30.0, ..Controls::default() };
    }
    // Crank, then idle.
    sim.run(cycles(1200.0));
    if let Some(e) = sim.engine.as_mut() {
        e.controls.starter = false;
    }
    sim.run(cycles(2500.0));

    let inject = |sim: &mut Sim, mut data: Vec<u8>| {
        data.resize(8, 0x55); // OBD CAN frames are 8 bytes
        let cyc = sim.machine.cycle;
        sim.chip.borrow_mut().receive(1, CanFrame { cycle: cyc, id: 0x7e0, data });
    };
    // Last 0x7E8 reply across both controllers.
    let reply = |sim: &mut Sim| -> Option<Vec<u8>> {
        let mut chip = sim.chip.borrow_mut();
        let mut out = None;
        for k in 0..chip.can.len() {
            if let Some(f) = chip.can[k].sent.iter().rfind(|f| f.id == 0x7e8) {
                out = Some(f.data.clone());
            }
            chip.can[k].sent.clear();
        }
        out
    };

    // Request/response helper: inject, then run in small slices until a 0x7E8 reply arrives.
    let exchange = |sim: &mut Sim, req: Vec<u8>| -> Option<Vec<u8>> {
        inject(sim, req);
        for _ in 0..60 {
            sim.run(cycles(10.0));
            if let Some(d) = reply(sim) {
                return Some(d);
            }
        }
        None
    };
    exchange(&mut sim, vec![0x02, 0x10, 0xc0]); // open the enhanced session

    if args.get(1).map(|s| s == "reads").unwrap_or(false) {
        // For each DID, record which RAM data addresses (0xffff0000+) its handler reads.
        for a in 0xffff_0000u32..0xffff_c000 {
            sim.machine.watch.insert(a);
        }
        sim.machine.watch_reads = true;
        for (n, did) in (0x1100u16..=0x13ff).enumerate() {
            if n % 15 == 0 {
                exchange(&mut sim, vec![0x02, 0x10, 0xc0]);
            }
            sim.machine.watched_reads.clear();
            if exchange(&mut sim, vec![0x03, 0x22, (did >> 8) as u8, did as u8]).map(|d| d.get(1) == Some(&0x62)).unwrap_or(false) {
                // Distinct RAM addresses read, excluding the shared sensor/scale block 0xffff9000-0xffff90ff.
                let mut addrs: Vec<u32> = sim.machine.watched_reads.iter().map(|a| a.addr).filter(|&a| !(0xffff_9000..0xffff_9100).contains(&a)).collect();
                addrs.sort_unstable();
                addrs.dedup();
                println!("DID {did:04X}: {}", addrs.iter().map(|a| format!("{a:08X}")).collect::<Vec<_>>().join(" "));
            }
        }
        return;
    }

    if args.get(1).map(|s| s == "src").unwrap_or(false) {
        // Capture the generic DID handler's registers (RAM source base) per DID.
        sim.machine.stop_at.insert(0x41d90);
        for did in [0x1101u16, 0x1105, 0x1109, 0x1209, 0x1102, 0x1110] {
            exchange(&mut sim, vec![0x02, 0x10, 0xc0]);
            inject(&mut sim, vec![0x03, 0x22, (did >> 8) as u8, did as u8]);
            let mut hit = false;
            for _ in 0..60 {
                sim.run(cycles(2.0));
                if sim.machine.pc == 0x41d90 {
                    hit = true;
                    break;
                }
            }
            let r = sim.machine.r;
            println!(
                "DID {did:04X} hit={hit} pc={:05x} r4={:08x} r5={:08x} r6={:08x} r10={:08x} r11={:08x} r12={:08x}",
                sim.machine.pc, r[4], r[5], r[6], r[10], r[11], r[12]
            );
            sim.machine.stop_at.remove(&0x41d90);
            sim.run(cycles(40.0)); // flush
            sim.machine.stop_at.insert(0x41d90);
        }
        return;
    }

    if args.get(1).map(|s| s == "trace").unwrap_or(false) {
        sim.machine.history_len = 400;
        exchange(&mut sim, vec![0x03, 0x22, 0x11, 0x05]); // a scaled DID
        let h: Vec<String> = sim.machine.history.iter().rev().take(400).rev().map(|pc| format!("{pc:x}")).collect();
        println!("{}", h.join(" "));
        return;
    }

    // Snapshot RAM once, mid-scan, so dynamic values line up reasonably.
    let ram = ram(&sim);

    let mut results = Vec::new();
    for (n, did) in (start..=end).enumerate() {
        if n % 15 == 0 {
            exchange(&mut sim, vec![0x02, 0x10, 0xc0]); // keep the session alive
        }
        if let Some(d) = exchange(&mut sim, vec![0x03, 0x22, (did >> 8) as u8, did as u8]) {
            // Single frame: [len, 0x62, hi, lo, data...]; skip negatives (0x7F).
            if d.get(1) == Some(&0x62) {
                let len = (d[0] & 0x0f) as usize;
                let val = &d[4..(1 + len).min(d.len())];
                results.push((did, val.to_vec()));
            }
        }
    }

    // Correlate each value with the RAM snapshot.
    let base = 0xffff_0000u32;
    let mut named = 0;
    for (did, val) in &results {
        if val.len() < 2 {
            println!("DID {did:04X}: {} (1 byte, ambiguous)", hex(val));
            continue;
        }
        let hits: Vec<usize> = (0..ram.len().saturating_sub(val.len())).filter(|&i| ram[i..i + val.len()] == val[..]).collect();
        match hits.len() {
            1 => {
                println!("DID {did:04X}: {} -> 0x{:08X}", hex(val), base + hits[0] as u32);
                named += 1;
            }
            0 => println!("DID {did:04X}: {} -> (scaled/derived)", hex(val)),
            n => println!("DID {did:04X}: {} -> {n} candidates", hex(val)),
        }
    }
    println!("--- {} of {} multi-byte DIDs located to a single RAM address", named, results.iter().filter(|(_, v)| v.len() >= 2).count());
}
