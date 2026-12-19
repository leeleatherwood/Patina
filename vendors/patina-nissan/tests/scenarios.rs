//! End-to-end: the Armada VK56DE ECM (as defined in `defs/`) against the 5AT, 7AT and 9AT,
//! all built from definition files with this crate's behaviours.

use patina_core::{GearReport, GearState};
use patina_defs::Library;
use patina_sim::{SimSetup, Simulation, scenario};

const VEHICLE: &str = "nissan-armada-2011";

fn lib() -> Library {
    Library::load(concat!(env!("CARGO_MANIFEST_DIR"), "/../../defs")).unwrap_or_else(|e| panic!("{e}"))
}

fn build(setup: SimSetup) -> Simulation {
    Simulation::build(&lib(), &patina_vendor::behaviors(&[&patina_nissan::Nissan]), &setup).unwrap_or_else(|e| panic!("{e}"))
}

fn sim(trans: &str, report: GearReport) -> Simulation {
    build(SimSetup::vehicle(VEHICLE).transmission(trans).gear_report(report))
}

/// The baseline: the stock 5AT pairing must come out clean.
#[test]
fn stock_5at_drive_cycle_is_clean() {
    let mut s = build(SimSetup::vehicle(VEHICLE));
    assert_eq!(s.gearbox.report, GearReport::True, "default for a 5AT behind this ECM");
    let r = scenario::launch_and_cruise(&mut s);

    assert!(r.ecm_dtcs.is_empty(), "ECM DTCs: {:?}", r.ecm_dtcs);
    assert!(r.tcu_faults.is_empty(), "TCU faults: {:?}", r.tcu_faults);
    assert!(!r.tcu_limp);
    assert!(r.top_speed_mph >= 74.0, "top speed {:.1}", r.top_speed_mph);
    assert_eq!(r.highest_gear, 5);
    assert_eq!(r.final_gear, 1, "back in 1st after stopping");
    assert_eq!(r.ecm.invalid_gear_codes, 0);
    for g in 1..=5 {
        assert!(r.ecm.gears_seen.contains(&GearState::Forward(g)), "ECM never saw {g}");
    }
    assert_eq!(r.ecm.cut_episodes as usize, r.upshifts, "every upshift's torque cut should be applied");
}

/// The 7AT dry run: this ECM already understands gears 1–7, so true gears work.
#[test]
fn seven_speed_with_true_gears_is_clean() {
    let mut s = build(SimSetup::vehicle(VEHICLE).transmission("re7r01b"));
    assert_eq!(s.gearbox.report, GearReport::True, "default: the ECM understands 7");
    let r = scenario::launch_and_cruise(&mut s);

    assert!(r.ecm_dtcs.is_empty(), "ECM DTCs: {:?}", r.ecm_dtcs);
    assert!(r.tcu_faults.is_empty());
    assert_eq!(r.highest_gear, 7);
    assert_eq!(r.ecm.invalid_gear_codes, 0);
    assert!(r.ecm.gears_seen.contains(&GearState::Forward(7)));
    assert_eq!(r.ecm.cut_episodes as usize, r.upshifts);
}

/// Why the virtual gear exists: sent as-is, 8th reads as 1st and 9th as reverse, and the
/// ECM stops applying the torque cut on the top upshifts.
#[test]
fn nine_speed_with_true_gears_confuses_the_ecm() {
    let mut s = sim("jr913e", GearReport::True);
    let r = scenario::launch_and_cruise(&mut s);

    assert_eq!(r.highest_gear, 9, "the scenario must reach 9th");
    assert!(r.ecm.invalid_gear_codes > 0, "gear 8 is outside the ECM's codes");
    assert!(r.ecm.reverse_while_moving_ms > 0, "gear 9 is the ECM's reverse code");
    assert!(
        (r.ecm.cut_episodes as usize) < r.upshifts,
        "7→8 and 8→9 look like downshifts / reverse, so their cuts are dropped \
         ({} cuts for {} upshifts)",
        r.ecm.cut_episodes,
        r.upshifts
    );
}

/// Option 1 in miniature: the TCU reports virtual gears and the ECM is untouched. The cap
/// defaults to the size of the ECM's ratio table (5).
#[test]
fn nine_speed_with_virtual_gears_is_clean() {
    let mut s = build(SimSetup::vehicle(VEHICLE).transmission("jr913e"));
    assert_eq!(s.gearbox.report, GearReport::Virtual { cap: 5 }, "default cap");
    let r = scenario::launch_and_cruise(&mut s);

    assert_eq!(r.highest_gear, 9);
    assert!(r.ecm_dtcs.is_empty(), "ECM DTCs: {:?}", r.ecm_dtcs);
    assert!(r.tcu_faults.is_empty());
    assert_eq!(r.ecm.invalid_gear_codes, 0);
    assert_eq!(r.ecm.reverse_while_moving_ms, 0);
    assert!(r.ecm.gears_seen.iter().all(|g| matches!(g, GearState::Forward(1..=5))), "ECM saw {:?}", r.ecm.gears_seen);
    assert_eq!(r.ecm.cut_episodes as usize, r.upshifts, "every upshift, including 7→8 and 8→9, gets its torque cut");
}

