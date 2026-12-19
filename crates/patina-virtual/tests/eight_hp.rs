//! A ZF 8HP70 (Gen 1) behind the Armada's VK56DE ECM, its TCU running the open firmware's
//! Nissan profile: what the stock ECM makes of the 8HP's gears, true (1–8) against virtual
//! (capped at 5). The vehicle is a planned variant of the Armada, defined here as a project
//! defines its own build ([`VARIANT`], loaded over the library from a project's `defs/`).
//!
//! The image tests run the real 9GC4B ECM image (found in a project's `images/`) and read the
//! ECM's own gear cells: its 0x174 handler (0xE37CE) puts the engaged gear − 1 at 0xFFFF10D8 and
//! the target gear − 1 at 0xFFFF10D9 when the nibble is 1–7, and 0 (1st) otherwise — the same
//! decode as the VQ40DE's 9CJ3A (notes/KNOWLEDGE.md §3b) [O: disassembly, and the runs below].
//! With AllDogs' 8-gear patch (D-N5) ported to it (`defs/patches/nissan-9gc4b-8gear.toml`) it
//! takes 8th as 8th.

use std::{cell::RefCell, rc::Rc};

use patina_core::GearReport;
use patina_defs::Library;
use patina_re::{
    Image,
    plant::engine::Controls,
    rig::{self, EcuState, Rig},
    sh::emu::{Machine, Stop},
    sh::sh7058::board::{CanPeer, cycles},
};
use patina_sim::Range;
use patina_virtual::vehicle::{self, Drive};

const VEHICLE: &str = "armada-8hp70";

/// The planned build, as a project's `defs/vehicles/armada-8hp70.toml`: the Armada with the
/// 8HP70 and its Nissan-profile TCU in place of the RE5R05A and its TCU.
const VARIANT: &str = r#"
name = "2011 Nissan Armada with a ZF 8HP70 (planned)"
engine = "vk56de"
ecm = "nissan-ecm-vk56de-armada-2011"
transmission = "zf-8hp70"
note = "A test fixture: the Armada's chassis, the 8HP70 and its Nissan-profile TCU [I]."

[chassis]
mass_kg = 2600
tire_diameter_in = 32.6
final_drive = 2.94
driveline_efficiency = 0.85
rolling_resistance = 0.012
cd_a = 1.4
evidence = "I"
note = "as nissan-armada-2011"

[sim]
note = "The Armada's bus with the 8HP's TCU on it."
diagnostic_bus = "can"
variant_of = "nissan-armada-2011"

[[sim.buses]]
name = "can"
note = "the vehicle's CAN, 500 kbit/s, with the diagnostic connector"

[[sim.nodes]]
name = "ECM"
kind = "firmware"
can = { 1 = "can" }

[[sim.nodes]]
name = "TCU"
kind = "behavior"
controller = "zf-8hp70-tcu-nissan"
bus = "can"
obd = { request = 0x7E1, response = 0x7E9, name = "TCM-TransmisCtrl" }

[[sim.nodes]]
name = "body"
kind = "replay"
message_set = "nissan-legacy-body"
bus = "can"
"#;
/// 0x174's receive record in the 9GC4B (entry 11 of the table at 0x976C: 0xFFFF4123 + 10 × 11)
/// and its data, then the ECM's decoded gears.
const RECORD_174: u32 = 0xffff_4191;
const ENGAGED: u32 = 0xffff_10d8;
const TARGET: u32 = 0xffff_10d9;
const HANDLER_174: u32 = 0xe37ce;
/// What the handler classifies B3's high nibble into (two if-chains; 8 was in neither).
const CLASS_A: u32 = 0xffff_2a65;
const CLASS_B: u32 = 0xffff_28ce;
/// The gear number (engaged − 1 + 1 on this automatic calibration), and the inverse gear ratio
/// the routine at 0xF23B2 moves toward the table 0x9108's entry for max(engaged, target).
const GEAR_NUMBER: u32 = 0xffff_15f9;
const INVERSE_RATIO: u32 = 0xffff_33e8;

