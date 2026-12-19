//! A vehicle definition's controllers on their bus around the emulated one: the Armada's ECM,
//! behaviour TCU and replayed body modules. No real controller's image is used
//! (an image that spins in place stands in for the ECM's).

use std::time::{Duration, Instant};

use patina_defs::Library;
use patina_re::{plant::engine::Controls, rig::Rig};
use patina_sim::Range;
use patina_virtual::{
    Car, CarSpec,
    vehicle::{self, Drive},
};

fn lib() -> Library {
    Library::load_default().unwrap()
}

fn spinning() -> Vec<u8> {
    let mut rom = vec![0u8; 0x80000];
    rom[0..4].copy_from_slice(&0x0000_0100u32.to_be_bytes());
    rom[4..8].copy_from_slice(&0xffff_bffcu32.to_be_bytes());
    rom[0x100..0x104].copy_from_slice(&[0xaf, 0xfe, 0x00, 0x09]); // bra 0x100; nop
    rom
}

#[test]
fn the_armada_puts_its_tcu_and_body_modules_on_the_ecms_bus() {
    let lib = lib();
    let rig = Rig::load(&lib, "nissan-ecm-vk56de-armada-2011", None).unwrap();
    assert_eq!(vehicle::vehicles_for(&lib, &rig.controller).iter().map(|v| v.0.as_str()).collect::<Vec<_>>(), ["nissan-armada-2011"]);
    let v = vehicle::build(&lib, &patina_vendor::behaviors(&[&patina_nissan::Nissan]), "nissan-armada-2011", &rig).unwrap();
    let [bus] = v.buses.as_slice() else { panic!("{:?}", v.buses) };
    let view = bus.view();
    assert_eq!((view.name.as_str(), view.controller, view.wire, view.firmware.as_str()), ("can", 1, true, "ECM"));
    let nodes: Vec<(&str, &str)> = view.nodes.iter().map(|n| (n.name.as_str(), n.kind.as_str())).collect();
    assert_eq!(nodes, [("TCU", "behavior"), ("body", "replay")]);
    // A behaviour TCU needs its vendor crate's behaviour.
    let e = vehicle::build(&lib, &patina_sim::Behaviors::new(), "nissan-armada-2011", &rig).unwrap_err();
    assert!(e.contains("nissan-legacy-tcu"), "{e}");
}

#[test]
fn the_whole_bus_reaches_the_wire_and_the_selector_reaches_the_gearbox() {
    let lib = lib();
    let rig = Rig::load(&lib, "nissan-ecm-vk56de-armada-2011", None).unwrap();
    let v = vehicle::build(&lib, &patina_vendor::behaviors(&[&patina_nissan::Nissan]), "nissan-armada-2011", &rig).unwrap();
    let car = Car::start(CarSpec {
        image: spinning(),
        rig,
        state_dir: None,
        auto_start: false,
        controls: Controls::default(),
        vehicle: Some(v.name),
        buses: v.buses,
    });
    car.drive(Drive { range: Range::Drive, brake: 1.0, ..Drive::default() });
    // The TCU's and the body modules' frames come out of the diagnostic connector.
    let mut seen = std::collections::BTreeSet::new();
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end && !(seen.contains(&0x174) && seen.contains(&0x280)) {
        if let Some((id, _)) = car.from_ecm(Duration::from_millis(50)) {
            seen.insert(id);
        }
    }
    assert!(seen.contains(&0x174) && seen.contains(&0x280), "{seen:x?}");
    // The inside view: the bus, who sends what, and the gearbox in Drive.
    std::thread::sleep(Duration::from_millis(200));
    let s = car.snapshot();
    let bus = &s.buses[0];
    assert_eq!(bus.traffic[&0x174].from, "TCU");
    assert_eq!(bus.traffic[&0x280].from, "body");
    assert!(bus.nodes[0].status[0].contains("· D"), "{:?}", bus.nodes[0].status);
    assert_eq!(s.drive.range, Range::Drive);
    car.stop();
}