/// The bench check the plan calls for: if the ECM did compare rpm against its ratio table,
/// reporting "5th" while in 9th would trip it. The stock 5AT must not.
#[test]
fn hypothetical_ratio_monitor_flags_virtual_ninth_but_not_stock() {
    let mut s = build(SimSetup::vehicle(VEHICLE).transmission("jr913e").ratio_plausibility(true));
    let r = scenario::launch_and_cruise(&mut s);
    assert!(r.ecm_dtcs.iter().any(|d| d == "MOCK-RATIO-PLAUSIBILITY"), "DTCs: {:?}", r.ecm_dtcs);

    let mut s = build(SimSetup::vehicle(VEHICLE).ratio_plausibility(true));
    let r = scenario::launch_and_cruise(&mut s);
    assert!(r.ecm_dtcs.is_empty(), "stock pairing DTCs: {:?}", r.ecm_dtcs);
}

#[test]
fn virtual_cap_must_be_a_gear_the_ecm_understands() {
    let err = Simulation::build(
        &lib(),
        &patina_vendor::behaviors(&[&patina_nissan::Nissan]),
        &SimSetup::vehicle(VEHICLE).transmission("jr913e").gear_report(GearReport::Virtual { cap: 7 }),
    )
    .err()
    .unwrap();
    assert!(err.contains("virtual gear cap 7"), "{err}");
}

#[test]
fn mismatched_protocols_are_refused() {
    let mut lib = lib();
    let tcu = lib.controller_mut("nissan-tcu-jr913e-legacy").unwrap();
    tcu.message_set = Some("some-newer-protocol".into());
    let err = Simulation::build(&lib, &patina_vendor::behaviors(&[&patina_nissan::Nissan]), &SimSetup::vehicle(VEHICLE).transmission("jr913e")).err().unwrap();
    assert!(err.contains("no common protocol"), "{err}");
}

#[test]
fn unplugged_tcu_sets_u1001_and_u0101() {
    let mut s = build(SimSetup::vehicle(VEHICLE));
    s.tcu_connected = false;
    s.run_for(3_000);
    assert!(s.ecm.dtcs().contains("U1001"));
    assert!(s.ecm.dtcs().contains("U0101"));
}

#[test]
fn unplugged_ecm_puts_tcu_in_limp() {
    let mut s = build(SimSetup::vehicle(VEHICLE).transmission("jr913e"));
    s.ecm_connected = false;
    s.run_for(1_000);
    assert!(s.gearbox.in_limp());
    assert!(s.tcu.faults().contains("MOCK-ECM-COMM-LOST"));
    assert_eq!(s.gearbox.gear(), 3);
}

#[test]
fn trace_has_every_frame_at_its_period() {
    let lib = lib();
    let set = lib.message_set("nissan-legacy-pt").unwrap().clone();
    let mut s = Simulation::build(&lib, &patina_vendor::behaviors(&[&patina_nissan::Nissan]), &SimSetup::vehicle(VEHICLE)).unwrap().with_trace();
    s.set_pedal(20.0);
    s.run_for(1_000);
    for m in &set.messages {
        let n = s.bus.trace().iter().filter(|e| m.matches(&e.frame)).count() as u64;
        assert_eq!(n, 1_000 / m.period_ms, "{} every {} ms", m.name, m.period_ms);
    }
    for e in s.bus.trace() {
        let m = set.for_frame(&e.frame).expect("known message");
        assert_eq!(e.frame.len, m.dlc, "{}", m.name);
    }
}

#[test]
fn runs_are_deterministic() {
    let run = || {
        let mut s = build(SimSetup::vehicle(VEHICLE).transmission("jr913e"));
        let r = scenario::launch_and_cruise(&mut s);
        (r.duration_ms, r.shifts.len(), r.ecm.cut_ms, r.top_speed_mph.to_bits())
    };
    assert_eq!(run(), run());
}

#[test]
fn status_frames_cycle_through_the_identification_pages() {
    let mut s = build(SimSetup::vehicle(VEHICLE)).with_trace();
    s.run_for(1_000);
    let status: Vec<_> = s.bus.trace().iter().filter(|e| e.frame.id == 0x560).map(|e| (e.frame.data[1], e.frame.data[2])).collect();
    let pages: Vec<u8> = status.iter().map(|(p, _)| *p).collect();
    assert_eq!(pages, [0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x10, 0x11]);
    let cal: Vec<u8> = status[..6].iter().map(|(_, d)| *d).collect();
    assert_eq!(&cal, b"MOCK01", "calibration ID from the controller definition");
    assert_eq!((status[6].1, status[7].1), (0xBE, 0xEF), "CVN");
}