/// The library with a project holding [`VARIANT`] over it.
fn lib() -> Library {
    let project = std::env::temp_dir().join(format!("patina-8hp-project-{}", std::process::id()));
    let vehicles = project.join("defs").join("vehicles");
    // Once: the tests run side by side, and one must not read the file while another rewrites it.
    static WRITTEN: std::sync::Once = std::sync::Once::new();
    WRITTEN.call_once(|| {
        std::fs::create_dir_all(&vehicles).unwrap();
        std::fs::write(vehicles.join(format!("{VEHICLE}.toml")), VARIANT).unwrap();
    });
    let lib = Library::load_with(Library::discover().unwrap(), Some(&project)).unwrap();
    assert!(lib.in_project("vehicles", VEHICLE));
    lib
}

fn image() -> Option<Vec<u8>> {
    match patina_re::rig::find_image(&patina_defs::Library::load_default().unwrap(), "9GC4B") {
        Some(p) => Some(std::fs::read(p).expect("the 9GC4B image")),
        None => {
            eprintln!("no image of software 9GC4B in a project's images/: skipped");
            None
        }
    }
}

/// The 9GC4B with the 8-gear patch applied, checksums fixed.
fn patched(stock: &[u8]) -> Vec<u8> {
    let p = lib().patch("nissan-9gc4b-8gear").unwrap().clone();
    patina_cal::Registry::new().apply_patch(&p, stock).unwrap().image
}

/// The 0x174 handler run alone: (engaged cell, target cell, the two classes), the class cells
/// first set to 0x5A to show which B3 values leave them stale.
fn decode(img: &Image, b3: u8) -> (u8, u8, u8, u8) {
    let mut m = Machine::new(img);
    // Flags, age, then B0..B7 as the 8HP's TCU sends them (FF E7 1C, B3, counter …).
    m.set_memory(RECORD_174, &[0x80, 0, 0xff, 0xe7, 0x1c, b3, 0x05, 0, 0, 0]);
    m.set_memory(CLASS_A, &[0x5a]);
    m.set_memory(CLASS_B, &[0x5a]);
    m.call(HANDLER_174);
    assert_eq!(m.run(100_000), Stop::Returned, "B3 {b3:#04x}");
    let b = |a| m.peek(a, 1).unwrap() as u8;
    (b(ENGAGED), b(TARGET), b(CLASS_A), b(CLASS_B))
}

/// The 8HP Armada is a variant: the VK56DE ECM's default vehicle stays the 5AT one (a variant
/// from the project does not take its place), the 8HP's TCU is the Nissan-profile one, and it
/// reports virtual gears capped at 5 by default.
#[test]
fn the_8hp_variant_is_chosen_by_name_and_caps_its_gears_at_five() {
    let lib = lib();
    let rig = Rig::load(&lib, "nissan-ecm-vk56de-armada-2011", None).unwrap();
    assert_eq!(vehicle::vehicles_for(&lib, &rig.controller).iter().map(|v| v.0.as_str()).collect::<Vec<_>>(), ["nissan-armada-2011"]);
    let mut v = vehicle::build(&lib, &patina_vendor::behaviors(&[&patina_nissan::Nissan]), VEHICLE, &rig).unwrap();
    let bus = &mut v.buses[0];
    bus.drive(&Drive { range: Range::Drive, brake: 0.0, grade: 0.0 });
    let mut out = Vec::new();
    let mut nibbles = std::collections::BTreeSet::new();
    // The engine held at 2500 rpm and no ECM on the bus: the TCU misses its frames, limps
    // (U0100) into 6th — what the valve body gives unpowered — and still reports 5th.
    for ms in 0..20_000 {
        bus.tick(ms, &[], Some(2500.0), &mut out);
        out.clear();
        if let Some(t) = bus.view().traffic.get(&0x174) {
            nibbles.insert(t.last[3]);
        }
    }
    let view = bus.view();
    let tcu = view.nodes[0].status.join(" ");
    assert!(tcu.starts_with("zf-8hp70 · D gear 6 · LIMP · reports 5 → 5"), "{tcu}");
    assert!(tcu.contains("U0100"), "{tcu}");
    assert!(nibbles.iter().all(|b| b >> 4 <= 5 && b & 15 <= 5), "0x174 B3 seen: {nibbles:x?}");
    assert!(nibbles.contains(&0x55));
}

