//! Rigs from definitions: the board, the engine wired to it and the software's needs come from
//! `defs/`, and an image finds its rig by signature. No real controller's image is used.

use patina_defs::{Kind, Library};
use patina_re::Image;
use patina_re::rig::{self, EcuState, Rig};

fn lib() -> Library {
    Library::load_default().unwrap()
}

/// An image that spins in place, with `id` at `at`.
fn spinning(id: &[u8], at: usize) -> Vec<u8> {
    let mut img = vec![0u8; 0x10000];
    img[0..4].copy_from_slice(&0x1000u32.to_be_bytes());
    img[4..8].copy_from_slice(&0xffff_7000u32.to_be_bytes());
    img[0x1000..0x1004].copy_from_slice(&[0xaf, 0xfe, 0x00, 0x09]); // bra .; nop
    img[at..at + id.len()].copy_from_slice(id);
    img
}

#[test]
fn every_rig_in_the_definitions_loads() {
    let lib = lib();
    let rigs = rig::rigs(&lib);
    assert!(!rigs.is_empty());
    for (id, _) in rigs {
        let r = Rig::load(&lib, &id, None).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(r.board32.is_some(), r.cpu == rig::Chip::Mc68336);
    }
}

#[test]
fn the_vk56de_ecm_rig_comes_from_data() {
    let lib = lib();
    let r = Rig::load(&lib, "nissan-ecm-vk56de-armada-2011", Some("9GC4B")).unwrap();
    // The board: key on port L bit 4, the EEPROM on SCI2, the 50 Hz pulse on TI3D.
    assert_eq!(r.board.key, Some((0xffff_f75e, 0x10)));
    assert_eq!(r.board.eeprom.as_ref().map(|e| (e.channel, e.size)), Some((2, 4096)));
    assert_eq!(r.board.pulses, vec![("TI3D".to_string(), 20.0)]);
    // The park / neutral switch on port H bit 2, low in P or N.
    let pn = r.board.switches.iter().find(|s| s.name == "park_neutral").unwrap();
    assert_eq!((pn.pin, pn.on_high), ((0xffff_f72c, 0x04), false));
    assert_eq!(r.board.waves[0].period, patina_re::sh::sh7058::board::cycles(50.0));
    // The engine: its wheels wired to the ECM's inputs, its throttle body to the ECM's motor.
    let e = r.engine.as_ref().unwrap();
    let inputs: Vec<&str> = e.wheels.iter().map(|w| w.input.as_str()).collect();
    assert_eq!(inputs, ["TIA0", "TI1E", "TI4D", "TI4C"]);
    assert_eq!(e.firing_order, [1, 8, 7, 3, 6, 5, 4, 2]);
    assert_eq!(e.spark.len(), 8);
    assert!(e.coil_active_low);
    let m = e.throttle_motor.unwrap();
    assert_eq!((m.open, m.rest), ((0xffff_f510, 0xffff_f508), 0.062));
    assert_eq!(e.sensors.iter().filter(|s| s.quantity == "throttle").count(), 4);
    // The intake cam phasers: each bank's solenoid (ATU7 PWM) turning its bank's cam wheel.
    let ph: Vec<(&str, (u32, u32))> = e.phasers.iter().map(|p| (p.input.as_str(), p.duty)).collect();
    assert_eq!(ph, [("TI4D", (0xffff_f592, 0xffff_f58a)), ("TI4C", (0xffff_f590, 0xffff_f588))]);
    // A catalyst a bank, each rear oxygen sensor after its bank's.
    assert_eq!(e.catalysts.len(), 2);
    for s in e.sensors.iter().filter(|s| s.quantity == "lambda_post") {
        assert!(e.catalysts.iter().any(|c| c.cylinders == s.cylinders), "AN{} after no catalyst", s.channel);
    }
    assert_eq!(e.sensors.iter().filter(|s| s.quantity == "lambda_post").count(), 2);
    // The software: the immobilizer hold, and named RAM.
    assert_eq!(r.holds.len(), 1);
    assert_eq!((r.holds[0].address, r.holds[0].mask, r.holds[0].value), (0xffff_47d4, 0x80, 0));
    // Its RAM self-test's stores pass the holds (a held byte fails it: P0605, no throttle).
    assert_eq!(r.ram_test, [0x9b3f2, 0x9b3fa, 0x9b43c, 0x9b5be, 0x9b5c6, 0x9b5fa, 0x9b814, 0x9b84a]);
    let f = r.faults.as_ref().expect("fault records");
    assert_eq!((f.records, f.record_size, f.codes, f.code_size, f.code_at), (0xffff_6098, 3, 0x122e4, 12, 2));
    assert!(r.ram.iter().any(|v| v.name == "engine speed"));
    assert_eq!(r.diagnostic_can, 1);
    // Without software, no holds.
    assert!(Rig::load(&lib, "nissan-ecm-vk56de-armada-2011", None).unwrap().holds.is_empty());
}

