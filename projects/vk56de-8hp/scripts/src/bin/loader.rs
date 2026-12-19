//! Debug a controller's reprogramming path on its rig, unpaced: key on, engine stopped,
//! single-frame diagnostic requests sent at set times on the diagnostic CAN controller, every
//! frame it sends back printed, and where the CPU is.
//!
//! `cargo run --release --bin loader -- IMAGE [MS:HEX ...] [until=MS] [trace=N] [all=MS]`
//! e.g. `2000:1085 2100:2781 2300:278211223344`. Requests are single ISO-TP frames
//! (`len` byte added, padded to 8).

use std::{cell::RefCell, collections::VecDeque, rc::Rc};

use patina_re::{
    rig::EcuState,
    sh::sh7058::board::{CanPeer, cycles},
    sh::sh7058::chip::CanFrame,
};
use vk56de_8hp_scripts::{bytes, hex, image, rig};

struct Script {
    k: usize,
    /// Print every controller's frames from `from` ms on.
    all: bool,
    from: u64,
    plan: VecDeque<(u64, Vec<u8>)>,
}

impl CanPeer for Script {
    fn tick(&mut self, ms: u64, sent: &[(usize, CanFrame)], _: Option<f64>, out: &mut Vec<(usize, CanFrame)>) {
        for (k, f) in sent {
            if (*k == self.k && (0x7e0..=0x7ef).contains(&f.id)) || (self.all && ms >= self.from) {
                println!("{ms:>7} ms  <- {k}:{:03X} {}", f.id, hex(&f.data));
            }
        }
        while self.plan.front().is_some_and(|(at, _)| *at <= ms) {
            let (_, req) = self.plan.pop_front().unwrap();
            let mut data = vec![req.len() as u8];
            data.extend(&req);
            data.resize(8, 0);
            println!("{ms:>7} ms  -> 7E0 {}", hex(&data));
            out.push((self.k, CanFrame { cycle: 0, id: 0x7e0, data }));
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let image = image(&args[0]);
    let rig = rig(&image);
    let mut sim = rig.start(&image, &EcuState::default()).unwrap();
    let (mut until, mut trace, mut all, mut from) = (5000u64, 0usize, false, 0u64);
    let mut plan = VecDeque::new();
    for a in &args[1..] {
        if let Some(v) = a.strip_prefix("until=") {
            until = v.parse().unwrap();
        } else if let Some(v) = a.strip_prefix("watch=") {
            let at = u32::from_str_radix(v, 16).unwrap();
            sim.machine.watch.insert(at);
            sim.machine.watch_reads = true;
        } else if let Some(v) = a.strip_prefix("all=") {
            (all, from) = (true, v.parse().unwrap());
        } else if let Some(v) = a.strip_prefix("trace=") {
            trace = v.parse().unwrap();
        } else {
            let (ms, hex) = a.split_once(':').expect("MS:HEX");
            plan.push_back((ms.parse().unwrap(), bytes(hex)));
        }
    }
    let script = Rc::new(RefCell::new(Script { k: rig.diagnostic_can, all, from, plan }));
    sim.peers.push(Box::new(script.clone()));
    sim.machine.history_len = trace;
    let mut ms = 0;
    let (mut last_fed, mut max_gap) = (0u64, (0.0f64, 0u64));
    while ms < until {
        let end = sim.machine.cycle + cycles(1.0);
        while sim.machine.cycle < end {
            if let Some(s) = sim.run(end - sim.machine.cycle) {
                println!("stopped at {ms} ms: {s:?} pc {:#x}", sim.machine.pc);
                let h: Vec<String> = sim.machine.history.iter().map(|a| format!("{a:x}")).collect();
                println!("last: {}", h.join(" "));
                let ram: Vec<String> = (0..0x400u32).map(|i| format!("{:02x}", sim.machine.peek(0xffff_0800 + i, 1).unwrap_or(0))).collect();
                println!("ram 0xffff0800: {}", ram.concat());
                return;
            }
        }
        ms += 1;
        let fed = sim.chip.borrow().fed_at;
        if fed != last_fed {
            let gap = (fed - last_fed) as f64 * 1000.0 / patina_re::sh::sh7058::board::CPU_HZ as f64;
            if gap > max_gap.0 && ms > 300 {
                max_gap = (gap, ms);
            }
            last_fed = fed;
        }
        if ms % 500 == 0 {
            println!("{ms:>7} ms  pc {:#07x} sr {:#x} vbr {:#x}", sim.machine.pc, sim.machine.sr, sim.machine.vbr);
        }
    }
    let h: Vec<String> = sim.machine.history.iter().map(|a| format!("{a:x}")).collect();
    println!("last: {}", h.join(" "));
    println!("longest gap between watchdog feeds: {:.1} ms, ending at {} ms", max_gap.0, max_gap.1);
    println!("taken: {:?}", sim.machine.taken);
    let chip = sim.chip.borrow();
    for a in [
        0xffff_f440u32,
        0xffff_f442,
        0xffff_f444,
        0xffff_f446,
        0xffff_f448,
        0xffff_f454,
        0xffff_f45c,
        0xffff_f460,
        0xffff_f462,
        0xffff_f464,
        0xffff_f400,
        0xffff_ed00,
        0xffff_ed02,
        0xffff_ed04,
        0xffff_ed06,
        0xffff_ed08,
        0xffff_ed0a,
        0xffff_ed0c,
    ] {
        print!("{a:#x}={:#06x} ", chip.io.get(a, 2));
    }
    println!();
    for (k, c) in chip.can.iter().enumerate() {
        let boxes: Vec<String> = chip.mailboxes(k).filter(|b| b.2 != 7).map(|(n, id, mbc)| format!("{n}:{id:03X}/{mbc}")).collect();
        println!("can {k} at {:#x}: mcr {:#x} dropped {} boxes {}", c.base, chip.io.get(c.base, 2), c.dropped.len(), boxes.join(" "));
    }
    let mut pcs: std::collections::BTreeMap<(bool, u32, u32), (usize, u32)> = Default::default();
    for (w, acc) in sim.machine.watched.iter().map(|a| (true, a)).chain(sim.machine.watched_reads.iter().map(|a| (false, a))) {
        let e = pcs.entry((w, acc.addr, acc.pc)).or_default();
        e.0 += 1;
        e.1 = acc.value;
    }
    for ((w, addr, pc), (n, last)) in pcs {
        println!("{} {addr:#x} at {pc:#x}: {n}x, last {last:#x}", if w { "write" } else { "read " });
    }
    for op in sim.flash.borrow().ops.iter().take(8) {
        println!("flash {op:?}");
    }
}