// ---- The ZF 8HP70 (Gen 1) behind the Armada ECM ----------------------------------------------
//
// The 8HP's TCU in 8hp-tcu-open's Nissan profile (zf-8hp70-tcu-nissan): the generic legacy TCU
// behaviour with the 8HP70's gearbox behind it. The ECM's definition understands gear codes
// 1–7 (code 8 and up read as 1st, as the VQ40DE ROM does) and has a 5-entry ratio table.

fn eight_hp(report: Option<GearReport>) -> Simulation {
    let mut setup = SimSetup::vehicle(VEHICLE).transmission("zf-8hp70").tcu("zf-8hp70-tcu-nissan");
    if let Some(r) = report {
        setup = setup.gear_report(r);
    }
    build(setup)
}

/// True gears 1–8, as the open firmware's Nissan profile sends them today: 8th is code 8,
/// which this ECM takes for 1st, so 7→8 looks like a downshift and its torque cut is dropped.
#[test]
fn eight_speed_with_true_gears_confuses_the_stock_ecm() {
    let mut s = eight_hp(Some(GearReport::True));
    let r = scenario::launch_and_cruise(&mut s);

    assert_eq!(r.highest_gear, 8, "the scenario must reach 8th");
    assert!(r.ecm.invalid_gear_codes > 0, "gear code 8 is outside the ECM's 1–7");
    for g in 1..=7 {
        assert!(r.ecm.gears_seen.contains(&GearState::Forward(g)), "ECM never saw {g}");
    }
    assert_eq!(r.ecm.reverse_while_moving_ms, 0, "an 8-speed never sends 9, the reverse code");
    assert_eq!(r.ecm.cut_episodes as usize, r.upshifts - 1, "every upshift's cut but 7→8's ({} cuts for {} upshifts)", r.ecm.cut_episodes, r.upshifts);
    assert!(r.ecm_dtcs.is_empty(), "the gear decode raises no fault: {:?}", r.ecm_dtcs);
}

/// Virtual gears capped at the ECM's ratio table (5): the stock ECM untouched, every upshift
/// cut, nothing it does not understand.
#[test]
fn eight_speed_with_virtual_gears_is_clean() {
    let mut s = eight_hp(None);
    assert_eq!(s.gearbox.report, GearReport::Virtual { cap: 5 }, "default for 8 gears behind a 1–7 ECM");
    let r = scenario::launch_and_cruise(&mut s);

    assert_eq!(r.highest_gear, 8);
    assert!(r.ecm_dtcs.is_empty(), "ECM DTCs: {:?}", r.ecm_dtcs);
    assert!(r.tcu_faults.is_empty(), "TCU faults: {:?}", r.tcu_faults);
    assert_eq!(r.ecm.invalid_gear_codes, 0);
    assert!(r.ecm.gears_seen.iter().all(|g| matches!(g, GearState::Forward(1..=5))), "ECM saw {:?}", r.ecm.gears_seen);
    assert_eq!(r.ecm.cut_episodes as usize, r.upshifts, "every upshift, 5→6 to 7→8 included, gets its cut");
    assert_eq!(r.final_gear, 1, "back in 1st after stopping");
}

/// With the ECM patched to understand 8 gears (AllDogs' D-N5 patch on the VQ40DE: limits #8 →
/// #9, 8-entry ratio tables) true gears are clean: what porting that patch to the VK56DE would
/// buy. Modelled by raising the ECM definition's limits, not by a patched image.
#[test]
fn eight_speed_true_gears_need_an_ecm_that_decodes_eight() {
    let mut lib = lib();
    let ecm = lib.controller_mut("nissan-ecm-vk56de-armada-2011").unwrap();
    let mut coding = ecm.gear_coding().cloned().unwrap();
    coding.forward_max = 8;
    ecm.profile.gear_coding.as_mut().unwrap().0 = coding;
    let mut s = Simulation::build(
        &lib,
        &patina_vendor::behaviors(&[&patina_nissan::Nissan]),
        &SimSetup::vehicle(VEHICLE).transmission("zf-8hp70").tcu("zf-8hp70-tcu-nissan"),
    )
    .unwrap();
    assert_eq!(s.gearbox.report, GearReport::True, "default once the ECM understands 8");
    let r = scenario::launch_and_cruise(&mut s);
    assert_eq!(r.highest_gear, 8);
    assert_eq!(r.ecm.invalid_gear_codes, 0);
    assert!(r.ecm.gears_seen.contains(&GearState::Forward(8)));
    assert_eq!(r.ecm.cut_episodes as usize, r.upshifts);
    assert!(r.ecm_dtcs.is_empty(), "{:?}", r.ecm_dtcs);
}

#[test]
fn the_8hp_status_frames_carry_its_own_identification() {
    let mut s = eight_hp(None).with_trace();
    s.run_for(1_000);
    let cal: Vec<u8> = s.bus.trace().iter().filter(|e| e.frame.id == 0x560).take(6).map(|e| e.frame.data[2]).collect();
    assert_eq!(&cal, b"8HP001");
}