#[test]
fn an_image_finds_its_rig_by_signature() {
    let lib = lib();
    let img = spinning(b"9GC4B", 0x7000);
    assert_eq!(rig::identify(&lib, &img), vec![rig::Found { controller: "nissan-ecm-vk56de-armada-2011".into(), software: "9GC4B".into() }]);
    assert_eq!(rig::for_image(&lib, &img).unwrap().software.as_deref(), Some("9GC4B"));
    let other = spinning(b"XXXXX", 0x7000);
    assert!(rig::identify(&lib, &other).is_empty());
    let e = rig::for_image(&lib, &other).unwrap_err();
    assert!(e.contains("no definition identifies") && e.contains("nissan-ecm-vk56de-armada-2011"), "{e}");
}

#[test]
fn a_rig_starts_the_image_with_its_holds_and_state() {
    let lib = lib();
    let r = Rig::load(&lib, "nissan-ecm-vk56de-armada-2011", Some("9GC4B")).unwrap();
    let image = Image::new(spinning(b"9GC4B", 0x7000));
    let mut sim = r.start(&image, &EcuState::default()).unwrap();
    assert!(sim.engine.is_some());
    sim.run(patina_re::sh::sh7058::board::cycles(1.0));
    // The hold keeps bit 7 of 0xFFFF47D4 clear whatever is written.
    sim.machine.set_memory(0xffff_47d4, &[0xff]);
    assert_eq!(sim.machine.peek(0xffff_47d4, 1), Some(0x7f));
    // Its state, saved and loaded back, starts the next run.
    let mut state = EcuState::of(&sim);
    assert_eq!(state.eeprom.as_ref().map(Vec::len), Some(4096));
    let ram = state.ram.as_mut().unwrap();
    ram[0x8000] = 0x5a; // 0xFFFF8000
    let dir = std::env::temp_dir().join(format!("patina-rig-test-{}", std::process::id()));
    state.save(&dir).unwrap();
    let loaded = EcuState::load(&dir).unwrap();
    let sim = r.start(&image, &loaded).unwrap();
    assert_eq!(sim.machine.peek(0xffff_8000, 1), Some(0x5a));
    std::fs::remove_dir_all(&dir).ok();
    // A named value reads RAM through its scale.
    let speed = r.ram.iter().find(|v| v.name == "engine speed").unwrap();
    assert_eq!(speed.read(|a| Some(if a == 0xffff_121a { 0x01 } else { 0x80 })), Some(384.0 * 3.125));
    let bit = r.ram.iter().find(|v| v.bit == Some(7)).unwrap();
    assert_eq!(bit.read(|_| Some(0x80)), Some(1.0));
}

