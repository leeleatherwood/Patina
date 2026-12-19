//! A CPU32 controller in the virtual car: the GM P59 image (a stock P59 bin in a project's
//! `images/`: the 2004 LQ4, OS 12587603) on its rig from the definitions, in real
//! time, its J1850 data link on the car's wire.

use std::time::{Duration, Instant};

use patina_re::plant::engine::Controls;
use patina_transport::Network;
use patina_virtual::{Car, CarSpec, Power};

#[test]
fn the_car_runs_a_cpu32_rig_and_its_j1850_link_answers() {
    let Some(path) = patina_re::rig::find_image(&patina_defs::Library::load_default().unwrap(), "12587603") else {
        eprintln!("no image of software 12587603 in a project's images/: skipped");
        return;
    };
    let image = std::fs::read(path).unwrap();
    let lib = patina_defs::Library::load_default().unwrap();
    let rig = patina_re::rig::for_image(&lib, &image).unwrap();
    let car = Car::start(CarSpec {
        image,
        rig,
        state_dir: None,
        auto_start: true,
        controls: Controls { coolant_c: 88.0, ..Controls::default() },
        vehicle: None,
        buses: Vec::new(),
    });
    assert_eq!(car.network(), Network::J1850Vpw);
    // Cranked at power-up, it runs on its own within a few seconds of real time.
    let end = Instant::now() + Duration::from_secs(20);
    while car.snapshot().rpm < 600.0 || car.snapshot().ms < 4000.0 {
        assert!(Instant::now() < end, "{:?}", car.snapshot().events);
        std::thread::sleep(Duration::from_millis(100));
    }
    let s = car.snapshot();
    assert_eq!(s.power, Power::On);
    assert!(s.combustions > 50 && s.cylinders.len() == 8, "{s:?}");
    // Mode 01 PID 0C over its data link: the answer carries the engine's speed.
    while car.from_ecm_j1850(Duration::from_millis(50)).is_some() {}
    car.to_ecm_j1850(vec![0x68, 0x6a, 0xf1, 0x01, 0x0c]);
    let end = Instant::now() + Duration::from_secs(3);
    let answer = loop {
        assert!(Instant::now() < end, "no answer");
        if let Some(f) = car.from_ecm_j1850(Duration::from_millis(100)) {
            if f.get(3..5) == Some(&[0x41, 0x0c]) {
                break f;
            }
        }
    };
    let rpm = f64::from(u16::from_be_bytes([answer[5], answer[6]])) / 4.0;
    assert!((rpm - car.snapshot().rpm).abs() < 100.0, "reported {rpm}, turning {}", car.snapshot().rpm);
    // Key off: its after-run (the ignition input at 0 V), in which it computes its CVNs into
    // the RAM it keeps, then it powers itself down.
    car.key(false);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(car.snapshot().power, Power::AfterRun);
    let end = Instant::now() + Duration::from_secs(45);
    while car.snapshot().power != Power::Off {
        assert!(Instant::now() < end, "{:?}", car.snapshot().events);
        std::thread::sleep(Duration::from_millis(250));
    }
    // Key on: it boots with that RAM and answers mode 09 PID 06 with its CVNs.
    car.key(true);
    let end = Instant::now() + Duration::from_secs(10);
    while car.snapshot().boots < 2 || car.snapshot().ms < 3000.0 {
        assert!(Instant::now() < end, "{:?}", car.snapshot().events);
        std::thread::sleep(Duration::from_millis(100));
    }
    while car.from_ecm_j1850(Duration::from_millis(50)).is_some() {}
    car.to_ecm_j1850(vec![0x68, 0x6a, 0xf1, 0x09, 0x06]);
    let mut cvns = 0;
    let end = Instant::now() + Duration::from_secs(3);
    while Instant::now() < end && cvns < 8 {
        if let Some(f) = car.from_ecm_j1850(Duration::from_millis(100)) {
            cvns += usize::from(f.get(3..5) == Some(&[0x49, 0x06]));
        }
    }
    assert_eq!(cvns, 8);
}

#[test]
fn the_selector_moves_the_pcms_range_switch_and_its_solenoids_shift_the_gearbox() {
    let Some(path) = patina_re::rig::find_image(&patina_defs::Library::load_default().unwrap(), "12587603") else {
        eprintln!("no image of software 12587603 in a project's images/: skipped");
        return;
    };
    let image = std::fs::read(path).unwrap();
    let lib = patina_defs::Library::load_default().unwrap();
    let rig = patina_re::rig::for_image(&lib, &image).unwrap();
    let controls = Controls { coolant_c: 88.0, ..Controls::default() };
    let car = Car::start(CarSpec { image, rig, state_dir: None, auto_start: true, controls, vehicle: None, buses: Vec::new() });
    let end = Instant::now() + Duration::from_secs(20);
    while car.snapshot().rpm < 600.0 || car.snapshot().ms < 5000.0 {
        assert!(Instant::now() < end, "{:?}", car.snapshot().events);
        std::thread::sleep(Duration::from_millis(100));
    }
    // The controller's definition names its vehicle, so the board has the 4L80E behind it.
    let g = car.snapshot().gearbox.expect("a transmission the PCM shifts");
    assert_eq!((g.lever.as_str(), g.levers.len()), ("P", 7));
    car.lever("D");
    std::thread::sleep(Duration::from_millis(1500));
    let g = car.snapshot().gearbox.unwrap();
    assert_eq!((g.lever.as_str(), g.gear), ("D", 1), "{g:?}");
    // Pressed gently, the truck moves off in 1st and the PCM shifts it into 2nd.
    let start = Instant::now();
    let end = start + Duration::from_secs(25);
    loop {
        let k = (start.elapsed().as_secs_f64() / 3.0).min(1.0);
        car.set_controls(Controls { pedal: 0.3 * k, ..controls });
        let g = car.snapshot().gearbox.unwrap();
        if g.gear >= 2 {
            assert!(g.speed_kmh > 15.0 && g.shifts.first().map(|s| (s.from, s.to)) == Some((1, 2)), "{g:?}");
            break;
        }
        assert!(Instant::now() < end, "{g:?} {:?}", car.snapshot().events);
        std::thread::sleep(Duration::from_millis(100));
    }
    // The brake, pedal up: it slows.
    car.set_controls(controls);
    car.drive(patina_virtual::vehicle::Drive { range: patina_sim::Range::Drive, brake: 1.0, ..Default::default() });
    let v0 = car.snapshot().gearbox.unwrap().speed_kmh;
    std::thread::sleep(Duration::from_millis(1500));
    let g = car.snapshot().gearbox.unwrap();
    assert!(g.speed_kmh < v0 - 5.0 && g.lever == "D" && g.brake == 1.0, "{v0} {g:?}");
}
