//! The 2011 QX56's own engine controller (VK56VD, software 11LS2E, read from the truck) in its
//! virtual car: key on, then cranked, it starts and idles in closed loop with no trouble code
//! from a device it talks to (injector drivers, VVEL module, valve timing), and it drives: away
//! from rest through the gears, a full-pedal pull, a coast and a hard stop, without stalling and
//! with its fuel rail on the pump it drives (no rail pressure code).
//! On an 11LS2E image in a project's `images/` (skipped without it).

use patina_defs::Library;
use patina_re::{Image, rig::EcuState};
use patina_sim::Range;
use patina_virtual::session::{Schedule, Session};

/// The QX56 in its virtual car, key on for 2 s and started as a driver does; `None` without an
/// 11LS2E image.
fn started() -> Option<Session> {
    let lib = Library::load_default().expect("defs");
    let Some(path) = patina_re::rig::find_image(&lib, "11LS2E") else {
        eprintln!("no image of software 11LS2E in a project's images/: skipped");
        return None;
    };
    let img = Image::new(std::fs::read(path).expect("the 11LS2E image"));
    let mut s = Session::open(&lib, &patina_vendor::behaviors(&[&patina_nissan::Nissan]), img, Some("nissan-qx56-2011"), &EcuState::default(), None)
        .expect("session");
    // Key on, engine stopped, then a driver's start: the ECM sees it on its start-signal input
    // (the board's `starter` switch) and takes its air flow meter into its air model.
    s.stop_cranking();
    s.run(2000.0, 2000.0, &Schedule::default()).expect("key on");
    s.start();
    Some(s)
}

#[test]
fn the_11ls2e_starts_and_idles_in_closed_loop() {
    let Some(mut s) = started() else { return };
    // A minute: with its intake cam timing read 75° of crank off, P0011 / P0021 came at 14 s,
    // the VVEL control went to its fail-safe and the idle stalled near 28 s.
    let lines = s.run(60_000.0, 1000.0, &Schedule::default()).expect("start and idle");
    let idle = &lines[20..];
    assert!(idle.iter().all(|l| (600.0..900.0).contains(&l.rpm)), "idles: {:?}", lines.iter().map(|l| l.rpm as i32).collect::<Vec<_>>());
    let lambda = idle.iter().filter_map(|l| l.lambda).sum::<f64>() / idle.len() as f64;
    assert!((0.95..1.05).contains(&lambda), "near stoichiometric: λ {lambda:.3}");
    // In closed loop on both banks (01 03: 02 02), short-term trims within ±10 % (01 06, 01 08).
    let answer = s.obd(0x7e0, &[0x01, 0x03, 0x06, 0x08], 200.0).expect("OBD");
    let data = &answer.iter().find(|(id, _)| *id == 0x7e8).expect("the ECM answers").1;
    assert_eq!(&data[..4], &[0x41, 0x03, 0x02, 0x02], "closed loop: {data:02x?}");
    for (pid, i) in [(0x06u8, 5usize), (0x08, 7)] {
        assert_eq!(data[i - 1], pid, "{data:02x?}");
        let trim = (data[i] as f64 - 128.0) / 1.28;
        assert!(trim.abs() < 10.0, "PID {pid:02x}: trim {trim:.1} %");
    }
    // The valve timing as the ECM measures it (0xFFFE9D3A, high byte) where its calibration
    // expects it (200), and the VVEL control in its normal mode (0xFFFEA6F2: 5, not 7).
    assert!((195..=205).contains(&s.peek(0xfffe_9d3a, 1)), "valve timing {}", s.peek(0xfffe_9d3a, 1));
    assert_eq!(s.peek(0xfffe_a6f2, 1), 5, "VVEL mode");
    // No stored code; pending, only the blank EEPROM's P0603.
    let stored: Vec<String> = s.codes(3).expect("03").into_iter().flat_map(|(_, c)| c).collect();
    assert!(stored.is_empty(), "stored: {stored:?}");
    let pending: Vec<String> = s.codes(7).expect("07").into_iter().flat_map(|(_, c)| c).collect();
    assert!(pending.iter().all(|c| c == "P0603"), "pending: {pending:?}");
}

#[test]
fn the_11ls2e_drives_and_survives_a_hard_stop() {
    let Some(mut s) = started() else { return };
    // Away from rest to about 90 km/h, a full-pedal pull, the pedal lifted at 110 km/h, a coast
    // in 7th, then a hard stop. With a manifold emptying faster than the ECM's model of it
    // (8 L) the stop starved the engine: the ECM held its injectors at their minimum pulse
    // while the air rose, λ passed 1.6 and it stalled at about 600 rpm; the lift from full
    // pedal misfired rich for a quarter second.
    let schedule = Schedule {
        brake: vec![(0.0, 1.0), (12_000.0, 0.0), (67_000.0, 0.5)],
        range: vec![(10_000.0, Range::Drive)],
        pedal: vec![(13_000.0, 0.35), (40_000.0, 0.2), (48_000.0, 0.8), (56_000.0, 0.0)],
        ..Schedule::default()
    };
    let lines = s.run(78_000.0, 250.0, &schedule).expect("the drive");
    let rpm: Vec<i32> = lines.iter().map(|l| l.rpm as i32).collect();
    assert!(lines[8..].iter().all(|l| l.rpm > 400.0), "never stalls: {rpm:?}");
    let top = lines.iter().filter_map(|l| l.speed_kmh).fold(0.0, f64::max);
    assert!(top > 100.0, "top speed {top:.0} km/h");
    assert!(lines.iter().any(|l| l.nodes.iter().any(|n| n.contains("gear 7"))), "reaches 7th");
    let end = lines.last().expect("lines");
    assert!(end.speed_kmh.unwrap_or(0.0) < 1.0, "stopped: {:?} km/h", end.speed_kmh);
    assert!((550.0..900.0).contains(&end.rpm), "idles in gear at the end: {rpm:?}");
    // No stored code; pending, only the blank EEPROM's P0603. With the rail a pressure by engine
    // speed rather than the pump the ECM drives, P0088 was pending after the light cruise and
    // P0087 after the full-pedal pull.
    let stored: Vec<String> = s.codes(3).expect("03").into_iter().flat_map(|(_, c)| c).collect();
    assert!(stored.is_empty(), "stored: {stored:?}");
    let pending: Vec<String> = s.codes(7).expect("07").into_iter().flat_map(|(_, c)| c).collect();
    assert!(pending.iter().all(|c| c == "P0603"), "pending: {pending:?}");
}