#[test]
fn rigs_refuse_what_they_cannot_run() {
    let mut lib = lib();
    // A chip with no emulator.
    lib.add(Kind::Controller, "gm-test", "name = \"GM test\"\nkind = \"pcm\"\n[sim]\ncpu = \"mc68332\"\n").unwrap();
    let e = Rig::load(&lib, "gm-test", None).unwrap_err();
    assert!(e.contains("mc68332") && e.contains("no emulator"), "{e}");
    // A wheel the engine does not have.
    lib.add(
        Kind::Controller,
        "bad-wiring",
        "name = \"Bad\"\nkind = \"ecm\"\n[sim]\ncpu = \"sh7058\"\nengine = \"vk56de\"\n[sim.wiring]\nwheels = { flywheel = \"TIA0\" }\n",
    )
    .unwrap();
    let e = Rig::load(&lib, "bad-wiring", None).unwrap_err();
    assert!(e.contains("no wheel 'flywheel'"), "{e}");
    // A timer input the chip does not have.
    lib.add(
        Kind::Controller,
        "bad-input",
        "name = \"Bad\"\nkind = \"ecm\"\n[sim]\ncpu = \"sh7058\"\nengine = \"vk56de\"\n[sim.wiring]\nwheels = { crank = \"TIZ9\" }\n",
    )
    .unwrap();
    assert!(Rig::load(&lib, "bad-input", None).unwrap_err().contains("TIZ9"));
    // A typo in the board.
    lib.add(Kind::Controller, "typo", "name = \"Typo\"\nkind = \"ecm\"\n[sim]\ncpu = \"sh7058\"\n[sim.board]\nkeys = [1, 2]\n").unwrap();
    assert!(Rig::load(&lib, "typo", None).unwrap_err().contains("keys"));
    // An SH7058 run asked of an MC68336 rig, and the other way round.
    let p59 = Rig::load(&lib, "gm-pcm-p59", None).unwrap();
    assert!(p59.start(&Image::new(vec![0; 16]), &EcuState::default()).err().is_some_and(|e| e.contains("start32")));
    assert!(Rig::load(&lib, "nissan-ecm-vk56de-armada-2011", None).unwrap().start32(&Image::new(vec![0; 16])).is_err());
    // No [sim] at all.
    assert!(Rig::load(&lib, "re5r05a", None).is_err());
}

#[test]
fn a_cam_phaser_holds_advances_and_retards_by_its_duty() {
    let lib = lib();
    let e = Rig::load(&lib, "nissan-ecm-vk56de-armada-2011", None).unwrap().engine.unwrap();
    let p = &e.phasers[0];
    // At the hold duty it stays; above it advances, below it retards, within its range.
    assert_eq!(p.step(10.0, p.hold_duty, 2000.0, 100.0), 10.0);
    let up = p.step(10.0, p.hold_duty + 0.2, 2000.0, 100.0);
    assert!(up > 10.0 && up <= p.max_deg, "{up}");
    assert!(p.step(10.0, 0.0, 2000.0, 100.0) < 10.0);
    assert_eq!(p.step(p.max_deg, 1.0, 2000.0, 1000.0), p.max_deg);
    assert_eq!(p.step(0.5, 0.0, 2000.0, 1000.0), 0.0);
    // Without oil pressure (a slow engine) it returns to rest whatever the duty.
    assert!(p.step(10.0, 1.0, p.min_rpm - 100.0, 100.0) < 10.0);
}

#[test]
fn a_valve_lift_shaft_follows_its_command_at_its_rate() {
    let lib = lib();
    let e = Rig::load(&lib, "nissan-ecm-vk56vd-qx56-2011", None).unwrap().engine.unwrap();
    let v = e.valve_lift.expect("the VK56VD's VVEL");
    // A step at most rate × time, reaching the command and stopping there, within 0–1.
    let most = v.rate * 0.01;
    assert!((v.step(1.0, 0.0, 10.0) - (1.0 - most)).abs() < 1e-12);
    assert_eq!(v.step(0.3, 0.3 + most / 2.0, 10.0), 0.3 + most / 2.0);
    assert_eq!(v.step(0.99, 1.7, 1000.0), 1.0);
    assert_eq!(v.step(0.01, -0.5, 1000.0), 0.0);
    // More lift breathes more, full lift as the engine's own volumetric efficiency.
    assert!(v.breathing.windows(2).all(|w| w[0][0] < w[1][0] && w[0][1] <= w[1][1]), "{:?}", v.breathing);
    assert_eq!(v.breathing.last(), Some(&[1.0, 1.0]));
}

