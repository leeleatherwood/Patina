//! The bring-up report on real images (software 9GC4B and 12587603, from the projects'
//! `images/`; each test is skipped without its image).

use patina_re::{
    Image,
    board::Frame,
    bringup,
    rig::{self, EcuState},
};

fn image(software: &str) -> Option<Vec<u8>> {
    std::fs::read(patina_re::rig::find_image(&patina_defs::Library::load_default().ok()?, software)?).ok()
}

/// A single-frame diagnostic request to 0x7E0 on CAN controller `k`.
fn request(k: usize, at_ms: f64, bytes: &[u8]) -> (f64, Frame) {
    let mut data = vec![bytes.len() as u8];
    data.extend(bytes);
    data.resize(8, 0);
    (at_ms, Frame { bus: k, id: 0x7e0, data })
}

/// The 9GC4B handed to its boot loader (`10 85`, `27 81`) on a chip without ATU channel 1's
/// counter B: the loader's tick (vector 96, handler 0xCF0) is installed and never comes —
/// what the bring-up report exists to show.
#[test]
fn the_loaders_missing_tick_is_named() {
    let Some(bytes) = image("9GC4B") else {
        eprintln!("no image of software 9GC4B in a project's images/: skipped");
        return;
    };
    let lib = patina_defs::Library::load_default().unwrap();
    let rig = rig::for_image(&lib, &bytes).unwrap();
    let mut sim = rig.start(&Image::new(bytes), &EcuState::default()).unwrap();
    sim.chip.borrow_mut().timers.retain(|t| t.name != "1B");
    let k = rig.diagnostic_can;
    let r = bringup::observe(&mut sim, 3000.0, &[request(k, 2000.0, &[0x10, 0x85]), request(k, 2100.0, &[0x27, 0x81])]);
    assert!(r.stop.is_none(), "{:?}", r.stop);
    assert!(r.vbrs.contains(&0), "the loader runs with VBR 0: {:x?}", r.vbrs);
    let v96 = r.never_taken.iter().find(|v| v.vector == 96 && v.vbr == 0);
    assert!(v96.is_some_and(|v| v.handler == 0xcf0), "vector 96 → 0xCF0 never taken: {:#?}", r.never_taken);
    // The application answered before the hand-off.
    assert!(r.sent.iter().any(|s| s.bus == k && s.id == 0x7e8), "{:?}", r.sent.iter().map(|s| s.id).collect::<Vec<_>>());

    // With the counter, the tick comes.
    let bytes = image("9GC4B").unwrap();
    let mut sim = rig.start(&Image::new(bytes), &EcuState::default()).unwrap();
    let r = bringup::observe(&mut sim, 3000.0, &[request(k, 2000.0, &[0x10, 0x85]), request(k, 2100.0, &[0x27, 0x81])]);
    assert!(r.taken.iter().any(|v| v.vector == 96 && v.taken > 0), "{:#?}", r.taken);
    assert!(!r.never_taken.iter().any(|v| v.vector == 96 && v.vbr == 0));
}

/// The 9GC4B's application: it boots, feeds its board's watchdog, sends its periodic
/// messages and answers a trouble-code request.
#[test]
fn the_9gc4b_application_reports() {
    let Some(bytes) = image("9GC4B") else {
        eprintln!("no image of software 9GC4B in a project's images/: skipped");
        return;
    };
    let lib = patina_defs::Library::load_default().unwrap();
    let rig = rig::for_image(&lib, &bytes).unwrap();
    let mut sim = rig.start(&Image::new(bytes), &EcuState::default()).unwrap();
    let r = bringup::observe(&mut sim, 1500.0, &[]);
    assert!(r.stop.is_none());
    let w = r.watchdog.as_ref().expect("the board has a watchdog");
    assert!(w.count > 100 && w.longest_ms < 300.0, "{w:?}");
    assert!(r.sent.iter().filter(|s| s.period_ms > 0.0).count() >= 3, "{:?}", r.sent);
    assert!(r.reset_due_ms.is_none());
    let codes = bringup::ask_codes(&mut sim, 0x03, 300.0).expect("an answer to mode 03");
    eprintln!("stored codes: {codes:02x?}");
}

/// The P59 (CPU32, J1850) through the same report.
#[test]
fn the_p59_reports() {
    let Some(bytes) = image("12587603") else {
        eprintln!("no image of software 12587603 in a project's images/: skipped");
        return;
    };
    let lib = patina_defs::Library::load_default().unwrap();
    let rig = rig::for_image(&lib, &bytes).unwrap();
    let mut pcm = rig.start32(&Image::new(bytes)).unwrap();
    let r = bringup::observe(&mut pcm, 1000.0, &[]);
    assert!(r.stop.is_none(), "{:?}", r.stop);
    assert!(!r.taken.is_empty(), "interrupts with their own handlers are taken");
    assert!(r.watchdog.as_ref().is_some_and(|w| w.count > 10), "{:?}", r.watchdog);
    let codes = bringup::ask_codes(&mut pcm, 0x03, 300.0).expect("an answer to mode 03");
    eprintln!("stored codes: {codes:02x?}");
}

/// The 2014 Tribeca's 5EAT transmission controller (Denso, SH7058S, calibration 08FB2WA0;
/// projects/tribeca-5eat/, BRING-UP.md): its boot block waits on the NMI pin's level (ICR bit 15,
/// 0xC2E), clears RAM by DMA (channel 0's transfer end, 0x81D8) and counts seven watchdog
/// interval-timer overflows listening for a reprogramming request (0x820) before the
/// application runs on the compare-match timer's tick.
#[test]
fn the_5eat_tcu_boots() {
    let Some(bytes) = image("08FB2WA0") else {
        eprintln!("no image of software 08FB2WA0 in a project's images/: skipped");
        return;
    };
    let lib = patina_defs::Library::load_default().unwrap();
    let rig = rig::for_image(&lib, &bytes).unwrap();
    let mut sim = rig.start(&Image::new(bytes), &EcuState::default()).unwrap();
    let r = bringup::observe(&mut sim, 2000.0, &[]);
    assert!(r.stop.is_none(), "{:?}", r.stop);
    let waits = [(0xc2e, 0xc34), (0x81d8, 0x81dc), (0x7f8, 0x832)];
    assert!(!r.spins.iter().any(|s| waits.iter().any(|&(a, b)| s.from <= b && s.to >= a)), "still in a boot wait: {:#x?}", r.spins);
    let icr = sim.chip.borrow().io.uses.get(&0xffff_ed18).map_or(0, |u| u.reads);
    assert_eq!(icr, 1, "the NMI level is read once, at reset: no restart");
    let ticks = r.interrupts.get(&188).copied().unwrap_or(0);
    assert!(ticks > 1500, "the compare-match timer's 1 ms tick runs the application: {ticks}");
}
