//! The definitions shipped in the repository load, cross-check and say what they should.

use patina_core::{CanFrame, GearState, Sig};
use patina_defs::{CutGate, Library, MonitorAction};

fn lib() -> Library {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../defs");
    Library::load(dir).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn repository_definitions_load_cleanly() {
    let lib = lib();
    for (kind, n) in lib.counts() {
        assert!(n > 0, "no {kind}");
    }
}

#[test]
fn lookups_accept_ids_and_names() {
    let lib = lib();
    assert_eq!(lib.transmission("Jatco RE5R05A 5-speed automatic").unwrap().id, "re5r05a");
    assert_eq!(lib.transmission("RE5R05A").unwrap().gears(), 5);
    assert_eq!(lib.vehicle("nissan-armada-2011").unwrap().engine, "vk56de");
    assert!(lib.transmission("th400").is_none());
    // A transmission another controller shifts: the gear each solenoid state selects.
    let t = lib.transmission("4L80E").unwrap();
    let s = t.solenoids.as_ref().unwrap();
    assert_eq!((t.controller.as_deref(), t.shift.is_none()), (None, true));
    assert_eq!([s.gear(&[true, false]), s.gear(&[false, false]), s.gear(&[false, true]), s.gear(&[true, true])], [Some(1), Some(2), Some(3), Some(4)]);
    assert!(t.converter != patina_defs::Converter::default() && t.reverse_ratio.is_some());
}

#[test]
fn logged_frames_decode_as_recorded() {
    let lib = lib();
    let set = lib.message_set("nissan-legacy-pt").unwrap();

    // 0x174 from the truck logs: B3 = 0x43 -> target 4th, engaged 3rd, counter 5.
    let f = CanFrame::new(0x174, &[0xFF, 0xE7, 0x1C, 0x43, 0x05, 0, 0, 0]);
    let m = set.for_frame(&f).unwrap();
    assert_eq!(m.name, "TCU_GEAR");
    let d = m.decode(&f);
    assert_eq!(d.values[&Sig::GearTargetCode], 4.0);
    assert_eq!(d.values[&Sig::GearEngagedCode], 3.0);
    assert_eq!(d.counter, Some(5));

    // 0x177: status bytes 08/10/18/78 -> shift types 1/2/3/15; B4 = 0x67 is a 40 % cut.
    let m = set.by_name("TCU_SHIFT").unwrap();
    for (b5, code) in [(0x08, 1.0), (0x10, 2.0), (0x18, 3.0), (0x78, 15.0)] {
        let d = m.decode(&CanFrame::new(0x177, &[0, 0, 0, 0, 0x67, b5]));
        assert_eq!(d.values[&Sig::ShiftTypeCode], code);
        assert!((d.values[&Sig::TorqueReductionRequest] - 0x67 as f64 / 256.0).abs() < 1e-9);
    }

    // 0x180 torque: raw 1367 is 283.5 N*m; 0xFFF is invalid.
    let m = set.by_name("ECM_TORQUE").unwrap();
    let tq = m.signal(Sig::EngineTorqueActual).unwrap();
    assert_eq!(tq.raw_to_phys(1367), Some(283.5));
    assert_eq!(tq.raw_to_phys(0xFFF), None);
}

#[test]
fn ecm_profile_matches_the_rom_decode() {
    let lib = lib();
    let ecm = lib.controller("nissan-ecm-vk56de-armada-2011").unwrap();
    let g = ecm.gear_coding().unwrap();
    assert_eq!(g.decode(7), GearState::Forward(7));
    assert_eq!(g.decode(8), GearState::Forward(1), "8 fails cmp/ge #8");
    assert_eq!(g.decode(9), GearState::Reverse);
    assert_eq!(ecm.profile.torque_cut_gate.as_ref().unwrap().0, CutGate::UpshiftOnly);
    assert_eq!(ecm.profile.ratio_table.as_ref().unwrap().0.len(), 5);
    assert!(!ecm.profile.ratio_plausibility.as_ref().unwrap().enabled, "hypothetical: off");
    let dtcs: Vec<_> = ecm.profile.monitors.iter().map(|m| m.dtc.as_str()).collect();
    assert_eq!(dtcs, ["U1001", "U0101"]);

    let tcu = lib.controller("nissan-tcu-jr913e-legacy").unwrap();
    assert_eq!(tcu.profile.monitors[0].action, MonitorAction::Limp);
}

#[test]
fn dangling_references_are_reported() {
    let mut lib = lib();
    lib.vehicle_mut("nissan-armada-2011").unwrap().transmission = "th400".into();
    let problems = lib.cross_check();
    assert!(problems.iter().any(|p| p.contains("th400")), "{problems:?}");
}

#[test]
fn a_reference_by_name_is_refused_with_the_id() {
    let mut lib = lib();
    let name = lib.controllers()["nissan-ecm-vk56de-armada-2011"].name.clone();
    lib.vehicle_mut("nissan-armada-2011").unwrap().ecm = name.clone();
    let problems = lib.cross_check();
    assert!(problems.iter().any(|p| p.contains(&format!("'{name}' is the name of 'nissan-ecm-vk56de-armada-2011'"))), "{problems:?}");
}

#[test]
fn torque_curve_interpolates() {
    let lib = lib();
    let e = lib.engine("vk56de").unwrap();
    assert_eq!(e.full_load_torque(100.0), 330.0);
    assert_eq!(e.full_load_torque(3400.0), 522.0);
    assert!((e.full_load_torque(1500.0) - 435.0).abs() < 1e-9);
    assert_eq!(e.full_load_torque(9000.0), 380.0);
}

#[test]
fn standard_tables_and_calibration_maps() {
    use patina_core::Quantity;
    use patina_defs::{AxisSource, Order};
    let lib = lib();
    let spark = lib.standard_table("spark.base").unwrap();
    assert_eq!(spark.values, [Quantity::SparkAdvance]);
    assert!(lib.standard_table("trans.shift.down.9-8").is_some());

    let map = lib.controller("demo-ecm").unwrap().calibration.as_ref().unwrap();
    assert_eq!(map.tables.len(), 7);
    let lambda = map.table("fuel.lambda_target").unwrap();
    assert_eq!(lambda.quantity, Quantity::Lambda);
    assert_eq!(lambda.values.scaling.unit.id, "AFR", "stored as AFR, kept as lambda");
    assert_eq!(lambda.order, Order::Columns);
    assert!(matches!(lambda.x.source, AxisSource::Stored { count: 9, .. }));
    assert_eq!(map.table("trans.shift.up.1-2").unwrap().quantity, Quantity::EngineSpeed);
}

#[test]
fn calibration_maps_are_checked() {
    use patina_defs::Kind;
    let mut lib = Library::default();
    lib.add(Kind::Table, "t", "[[table]]\nid = \"a.b\"\nname = \"A\"\ncategory = \"C\"\nvalues = [\"percent\"]\nx = [\"engine_speed\"]\n").unwrap();
    lib.add(Kind::Table, "t2", "[[table]]\nid = \"a.c\"\nname = \"B\"\ncategory = \"C\"\nvalues = [\"count\"]\nx = [\"engine_speed\"]\n").unwrap();
    let ctl = |table: &str, extra: &str| {
        format!(
            "name = \"X\"\nkind = \"ecm\"\n[calibration]\nsize = 64\nendian = \"big\"\nevidence = \"I\"\n\
             [[calibration.table]]\ntable = \"{table}\"\nat = 0\nstorage = \"u8\"\nevidence = \"I\"\n\
             x = {{ quantity = \"engine_speed\", breakpoints = [1, 2, 3] }}\n{extra}"
        )
    };
    let ok = |extra: &str| lib.clone().add(Kind::Controller, "ok", &ctl("a.b", extra));
    let err = |t: &str, extra: &str| lib.clone().add(Kind::Controller, "bad", &ctl(t, extra)).unwrap_err();
    assert!(ok("").is_ok());
    assert!(err("nope", "").contains("no standard table"));
    assert!(err("a.b", "unit = \"degF\"").contains("not a unit of percent"));
    let checksum = |range: &str, at: u64, more: &str| format!("[[calibration.checksum]]\nalgorithm = \"sum16\"\nrange = {range}\nat = {at}\n{more}");
    assert!(err("a.b", &checksum("[8, 64]", 7, "")).contains("straddles"));
    assert!(err("a.b", &checksum("[8, 64]", 1, "")).contains("overlaps"));
    assert!(err("a.b", &checksum("[8, 64]", 8, "skip = [[4, 12]]")).contains("skip"));
    // A checksum stored inside its range is left out of it.
    assert!(ok(&checksum("[8, 64]", 60, "skip = [[56, 60]]")).is_ok());

    // Two tables may hold different bits of the same bytes, never the same bits.
    let second = |mask: &str| {
        format!(
            "mask = 0x7F\n[[calibration.table]]\ntable = \"a.c\"\nat = 0\nstorage = \"u8\"\nmask = {mask}\n\
             evidence = \"I\"\nx = {{ quantity = \"engine_speed\", breakpoints = [1, 2, 3] }}\n"
        )
    };
    assert!(ok(&second("0x80")).is_ok());
    assert!(err("a.b", &second("0xC0")).contains("overlaps"));
    assert!(err("a.b", "mask = 0x100").contains("must be non-zero and fit"));
    assert!(err("a.b", "storage2 = 1").contains("unknown field"));
}

/// The 8HP70's element table (spec 11 §1, from the firmware) against the other sources: three
/// elements in every gear, every single-step shift and every direct downshift the FCA workbook
/// names (spec 09 §2.4a) one element out and one in, and 6th the normally-open C D E.
#[test]
fn the_8hp70_shifts_one_element_at_a_time() {
    let lib = lib();
    let t = lib.transmission("zf-8hp70").unwrap();
    assert_eq!((t.gears(), t.reverse_ratio), (8, Some(3.317)));
    let e = t.elements.as_ref().expect("elements");
    assert!(e.is_brake("A") && e.is_brake("B") && !e.is_brake("C"));
    for g in 1..=8 {
        assert_eq!(e.applied(g).len(), 3, "gear {g}");
    }
    let one_swap = |from: u8, to: u8| {
        let (off, on) = e.change(from, to);
        assert_eq!((off.len(), on.len()), (1, 1), "{from}→{to}: off {off:?}, on {on:?}");
    };
    for g in 1..8 {
        one_swap(g, g + 1);
        one_swap(g + 1, g);
    }
    for (from, to) in [(8, 6), (8, 4), (8, 2), (7, 5), (7, 1), (6, 4), (6, 3), (5, 3), (5, 1), (4, 2), (3, 1)] {
        one_swap(from, to);
    }
    assert_eq!(e.applied(6), ["C", "D", "E"]);
    assert_eq!(e.change(1, 2), (vec!["C"], vec!["E"]));
    // A converter of its own; the other transmissions keep the generic one.
    assert_ne!(t.converter, patina_defs::Converter::default());
    assert_eq!(lib.transmission("re5r05a").unwrap().converter, patina_defs::Converter::default());
}

/// The FCA message set: CRC-8 and counter where the TCU's tables say, the traced signals.
#[test]
fn the_fca_8hp_message_set_protects_what_the_tcu_checks() {
    let lib = lib();
    let set = lib.message_set("fca-8hp-pt").unwrap();
    let protected: Vec<u32> = set.messages.iter().filter(|m| m.crc8.is_some()).map(|m| m.id).collect();
    assert_eq!(protected, [0x037, 0x2F9, 0x170, 0x1A0, 0x2A8, 0x108, 0x10C, 0x10D, 0x11C, 0x120, 0x140, 0x14B, 0x161, 0x29D, 0x2A4, 0x2EA, 0x2F8, 0x2FA]);
    let engine = set.by_name("ECM_ENGINE").unwrap();
    let mut v = std::collections::BTreeMap::new();
    v.insert(Sig::EngineSpeed, 1500.0);
    v.insert(Sig::EngineTorqueActual, 120.0);
    let f = engine.encode(&v, 3);
    let d = engine.decode(&f);
    assert_eq!((d.values[&Sig::EngineSpeed], d.values[&Sig::EngineTorqueActual], d.counter, d.crc_ok), (1500.0, 120.0, Some(3), Some(true)));
    let tcu = lib.controller("zf-8hp70-tcu-1034420267").unwrap();
    assert_eq!(tcu.message_set.as_deref(), Some("fca-8hp-pt"));
    let cal = tcu.calibration.as_ref().unwrap();
    assert_eq!(cal.size, 0x280000);
}

#[test]
fn the_9gc4b_8_gear_patch_is_for_the_9gc4b_and_names_its_sites() {
    let lib = lib();
    let p = lib.patch("nissan-9gc4b-8gear").unwrap();
    assert_eq!(p.controller, "nissan-ecm-vk56de-armada-2011");
    assert_eq!(p.matches, [(0x7000, b"9GC4B".to_vec())]);
    let sites: std::collections::BTreeSet<&str> = p.edits.iter().map(|e| e.site.as_str()).collect();
    // D-N5's sites (the 9GC4B has no R3 and no B), and P8, Patina's own.
    for s in ["S1", "S2", "S3", "S4", "R1", "R2", "R4", "T1", "T2", "G1", "G2", "K1", "K2", "K3", "P1", "P2", "P4", "P5", "P6", "P7", "P8"] {
        assert!(sites.contains(s), "{s}");
    }
    assert!(!sites.contains("R3") && !sites.contains("B1"));
    assert_eq!(p.checksums.len(), 6);
}

/// A project's `defs/` loads over the library: its definitions are marked as its own, and an id
/// both define is refused rather than overridden.
#[test]
fn a_projects_definitions_load_over_the_library() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../defs");
    let project = std::env::temp_dir().join(format!("patina-defs-project-{}", std::process::id()));
    let vehicles = project.join("defs").join("vehicles");
    let _ = std::fs::remove_dir_all(&project);
    std::fs::create_dir_all(&vehicles).unwrap();
    let armada = std::fs::read_to_string(format!("{root}/vehicles/nissan-armada-2011.toml")).unwrap();
    std::fs::write(vehicles.join("my-truck.toml"), &armada).unwrap();

    let lib = Library::load_with(root, Some(&project)).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(lib.project(), Some(project.as_path()));
    assert!(lib.in_project("vehicles", "my-truck") && !lib.in_project("vehicles", "nissan-armada-2011"));
    assert_eq!(lib.vehicle("my-truck").unwrap().id, "my-truck");
    assert!(Library::load(root).unwrap().vehicle("my-truck").is_none(), "only with the project");

    std::fs::write(vehicles.join("nissan-armada-2011.toml"), &armada).unwrap();
    let e = Library::load_with(root, Some(&project)).unwrap_err().to_string();
    assert!(e.contains("defs/vehicles/nissan-armada-2011.toml: 'nissan-armada-2011' is defined twice"), "{e}");
    let _ = std::fs::remove_dir_all(&project);
}