#[test]
fn a_named_switch_drives_its_port_input() {
    use patina_re::sh::sh7058::board::{Board, Sim, Switch};
    let board = Board { switches: vec![Switch { name: "park_neutral".into(), pin: (0xffff_f72c, 0x04), on_high: true }], ..Board::bare() };
    let image = patina_re::Image::new(vec![0; 0x100]);
    let mut sim = Sim::new(&image, &board);
    let level = |sim: &Sim| sim.chip.borrow().pins.get(&0xffff_f72c).map(|&(m, l)| (m & 0x04, l & 0x04));
    assert_eq!(level(&sim), Some((0x04, 0)), "off at reset");
    assert!(sim.set_switch("park_neutral", true));
    assert_eq!(level(&sim), Some((0x04, 0x04)));
    assert!(sim.set_switch("park_neutral", false));
    assert_eq!(level(&sim), Some((0x04, 0)));
    assert!(!sim.set_switch("brake", true), "no such switch");
}

#[test]
fn an_evap_system_draws_a_vacuum_through_its_purge_and_loses_it_through_a_leak() {
    let ev: patina_re::plant::engine::Evap = toml::from_str("volume_l = 40.0\npurge_mm2 = 8.0\nvent_mm2 = 80.0").unwrap();
    let (baro, manifold, air_c, fuel_c) = (100.0, 35.0, 25.0, 25.0);
    // Vent closed, purge open: the space drains towards the manifold, a few kPa a second.
    let mut p = baro;
    for _ in 0..10 {
        p = ev.step(p, 1.0, 0.0, baro, manifold, air_c, fuel_c, 0.1);
    }
    assert!((90.0..99.0).contains(&p), "1 s of purge: {p}");
    // Sealed and tight it holds; the vent open returns it to the outside air's.
    assert_eq!(ev.step(p, 0.0, 0.0, baro, manifold, air_c, fuel_c, 10.0), p);
    let vented = ev.step(p, 0.0, 1.0, baro, manifold, air_c, fuel_c, 1.0);
    assert!((vented - baro).abs() < 0.01, "vented: {vented}");
    // A leak lets the vacuum go, a large one faster; never past the outside air's.
    let leaky = |mm2: f64| patina_re::plant::engine::Evap { leak_mm2: mm2, ..ev.clone() }.step(p, 0.0, 0.0, baro, manifold, air_c, fuel_c, 10.0);
    let (small, large) = (leaky(0.8), leaky(8.0));
    assert!(p < small && small < large && large <= baro, "{p} → {small} / {large}");
    // Vapour raises a sealed space's pressure, up to its limit over the outside air's.
    let warm = patina_re::plant::engine::Evap { vapour: vec![[20.0, 1.0], [40.0, 3.0]], ..ev.clone() };
    assert!((warm.step(baro, 0.0, 0.0, baro, manifold, air_c, 30.0, 60.0) - (baro + 2.0)).abs() < 0.01);
    assert_eq!(warm.step(baro, 0.0, 0.0, baro, manifold, air_c, 40.0, 600.0), baro + 5.0);
}

#[test]
fn a_catalyst_buffers_the_exhaust_until_its_oxygen_store_is_full_or_empty() {
    let cat = patina_re::plant::engine::Catalyst { cylinders: vec![1], osc_mg: 100.0, buffered: (0.98, 1.0) };
    // Lean exhaust (500 mg air, 32 mg fuel: lambda 1.063) fills it; the gas after stays
    // buffered until the store is full, then the lean exhaust passes.
    let (lean_air, lean_fuel, lean) = (500.0, 32.0, 500.0 / 32.0 / 14.7);
    let mut stored = 50.0;
    let mut firings = 0;
    while stored < 100.0 {
        let after;
        (stored, after) = cat.pass(stored, lean_air, lean_fuel, lean);
        firings += 1;
        if stored < 100.0 {
            assert!(after < 1.0, "buffered while filling, {after}");
        }
    }
    assert!(firings > 1, "half the store takes more than one lean firing");
    assert_eq!(cat.pass(stored, lean_air, lean_fuel, lean), (100.0, lean), "full: the lean exhaust passes");
    // A fuel cut (air alone) passes at once into a full store.
    assert_eq!(cat.pass(100.0, 500.0, 0.0, f64::INFINITY), (100.0, f64::INFINITY));
    // Rich exhaust empties it, and once empty passes.
    let rich = 500.0 / 36.0 / 14.7;
    let mut s = 100.0;
    while s > 0.0 {
        s = cat.pass(s, 500.0, 36.0, rich).0;
    }
    assert_eq!(cat.pass(0.0, 500.0, 36.0, rich), (0.0, rich));
}