#[test]
fn the_replayed_meter_sends_the_speed_the_transmission_drives_the_vehicle_at() {
    use patina_re::sh::sh7058::board::CanPeer;
    let lib = lib();
    let rig = Rig::load(&lib, "nissan-ecm-vk56de-armada-2011", None).unwrap();
    let mut v = vehicle::build(&lib, &patina_vendor::behaviors(&[&patina_nissan::Nissan]), "nissan-armada-2011", &rig).unwrap();
    let bus = &mut v.buses[0];
    bus.drive(&Drive { range: Range::Drive, brake: 0.0, ..Drive::default() });
    let mut out = Vec::new();
    for ms in 0..15_000 {
        bus.tick(ms, &[], Some(2000.0), &mut out);
        out.clear();
    }
    let view = bus.view();
    let tcu = view.nodes[0].status.join(" ");
    let kmh: f64 = tcu.split(" km/h").next().and_then(|x| x.rsplit(' ').next()).and_then(|x| x.parse().ok()).unwrap_or_else(|| panic!("{tcu}"));
    assert!(kmh > 20.0, "{tcu}");
    // 0x280 B4:B5, 0.01 km/h (nissan-legacy-body), the rest of the message its data.
    let last = &view.traffic[&0x280].last;
    let sent = f64::from(u16::from_be_bytes([last[4], last[5]])) * 0.01;
    assert!((sent - kmh).abs() < 1.0, "0x280 says {sent} km/h, the TCU {tcu}");
    assert_eq!(last[2], 0x80, "the fuel level from the message's data");
    assert!(view.nodes[1].status.join(" ").contains("vehicle_speed"), "{:?}", view.nodes[1].status);
}

#[test]
fn a_log_holds_the_bus_and_the_car() {
    let lib = lib();
    let rig = Rig::load(&lib, "nissan-ecm-vk56de-armada-2011", None).unwrap();
    let v = vehicle::build(&lib, &patina_vendor::behaviors(&[&patina_nissan::Nissan]), "nissan-armada-2011", &rig).unwrap();
    let car = Car::start(CarSpec {
        image: spinning(),
        rig,
        state_dir: None,
        auto_start: false,
        controls: Controls::default(),
        vehicle: Some(v.name),
        buses: v.buses,
    });
    let dir = std::env::temp_dir().join(format!("patina-car-log-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("drive.mf4");
    car.log_to(Some(&path)).unwrap();
    std::thread::sleep(Duration::from_millis(2500));
    car.log_to(None).unwrap();
    car.stop();

    let mdf = mf4_rs::Mdf::from_file(path.to_str().unwrap()).unwrap();
    let groups = mdf.groups().unwrap();
    // The bus's frames (the TCU's, the body modules'), then the car's values.
    let frames = &groups[0];
    assert_eq!(frames.name.as_deref(), Some("CAN"));
    assert!(frames.record_count > 100, "{} frames", frames.record_count);
    let ids = mdf.read("CAN_DataFrame", &mf4_rs::ReadOptions::new().group(0usize)).unwrap();
    let has = |id: u16| ids.values.iter().any(|v| matches!(v, Some(mf4_rs::DecodedValue::ByteArray(b)) if b[1..3] == id.to_le_bytes()));
    assert!(has(0x174) && has(0x280), "the TCU's gear and the body's frames");

    let series = patina_log::read_signals(&path).unwrap();
    let rpm = series.iter().find(|s| s.name == "Engine speed").expect("the car's values");
    assert_eq!(rpm.quantity, Some(patina_core::Quantity::EngineSpeed));
    assert!(rpm.values.len() >= 15, "a record every 100 ms: {}", rpm.values.len());
    assert!(rpm.time.windows(2).all(|w| w[1] > w[0]), "{:?}", rpm.time);
    let _ = std::fs::remove_dir_all(dir);
}