/// The ECM's 0x174 handler on the 9GC4B image, run alone for each B3 the 8HP can send.
#[test]
fn the_9gc4b_reads_gear_code_8_as_first() {
    let Some(bytes) = image() else { return };
    let lib = lib();
    let rig = rig::for_image(&lib, &bytes).unwrap();
    assert_eq!(rig.software.as_deref(), Some("9GC4B"), "the addresses here are the 9GC4B's");
    let img = Image::new(bytes);
    let gears = |b3: u8| -> (u8, u8) {
        let d = decode(&img, b3);
        (d.0, d.1)
    };
    // Gears 1–7, steady: gear − 1 in both cells.
    for g in 1..=7u8 {
        assert_eq!(gears(g << 4 | g), (g - 1, g - 1), "gear {g}");
    }
    // 8th, true: both cells 0, the ECM's 1st.
    assert_eq!(gears(0x88), (0, 0));
    // The 7→8 upshift in progress: engaged 7th, target "1st" — a downshift as the ECM sees it.
    assert_eq!(gears(0x87), (6, 0));
    // Virtual gears capped at 5: 6th–8th are sent as 5th.
    assert_eq!(gears(0x55), (4, 4));
    // 8 is in neither classification chain: both class cells keep what they held.
    let d = decode(&img, 0x88);
    assert_eq!((d.2, d.3), (0x5a, 0x5a));
}

/// The patched handler: gears 1–8 each in their own cell, 8 classed with 1–7 (class 0 and 8,
/// "in a forward gear"), the other codes as before.
#[test]
fn the_patched_9gc4b_reads_gears_one_to_eight() {
    let Some(stock) = image() else { return };
    let stock_img = Image::new(stock.clone());
    let img = Image::new(patched(&stock));
    for g in 1..=8u8 {
        assert_eq!(decode(&img, g << 4 | g), (g - 1, g - 1, 0, 8), "gear {g}");
    }
    // The 7→8 upshift: engaged 7th, target 8th; and 6→7 for the spec's prediction (0x76).
    let up = |b3| {
        let d = decode(&img, b3);
        (d.0, d.1)
    };
    assert_eq!(up(0x87), (6, 7));
    assert_eq!(up(0x76), (5, 6));
    // Everything else as stock: reverse, P/N, and the codes the stock reads as 1st.
    for b3 in [0x99, 0xaa, 0x00, 0xbb, 0xff, 0x9a, 0xa9] {
        assert_eq!(decode(&img, b3), decode(&stock_img, b3), "B3 {b3:#04x}");
    }
}

/// The whole car, unpaced: the 9GC4B image on its rig with the 8HP Armada's bus, launched at
/// half pedal for 29 s, then the pedal lifted so the 8HP climbs to 8th at about 105 km/h.
/// Returns, sampled every 500 ms after 34 s: (TCU gear, ECM engaged cell, ECM target cell,
/// gear number, inverse ratio).
fn drive(bytes: &[u8], report: GearReport) -> Vec<(String, u8, u8, u8, u16)> {
    let lib = lib();
    let image = Image::new(bytes.to_vec());
    let rig = rig::for_image(&lib, &image.bytes).unwrap();
    let buses = vehicle::build_with(&lib, &patina_vendor::behaviors(&[&patina_nissan::Nissan]), VEHICLE, &rig, Some(report)).unwrap().buses;
    let buses: Vec<Rc<RefCell<vehicle::Bus>>> = buses.into_iter().map(|b| Rc::new(RefCell::new(b))).collect();
    let mut sim = rig.start(&image, &EcuState::default()).unwrap();
    for b in &buses {
        sim.peers.push(Box::new(b.clone()));
    }
    sim.engine.as_mut().unwrap().controls = Controls { coolant_c: 88.0, intake_c: 30.0, starter: true, ..Controls::default() };
    let mut samples = Vec::new();
    let mut t = 0.0;
    while t < 44_000.0 {
        if t >= 3000.0 {
            for b in &buses {
                b.borrow_mut().drive(&Drive { range: Range::Drive, brake: 0.0, grade: 0.0 });
            }
        }
        let e = sim.engine.as_mut().unwrap();
        e.controls.pedal = if t < 4000.0 {
            0.0
        } else if t < 32_000.0 {
            0.5
        } else {
            0.08
        };
        if t >= 1500.0 {
            e.controls.starter = false;
        }
        let end = sim.machine.cycle + cycles(500.0);
        while sim.machine.cycle < end {
            assert!(sim.run(end - sim.machine.cycle).is_none(), "the ECM stopped");
        }
        t += 500.0;
        if t >= 34_000.0 {
            let tcu = buses[0].borrow().view().nodes[0].status[0].clone();
            let m = &sim.machine;
            samples.push((
                tcu,
                m.peek(ENGAGED, 1).unwrap() as u8,
                m.peek(TARGET, 1).unwrap() as u8,
                m.peek(GEAR_NUMBER, 1).unwrap() as u8,
                m.peek(INVERSE_RATIO, 2).unwrap() as u16,
            ));
        }
    }
    samples
}

