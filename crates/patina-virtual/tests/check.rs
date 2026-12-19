//! The technician checks on the real images, unpaced: the Nissan VK56DE ECM (9GC4B) in its
//! vehicle and the GM P59 (LQ4) with the transmission it shifts. Each runs only when its
//! image is in a project's `images/` (software 9GC4B, 12587603): the images
//! are not in Patina. A full set of checks is minutes of emulated time: they run in a
//! release build only (`cargo test --release -p patina-virtual --test check`).

use std::{sync::Arc, time::Duration};

use patina_defs::Library;
use patina_obd::Obd;
use patina_re::{plant::engine::Controls, rig};
use patina_transport::Network;
use patina_virtual::{
    Car, CarSpec,
    channel::{CarCan, CarJ1850},
    check::{self, Limits, Report, Status},
    vehicle,
};

fn car(software: &str) -> Option<Arc<Car>> {
    let lib = Library::load_default().unwrap();
    let Some(path) = rig::find_image(&lib, software) else {
        eprintln!("no image of software {software} in a project's images/: skipped");
        return None;
    };
    let image = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let rig = rig::for_image(&lib, &image).unwrap();
    let (vehicle, buses) = match vehicle::vehicles_for(&lib, &rig.controller).as_slice() {
        [(id, _)] if rig.board32.is_none() => {
            let b = vehicle::build(&lib, &patina_vendor::behaviors(&[&patina_nissan::Nissan]), id, &rig).unwrap();
            (Some(b.name), b.buses)
        }
        _ => (None, Vec::new()),
    };
    let spec = CarSpec {
        image,
        rig,
        state_dir: None,
        auto_start: false,
        controls: Controls { coolant_c: 88.0, intake_c: 30.0, ..Controls::default() },
        vehicle,
        buses,
    };
    Some(Arc::new(Car::start_unpaced(spec)))
}

fn obd(car: &Arc<Car>) -> Obd {
    let mut o = match car.network() {
        Network::J1850Vpw => Obd::j1850(Box::new(CarJ1850::new(car.clone()))),
        _ => Obd::new(Box::new(CarCan::new(car.clone()))),
    };
    o.set_timeout(Duration::from_millis(1500));
    o
}

fn checks(software: &str) -> Option<Report> {
    if cfg!(debug_assertions) {
        eprintln!("the image checks run in a release build only (cargo test --release)");
        return None;
    }
    let car = car(software)?;
    let limits = Limits::of(car.rig()).unwrap();
    let mut o = obd(&car);
    let r = check::run(&car, &mut o, &[], &limits);
    println!("{}", r.text());
    println!("{}", serde_json::to_string_pretty(&r.results).unwrap());
    let s = car.snapshot();
    println!("power {:?}, boots {}, {:.1} s; events: {:?}", s.power, s.boots, s.ms / 1000.0, s.events);
    car.stop();
    Some(r)
}

fn status(r: &Report, check: &str) -> Status {
    r.results.iter().find(|x| x.check == check).map_or(Status::Skipped, |x| x.status)
}

/// The VK56DE car passes what it does well. Known failures, left to fail here until fixed
/// (2026-12-17): it stalls when the pedal is released in drive against the brake after the
/// stall test, and then catches and dies again on restart; a fresh unit has P0603 pending (no
/// kept memory).
#[test]
fn the_vk56de_car_starts_idles_revs_and_answers_its_scan() {
    let Some(r) = checks("9GC4B") else { return };
    for c in ["start", "idle", "free_rev", "diagnostics"] {
        assert_eq!(status(&r, c), Status::Pass, "{c}: {}", r.text());
    }
}

#[test]
fn the_lq4_car_passes_every_check() {
    let Some(r) = checks("12587603") else { return };
    for c in check::CHECKS {
        assert_eq!(status(&r, c), Status::Pass, "{c}: {}", r.text());
    }
}

/// Every controller definition's `[sim.checks]` reads, with known names and evidence grades.
#[test]
fn every_controllers_check_limits_read() {
    let lib = Library::load_default().unwrap();
    for (id, _) in rig::rigs(&lib) {
        let r = rig::Rig::load(&lib, &id, None).unwrap();
        let l = Limits::of(&r).unwrap_or_else(|e| panic!("{e}"));
        for (name, x) in &l.limits {
            assert!(x.value.is_some() || x.min.is_some() || x.max.is_some(), "{id}: {name} has no bound");
            assert!(!x.source.is_empty(), "{id}: {name} says no source");
        }
    }
}

#[test]
fn an_unknown_limit_is_refused() {
    let lib = Library::load_default().unwrap();
    let mut r = rig::Rig::load(&lib, "gm-pcm-p59", None).unwrap();
    r.checks.insert("redline".into(), toml::Value::Table(toml::toml! { value = 6000 evidence = "I" }));
    assert!(Limits::of(&r).unwrap_err().contains("unknown limit 'redline'"));
}