/// The VK56DE ECM's definition with `change` made to its `[sim]` table, checked.
fn checked_with(change: impl Fn(&mut toml::Table)) -> String {
    let mut lib = lib();
    let id = "nissan-ecm-vk56de-armada-2011";
    let c = lib.controller_mut(id).unwrap();
    change(c.sim.as_mut().unwrap());
    rig::check(&lib, id).0.join("\n")
}

fn table<'a>(t: &'a mut toml::Table, path: &[&str]) -> &'a mut toml::Table {
    path.iter().fold(t, |t, k| t.get_mut(*k).and_then(toml::Value::as_table_mut).unwrap_or_else(|| panic!("no {k}")))
}

#[test]
fn every_controller_in_the_definitions_checks_clean() {
    let lib = lib();
    for c in lib.controllers().keys() {
        let (problems, warnings) = rig::check(&lib, c);
        assert!(problems.is_empty() && warnings.is_empty(), "{c}: {problems:?} {warnings:?}");
    }
}

#[test]
fn every_quantity_a_sensor_may_read_is_one_the_engine_has() {
    let lib = lib();
    let r = Rig::load(&lib, "nissan-ecm-vk56de-armada-2011", None).unwrap();
    let e = patina_re::plant::engine::Engine::detached(r.engine.unwrap(), 700.0, patina_re::sh::sh7058::board::CPU_HZ);
    // "lambda_post" needs a catalyst named by the sensor, "rail_mpa" and "pump_share" a
    // direct-injected engine.
    for q in patina_re::plant::engine::Engine::QUANTITIES.iter().filter(|q| !["lambda_post", "rail_mpa", "pump_share"].contains(q)) {
        assert!(e.value(q).is_some(), "{q}");
    }
}

#[test]
fn a_wiring_mistake_is_found_without_running() {
    let p = checked_with(|t| {
        let s = table(t, &["wiring"]).get_mut("sensors").and_then(toml::Value::as_array_mut).unwrap();
        s[0].as_table_mut().unwrap().insert("quantity".into(), toml::Value::String("coolant".into()));
    });
    assert!(p.contains("a sensor reads 'coolant', a quantity the engine does not have"), "{p}");
    let p = checked_with(|t| {
        let w = table(t, &["wiring"]);
        let inj = w.get_mut("injectors").and_then(toml::Value::as_array_mut).unwrap();
        inj[0] = toml::Value::String("TO8Z".into());
    });
    assert!(p.contains("output pin 'TO8Z'"), "{p}");
    let p = checked_with(|t| {
        let sw = t.get_mut("software").and_then(toml::Value::as_array_mut).unwrap();
        let ram = sw[0].get_mut("ram").and_then(toml::Value::as_array_mut).unwrap();
        ram[0].as_table_mut().unwrap().insert("evidence".into(), toml::Value::String("observed".into()));
    });
    assert!(p.contains("evidence 'observed' (one of M, O, I, D or W)"), "{p}");
}

#[test]
fn an_engine_part_left_unwired_is_a_warning() {
    let mut lib = lib();
    let id = "nissan-ecm-vk56de-armada-2011";
    table(lib.controller_mut(id).unwrap().sim.as_mut().unwrap(), &["wiring"]).remove("phasers");
    let (problems, warnings) = rig::check(&lib, id);
    assert!(problems.is_empty(), "{problems:?}");
    assert!(warnings.iter().any(|w| w.contains("[sim.cam_phaser] and [sim.wiring] no phasers")), "{warnings:?}");
}