#[test]
fn trouble_codes_are_described_from_dtcs() {
    let lib = lib();
    assert!(lib.describe_dtc("P0605").contains("ROM"));
    assert_eq!(lib.describe_dtc("P0731"), "Gear 1 incorrect ratio");
    assert_eq!(lib.describe_dtc("P0000"), "");
    // A make's own code says whose meaning it is.
    assert_eq!(lib.describe_dtc("P1610"), "Nissan: Lock mode (NATS immobilizer)");
    // The codes the GM P59 reported from the virtual car before its board was complete.
    for c in ["P0230", "P0342", "P0343", "P0351", "P0443", "P0449", "P0452", "P0641", "P0651"] {
        assert!(!lib.describe_dtc(c).is_empty(), "{c}");
    }
    assert_eq!(lib.describe_dtc("P0352"), "Ignition coil B primary/secondary circuit");
}

#[test]
fn a_trouble_code_set_refuses_what_is_not_a_code() {
    let mut lib = Library::default();
    let err = lib.add(patina_defs::Kind::DtcSet, "x", "name = \"x\"\nevidence = \"I\"\n[codes]\nP06O5 = \"typo\"\n").unwrap_err();
    assert!(err.contains("not a trouble code"), "{err}");
}

#[test]
fn a_table_import_must_fit_the_standard_table() {
    let table = |import: &str| {
        format!(
            "[[table]]\nid = \"t.x\"\nname = \"x\"\ncategory = \"x\"\nvalues = [\"lambda\"]\nx = [\"engine_speed\"]\ny = [\"engine_load\"]\n\n[[table.import]]\n{import}evidence = \"W\"\n"
        )
    };
    let add = |text: String| Library::default().add(patina_defs::Kind::Table, "t", &text);
    assert!(add(table("tool = \"romraider\"\nname = \"AFR\"\nvalues = \"lambda\"\nx = \"engine_speed\"\ny = \"engine_load\"\n")).is_ok());
    let err = add(table("tool = \"romraider\"\nname = \"AFR\"\nvalues = \"lambda\"\nx = \"engine_speed\"\ny = \"air_mass\"\n")).unwrap_err();
    assert!(err.contains("not one the table allows"), "{err}");
    let err = add(table("tool = \"winols\"\nname = \"AFR\"\nvalues = \"lambda\"\nx = \"engine_speed\"\ny = \"engine_load\"\n")).unwrap_err();
    assert!(err.contains("tool 'winols'"), "{err}");
    let err = add(table("tool = \"romraider\"\nname = \"AFR\"\nvalues = \"lambda\"\nx = \"engine_speed\"\n")).unwrap_err();
    assert!(err.contains("y must be given"), "{err}");
}

#[test]
fn engines_know_their_cylinders_from_their_firing_order() {
    let lib = Library::load_default().unwrap();
    for id in ["lq4", "vk56de"] {
        assert_eq!(lib.engines()[id].cylinders(), Some(8), "{id}");
    }
}