#[test]
fn the_9gc4b_car_sees_eighth_as_first_unless_the_gears_are_capped() {
    let Some(bytes) = image() else { return };
    let (b, c) = (bytes.clone(), bytes);
    let true_gears = std::thread::spawn(move || drive(&b, GearReport::True));
    let capped = drive(&c, GearReport::Virtual { cap: 5 });
    let true_gears = true_gears.join().unwrap();
    for (s, ..) in true_gears.iter().chain(&capped) {
        assert!(s.contains("D gear 8"), "the 8HP is in 8th by now: {s}");
    }
    assert!(true_gears.iter().all(|s| (s.1, s.2, s.3) == (0, 0, 1)), "true 8th reads as the ECM's 1st: {true_gears:?}");
    assert!(capped.iter().all(|s| (s.1, s.2, s.3) == (4, 4, 5)), "capped 8th reads as 5th: {capped:?}");
}

/// The patched image in the same drive with true gears: the ECM holds 8th, its gear number is
/// 8, and its inverse ratio settles on 7th's value (G1 / P2: 8th reads 7th's cell, 0xB6DF).
#[test]
fn the_patched_9gc4b_car_sees_eighth() {
    let Some(stock) = image() else { return };
    let run = drive(&patched(&stock), GearReport::True);
    for s in &run {
        assert!(s.0.contains("D gear 8"), "the 8HP is in 8th by now: {}", s.0);
        assert_eq!((s.1, s.2, s.3), (7, 7, 8), "the ECM in 8th: {run:x?}");
    }
    assert_eq!(run.last().unwrap().4, 0xb6df, "{run:x?}");
}

/// The patched image keeps pulling above 5th (P8): at 30 % pedal on the level the 8HP is in 6th
/// from about 36 s, and the ECM's torque factor 0xFFFF1A30 (about 0.75 below 6th) and throttle
/// target 0xFFFF46BE (about 0x380) hold. Without P8 the routine at 0x76106 loaded zeros from
/// its per-gear tables for gear 6, the factor fell to 0 and the target to about 0xD0.
#[test]
fn the_patched_9gc4b_pulls_in_sixth() {
    let Some(stock) = image() else { return };
    let lib = lib();
    let image = Image::new(patched(&stock));
    let rig = rig::for_image(&lib, &image.bytes).unwrap();
    let buses = vehicle::build_with(&lib, &patina_vendor::behaviors(&[&patina_nissan::Nissan]), VEHICLE, &rig, Some(GearReport::True)).unwrap().buses;
    let buses: Vec<Rc<RefCell<vehicle::Bus>>> = buses.into_iter().map(|b| Rc::new(RefCell::new(b))).collect();
    let mut sim = rig.start(&image, &EcuState::default()).unwrap();
    for b in &buses {
        sim.peers.push(Box::new(b.clone()));
    }
    sim.engine.as_mut().unwrap().controls = Controls { coolant_c: 88.0, intake_c: 30.0, starter: true, ..Controls::default() };
    let mut t = 0.0;
    let mut sixth = Vec::new();
    while t < 46_000.0 {
        if t >= 3000.0 {
            for b in &buses {
                b.borrow_mut().drive(&Drive { range: Range::Drive, brake: 0.0, grade: 0.0 });
            }
        }
        let e = sim.engine.as_mut().unwrap();
        e.controls.pedal = if t < 5000.0 { 0.0 } else { 0.3 };
        if t >= 1500.0 {
            e.controls.starter = false;
        }
        let end = sim.machine.cycle + cycles(500.0);
        while sim.machine.cycle < end {
            assert!(sim.run(end - sim.machine.cycle).is_none(), "the ECM stopped");
        }
        t += 500.0;
        let m = &sim.machine;
        if t >= 38_000.0 {
            let tcu = buses[0].borrow().view().nodes[0].status[0].clone();
            sixth.push((tcu, m.peek(GEAR_NUMBER, 1).unwrap(), m.peek(0xffff_1a30, 2).unwrap(), m.peek(0xffff_46be, 2).unwrap()));
        }
    }
    for s in &sixth {
        assert!(s.0.contains("D gear 6"), "the 8HP is in 6th by now: {}", s.0);
        assert_eq!(s.1, 6, "the ECM's gear number: {sixth:x?}");
        assert!(s.2 > 0x8000, "the torque factor holds in 6th: {sixth:x?}");
        assert!(s.3 > 0x300, "the throttle target follows the pedal in 6th: {sixth:x?}");
    }
}

/// End to end, as Patina would do it to a real ECM: the stock 9GC4B boots with the key on; the
/// core's flash engine, with the Nissan method, reads it whole (the backup), writes the D-N5
/// image through the ECM's own boot loader over its diagnostic CAN, and reads it back. The
/// image the ECM then holds (the loader's records aside) is driven in the 8HP Armada: 8th.
/// About six minutes: `cargo test --release -p patina-virtual --test eight_hp -- --ignored`.
#[test]
#[ignore]
fn the_9gc4b_flashed_through_its_own_loader_sees_eighth() {
    use patina_flash::method;
    use patina_transport::CanConfig;
    let Some(stock) = image() else { return };
    let image = patched(&stock);
    let lib = lib();
    let flash = lib.controllers().values().find_map(|c| c.flash.as_ref().filter(|f| f.fits(&stock))).expect("a [flash] for the 9GC4B");
    let methods = patina_vendor::flash_methods(&[&patina_nissan::Nissan]);
    let m = methods.get(&flash.method).expect("the method");
    let mut ch = patina_virtual::Lockstep::start(stock.clone(), "9GC4B", CanConfig::normal(500_000)).unwrap();
    ch.idle(3000.0).unwrap();
    // Refused unless the SHA-256 is the one confirmed.
    let mut keep = |_: &[u8]| -> Result<String, String> { Ok("kept".into()) };
    assert!(method::flash_controller(m, flash, &mut ch, &image, "0000", &mut keep, &mut |_| {}).is_err());
    let mut backup = Vec::new();
    let mut keep = |b: &[u8]| -> Result<String, String> {
        backup = b.to_vec();
        Ok("kept".into())
    };
    let sha = patina_cal::sha256_hex(&image);
    let f = method::flash_controller(m, flash, &mut ch, &image, &sha, &mut keep, &mut |_| {}).expect("flashed");
    assert_eq!(backup, stock, "the backup is the ECM's stock image");
    assert!(f.kept_differences > 0 && f.after.len() == image.len());
    for (a, (x, y)) in f.after.iter().zip(&image).enumerate() {
        assert!(x == y || flash.is_kept(a as u64), "{a:#x}: {x:02x} read back, {y:02x} written");
    }
    let run = drive(&f.after, GearReport::True);
    for s in &run {
        assert!(s.0.contains("D gear 8"), "the 8HP is in 8th by now: {}", s.0);
        assert_eq!((s.1, s.2, s.3), (7, 7, 8), "the flashed ECM in 8th: {run:x?}");
    }
}
