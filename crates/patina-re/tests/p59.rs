//! A GM P59 image on its board, answering OBD-II over J1850 VPW. The image is not in Patina:
//! the image tests run on a stock P59 bin (OS 12587603, the 2004 LQ4) in a project's `images/`;
//! without it only the board in the definitions is checked.

use patina_defs::Library;
use patina_re::Image;
use patina_re::cpu32::board::Board32;
use patina_re::rig::{self, Rig};
use patina_re::sh::emu::Stop;

fn board() -> Board32 {
    let lib = Library::load_default().unwrap();
    Rig::load(&lib, "gm-pcm-p59", None).unwrap().board32.unwrap()
}

#[test]
fn the_board_comes_from_the_definitions_with_every_entry_graded() {
    let b = board();
    assert_eq!(b.cpu, "mc68336");
    assert!(b.analog.iter().all(|a| !a.evidence.is_empty()));
    let c = b.crank.as_ref().expect("a crank");
    assert!(![&c.evidence, &c.period.evidence, &c.reference.evidence, &c.tpu.as_ref().unwrap().evidence].iter().any(|e| e.is_empty()));
    for c in &b.chips {
        assert!(c.counters.iter().all(|k| !k.evidence.is_empty()));
        assert!(c.fixed.iter().all(|k| !k.evidence.is_empty()));
        assert!(c.read_masks.iter().all(|k| !k.evidence.is_empty()));
    }
    assert!(b.tpu.iter().all(|f| !f.evidence.is_empty()));
    let mut other = b.clone();
    other.cpu = "sh7058".into();
    assert!(other.build(&Image::new(vec![0; 16])).is_err());
    // The engine's wheels give the decoder its teeth and the cam the window the PCM's cylinder
    // tables and cam test need (high from tooth 4 of the second turn for one turn).
    let cam = c.cam.as_ref().unwrap();
    assert_eq!((c.teeth, cam.rise, cam.high), (24, 28, 24));
    assert!(cam.counters.len() == 2 && cam.counters.iter().all(|k| !k.evidence.is_empty()));
    assert!(b.spi.len() == 6 && b.spi.iter().all(|s| !s.evidence.is_empty()));
    assert_eq!(b.engine.as_ref().unwrap().firing_order, [1, 8, 7, 2, 6, 5, 4, 3]);
}

#[test]
fn the_lq4_cranks_on_its_starter_and_burns_what_it_is_given() {
    use patina_re::plant::engine::{Controls, Engine};
    let lib = Library::load_default().unwrap();
    let spec = Rig::load(&lib, "gm-pcm-p59", None).unwrap().engine.unwrap();
    let hz = 4_000_000;
    let mut e = Engine::detached(spec, 0.0, hz);
    // The plate opened a little, as the throttle module holds it for a start.
    e.controls = Controls { starter: true, throttle: 0.04, ..Controls::default() };
    let mut at = 0;
    let mut turned = 0.0;
    for _ in 0..1000 {
        at += hz / 1000;
        turned += e.step(at);
    }
    // One second on the starter: at its speed, the crank turned accordingly, the manifold
    // pulled down a little.
    assert!((e.rpm - 220.0).abs() < 5.0, "{}", e.rpm);
    assert!(turned > 1000.0, "{turned}");
    // 14 ms into cylinder 1's port (46 mg after the injector's opening time at the sagging
    // supply, of which the warm port's wall keeps a share), then its spark 10° before top dead
    // centre: the cranking charge of about 490 mg burns a little rich.
    e.inject(0, 14.0, at);
    e.spark(at + 100, 1, 10.0, 0.0);
    let f = e.log.firings.last().unwrap();
    assert_eq!(f.cylinder, 1);
    assert!((f.advance - 10.0).abs() < 1e-6 && f.work_j > 0.0, "{f:?}");
    assert!((30.0..46.5).contains(&f.fuel_mg) && f.air_mg > 450.0, "{f:?}");
    assert!((0.85..1.0).contains(&f.lambda), "{f:?}");
}

fn image() -> Option<Image> {
    let path = rig::find_image(&Library::load_default().ok()?, "12587603")?;
    Some(Image::new(std::fs::read(path).expect("the P59 image")))
}

#[test]
fn boots_and_answers_obd_over_j1850() {
    let Some(image) = image() else {
        eprintln!("no image of software 12587603 in a project's images/: skipped");
        return;
    };
    let lib = Library::load_default().unwrap();
    let mut rig = rig::for_image(&lib, &image.bytes).unwrap().start32(&image).unwrap();
    // Start-up: the PCM announces itself on the bus.
    assert_eq!(rig.run_for(5.0), Stop::StepLimit);
    let start = rig.sent();
    assert!(start.iter().any(|f| f[..3] == [0xe8, 0xff, 0x10]), "start-up frames: {:?}", start.iter().map(|f| patina_core::hex::spaced(f)).collect::<Vec<_>>());
    let ask = |rig: &mut patina_re::cpu32::board::Rig32, req: &[u8]| -> Vec<Vec<u8>> {
        let before = rig.sent().len();
        rig.receive(req);
        rig.run_for(0.5);
        rig.sent()[before..].iter().filter(|f| f[..3] == [0x48, 0x6b, 0x10]).cloned().collect()
    };
    // Mode 01 PID 00, functional: the PIDs supported, from node 0x10 (the PCM).
    let r = ask(&mut rig, &[0x68, 0x6a, 0xf1, 0x01, 0x00]);
    assert_eq!(r.len(), 1, "{:?}", r.iter().map(|f| patina_core::hex::spaced(f)).collect::<Vec<_>>());
    assert_eq!(r[0][3..5], [0x41, 0x00]);
    assert_eq!(r[0].len(), 9);
    // Engine speed: stopped.
    let r = ask(&mut rig, &[0x68, 0x6a, 0xf1, 0x01, 0x0c]);
    assert_eq!(r[0][3..], [0x41, 0x0c, 0, 0]);
    // The VIN, in five frames (mode 09 PID 02).
    let r = ask(&mut rig, &[0x68, 0x6a, 0xf1, 0x09, 0x02]);
    assert_eq!(r.len(), 5);
    assert!(r.iter().enumerate().all(|(i, f)| f[3..6] == [0x49, 0x02, i as u8 + 1]));
}

#[test]
fn a_frame_before_the_link_is_set_up_is_lost_and_the_next_answered() {
    let Some(image) = image() else {
        eprintln!("no image of software 12587603 in a project's images/: skipped");
        return;
    };
    let lib = Library::load_default().unwrap();
    let mut rig = rig::for_image(&lib, &image.bytes).unwrap().start32(&image).unwrap();
    // A request the moment the PCM powers up, before its firmware has set the link up.
    rig.receive(&[0x68, 0x6a, 0xf1, 0x01, 0x0c]);
    rig.run_for(2.0);
    assert!(!rig.powered_down(), "the PCM stopped at {:06x}", rig.machine.pc);
    assert!(!rig.sent().iter().any(|f| f[..3] == [0x48, 0x6b, 0x10]), "answered a request it could not hear");
    let before = rig.sent().len();
    rig.receive(&[0x68, 0x6a, 0xf1, 0x01, 0x0c]);
    rig.run_for(0.5);
    assert!(rig.sent()[before..].iter().any(|f| f[..5] == [0x48, 0x6b, 0x10, 0x41, 0x0c]), "no answer once running");
}

#[test]
fn reads_the_engine_speed_from_the_crank() {
    let Some(image) = image() else {
        eprintln!("no image of software 12587603 in a project's images/: skipped");
        return;
    };
    let lib = Library::load_default().unwrap();
    let mut rig = rig::for_image(&lib, &image.bytes).unwrap().start32(&image).unwrap();
    rig.run_for(5.0);
    // Held at 800 rpm, as on a motoring dyno.
    rig.engine.as_mut().expect("the P59 board has an engine").controls.hold_rpm = Some(800.0);
    rig.run_for(2.0);
    assert!(rig.crank.as_ref().unwrap().borrow().references > 50);
    // Synchronised (0xffaa92 bit 5) and 800 rpm in its own units (rpm x 5.12, 0xffa562).
    assert_eq!(rig.machine.peek(0xffaa92, 1).unwrap() & 0x20, 0x20);
    assert_eq!(rig.machine.peek(0xffa562, 2), Some(4096));
    let before = rig.sent().len();
    rig.receive(&[0x68, 0x6a, 0xf1, 0x01, 0x0c]);
    rig.run_for(0.5);
    let r: Vec<_> = rig.sent()[before..].iter().filter(|f| f.starts_with(&[0x48, 0x6b, 0x10, 0x41, 0x0c])).cloned().collect();
    assert_eq!(r.len(), 1);
    assert_eq!(u16::from_be_bytes([r[0][5], r[0][6]]) / 4, 800);
}

#[test]
fn fires_every_cylinder_in_order_once_it_knows_the_cam() {
    let Some(image) = image() else {
        eprintln!("no image of software 12587603 in a project's images/: skipped");
        return;
    };
    let lib = Library::load_default().unwrap();
    let mut rig = rig::for_image(&lib, &image.bytes).unwrap().start32(&image).unwrap();
    rig.run_for(3.0);
    let e = rig.engine.as_mut().unwrap();
    e.controls.hold_rpm = Some(800.0);
    rig.run_for(5.0);
    let crank = rig.crank.as_ref().unwrap().borrow();
    // The cylinder is placed (0xffac47 is not 8) and the last two turns fire in LS order.
    assert!(rig.machine.peek(0xffac47, 1).unwrap() < 8);
    let last: Vec<_> = crank.firings.iter().rev().take(8).rev().collect();
    let order: Vec<u8> = last.iter().map(|f| f.cylinder).collect();
    let start = order.iter().position(|&c| c == 1).unwrap();
    let rotated: Vec<u8> = order[start..].iter().chain(&order[..start]).copied().collect();
    assert_eq!(rotated, [1, 8, 7, 2, 6, 5, 4, 3]);
    for f in &last {
        assert!((1.5..4.0).contains(&f.injector_ms), "{f:?}");
        assert!((0.0..40.0).contains(&f.spark_btdc), "{f:?}");
    }
}

#[test]
fn cranks_starts_and_idles_on_its_own_fuel_and_spark() {
    let Some(image) = image() else {
        eprintln!("no image of software 12587603 in a project's images/: skipped");
        return;
    };
    let lib = Library::load_default().unwrap();
    let mut rig = rig::for_image(&lib, &image.bytes).unwrap().start32(&image).unwrap();
    // Key on, a warm engine, the pedal up: the PCM sets the plate through its throttle
    // module, which answers every command.
    rig.run_for(2.0);
    let t = rig.throttle.as_ref().unwrap();
    assert!(t.commands > 50 && t.answers == t.commands, "{} commands, {} answers", t.commands, t.answers);
    // On the starter until it runs, at most 3 s, as a driver would.
    rig.engine.as_mut().unwrap().controls.starter = true;
    let mut cranking = Vec::new();
    for _ in 0..30 {
        rig.run_for(0.1);
        let e = rig.engine.as_ref().unwrap();
        if e.log.combustions == 0 {
            cranking.push(e.rpm);
        }
        if e.rpm > 600.0 {
            break;
        }
    }
    rig.engine.as_mut().unwrap().controls.starter = false;
    // Cranked at the starter's speed and caught within the 3 s.
    assert!(cranking.iter().skip(2).all(|r| (200.0..240.0).contains(r)), "{cranking:?}");
    assert!(rig.engine.as_ref().unwrap().rpm > 600.0);
    // A few rich misfires as the start's flare pulls the manifold down, then none.
    rig.run_for(2.0);
    let at_start = rig.engine.as_ref().unwrap().log.misfires;
    assert!(at_start < 20, "{at_start} misfires starting");
    rig.run_for(4.0);
    let e = rig.engine.as_ref().unwrap();
    // A steady idle over the last two seconds on the PCM's own throttle, with few misfires,
    // every cylinder burning near stoichiometric.
    let last: Vec<f64> = e.log.rpm.iter().rev().take(200).map(|r| r.1).collect();
    assert!(last.iter().all(|r| (650.0..1000.0).contains(r)), "{:?}", &last[..10]);
    assert_eq!(e.log.misfires, at_start, "misfires at idle");
    let burns: Vec<_> = e.log.firings.iter().rev().take(16).collect();
    let mut cylinders: Vec<u8> = burns.iter().map(|f| f.cylinder).collect();
    cylinders.sort();
    cylinders.dedup();
    assert_eq!(cylinders, [1, 2, 3, 4, 5, 6, 7, 8]);
    assert!(burns.iter().all(|f| (0.85..1.15).contains(&f.lambda) && f.work_j > 0.0), "{burns:?}");
    // The plate where the PCM put it: it sees the rotation it commanded (0xFF9050) come back
    // (0xFFA598, PID 11), within a count of the link's scale.
    let t = rig.throttle.as_ref().unwrap();
    assert!((0.02..0.08).contains(&t.opening()), "{}", t.opening());
    let peek = |a: u32| rig.machine.peek(a, 2).unwrap() as f64;
    assert!((peek(0xff9050) - peek(0xffa598)).abs() < 30.0, "commanded {}, back {}", peek(0xff9050), peek(0xffa598));
    // The injectors end where the PCM sets them, warm: 0xE710, 1421 / 256 periods of 90°.
    let eoi = rig.crank.as_ref().unwrap().borrow().injection_btdc().unwrap();
    assert!((eoi - 1421.0 / 256.0 * 90.0).abs() < 1e-9, "{eoi}");
    // The PCM reports the speed the engine turns at.
    let rpm = e.rpm;
    let before = rig.sent().len();
    rig.receive(&[0x68, 0x6a, 0xf1, 0x01, 0x0c]);
    rig.run_for(0.5);
    let r: Vec<_> = rig.sent()[before..].iter().filter(|f| f.starts_with(&[0x48, 0x6b, 0x10, 0x41, 0x0c])).cloned().collect();
    assert_eq!(r.len(), 1);
    let reported = f64::from(u16::from_be_bytes([r[0][5], r[0][6]])) / 4.0;
    assert!((reported - rpm).abs() < rpm * 0.05, "reported {reported}, turning {rpm}");
}

#[test]
fn answers_every_request_sent_back_to_back() {
    let Some(image) = image() else {
        eprintln!("no image of software 12587603 in a project's images/: skipped");
        return;
    };
    let lib = Library::load_default().unwrap();
    let mut rig = rig::for_image(&lib, &image.bytes).unwrap().start32(&image).unwrap();
    rig.run_for(2.0);
    rig.engine.as_mut().unwrap().controls.starter = true;
    rig.run_for(1.5);
    rig.engine.as_mut().unwrap().controls.starter = false;
    rig.run_for(3.0);
    rig.take_sent();
    // A tool asking one PID after another, each as soon as the last is answered, a little
    // later each time (so the requests fall at every point of the PCM's own frames). Each is
    // answered, within a second: the PCM sends one frame each 18 ms task, its own broadcasts
    // first. (When the data link took no time on the bus and gave its own frames no
    // completion code, a request right after the PCM's frame made it count that frame lost,
    // send it again and keep quiet for many seconds.)
    let pids = [0x0c, 0x05, 0x10, 0x0b, 0x0e, 0x11];
    let (mut lost, mut slowest, mut seed) = (Vec::new(), 0.0f64, 1u32);
    for i in 0..400 {
        let pid = pids[i % pids.len()];
        let at = rig.seconds();
        rig.receive(&[0x68, 0x6a, 0xf1, 0x01, pid]);
        let mut answered = false;
        while rig.seconds() < at + 1.0 && !answered {
            rig.run_for(0.0005);
            answered = rig.take_sent().iter().any(|f| f.starts_with(&[0x48, 0x6b, 0x10, 0x41, pid]));
        }
        if answered {
            slowest = slowest.max(rig.seconds() - at);
        } else {
            lost.push((i, pid, at));
        }
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        rig.run_for(f64::from(seed >> 16 & 0x3ff) * 20e-6);
    }
    assert!(lost.is_empty(), "{} of 400 unanswered: {lost:x?}", lost.len());
    assert!(slowest < 1.0, "slowest answer {slowest} s");
}

#[test]
fn computes_its_cvns_after_the_key_goes_off_and_answers_with_them_next_time() {
    let Some(image) = image() else {
        eprintln!("no image of software 12587603 in a project's images/: skipped");
        return;
    };
    let lib = Library::load_default().unwrap();
    let r = rig::for_image(&lib, &image.bytes).unwrap();
    let ask_cvns = |rig: &mut patina_re::cpu32::board::Rig32| -> Vec<Vec<u8>> {
        rig.take_sent();
        rig.receive(&[0x68, 0x6a, 0xf1, 0x09, 0x06]);
        rig.run_for(1.0);
        rig.take_sent().into_iter().filter(|f| f.starts_with(&[0x48, 0x6b, 0x10, 0x49, 0x06])).collect()
    };
    // First power-up: it lists PID 06 (09 00: FC 00 00 00) but has no CVNs to give.
    let mut rig = r.start32(&image).unwrap();
    rig.run_for(5.0);
    assert!(ask_cvns(&mut rig).is_empty());
    // Key off: its after-run computes them, then it powers itself down.
    rig.key(false);
    let mut secs = 0;
    while !rig.powered_down() {
        assert!(secs < 60, "still running {secs} s after the key went off");
        rig.run_for(1.0);
        secs += 1;
    }
    assert!((15..40).contains(&secs), "powered down {secs} s after the key went off");
    let kept = rig::EcuState::of32(&rig);
    assert_eq!(kept.ram.as_ref().map(Vec::len), Some(0x1000));
    // Key on again, the kept RAM there: its CVNs, eight of them, one a frame.
    let mut rig = r.start32_with(&image, &kept).unwrap();
    rig.run_for(5.0);
    let cvns = ask_cvns(&mut rig);
    assert_eq!(cvns.len(), 8, "{cvns:02x?}");
    assert!(cvns.iter().enumerate().all(|(i, f)| f.len() == 10 && f[5] == i as u8 + 1), "{cvns:02x?}");
    // Without the kept RAM the next boot has none again.
    let mut rig = r.start32(&image).unwrap();
    rig.run_for(5.0);
    assert!(ask_cvns(&mut rig).is_empty());
}

#[test]
fn a_healthy_idle_fails_none_of_the_circuit_tests_the_board_answers() {
    let Some(image) = image() else {
        eprintln!("no image of software 12587603 in a project's images/: skipped");
        return;
    };
    let lib = Library::load_default().unwrap();
    let mut rig = rig::for_image(&lib, &image.bytes).unwrap().start32(&image).unwrap();
    // Every test that fails reports its index in the code table (0x87F70) through 0x5F110.
    rig.machine.stop_at.insert(0x5f110);
    let mut failed = std::collections::BTreeSet::new();
    let mut run = |rig: &mut patina_re::cpu32::board::Rig32, secs: f64| {
        let end = rig.seconds() + secs;
        while rig.seconds() < end {
            if let Stop::StopAddress { .. } = rig.run_cycles(((end - rig.seconds()) * rig.hz()) as u64 + 1) {
                failed.insert(rig.machine.d[0] & 0xffff);
            }
        }
    };
    run(&mut rig, 2.0);
    rig.engine.as_mut().unwrap().controls.starter = true;
    run(&mut rig, 1.5);
    rig.engine.as_mut().unwrap().controls.starter = false;
    run(&mut rig, 45.0);
    rig.machine.stop_at.clear();
    assert!(rig.engine.as_ref().unwrap().rpm > 450.0);
    // The fuel pump relay and engine speed output (driver status 0xFFBF10), the cam (its
    // edges counted), the eight coils (their drivers' status beside the crank's tooth), the
    // EVAP purge and vent solenoids (drivers on patterns 0xE / 0xD / 0xB), the tank pressure
    // sensor and the two 5 V references.
    let indexes = [
        (59, "P0230"),
        (68, "P0341"),
        (69, "P0342"),
        (70, "P0343"),
        (71, "P0351"),
        (72, "P0352"),
        (73, "P0353"),
        (74, "P0354"),
        (75, "P0355"),
        (76, "P0356"),
        (77, "P0357"),
        (78, "P0358"),
        (91, "P0443"),
        (93, "P0449"),
        (94, "P0452"),
        (133, "P0641"),
        (136, "P0651"),
        (137, "P0654"),
    ];
    let code = |i: u32| rig.machine.peek(0x87f70 + 4 * i, 2).unwrap();
    for (i, c) in indexes {
        assert_eq!(code(i), u32::from_str_radix(&c[1..], 16).unwrap(), "{c}'s index");
        assert!(!failed.contains(&i), "{c} failed");
    }
    // And mode 07 has no pending codes to report.
    let before = rig.sent().len();
    rig.receive(&[0x68, 0x6a, 0xf1, 0x07]);
    rig.run_for(0.5);
    let r: Vec<_> = rig.sent()[before..].iter().filter(|f| f.starts_with(&[0x48, 0x6b, 0x10, 0x47])).cloned().collect();
    assert!(!r.is_empty() && r.iter().all(|f| f[4..f.len() - 1].iter().all(|&b| b == 0)), "{:02x?}", r);
}

#[test]
fn a_drive_in_d_shifts_1_2_3_4_at_the_images_own_speeds_and_locks_the_converter() {
    let Some(image) = image() else {
        eprintln!("no image of software 12587603 in a project's images/: skipped");
        return;
    };
    let lib = Library::load_default().unwrap();
    let mut rig = rig::for_image(&lib, &image.bytes).unwrap().start32(&image).unwrap();
    assert_eq!(rig.levers(), ["P", "R", "N", "D", "3", "2", "1"]);
    rig.run_for(2.0);
    rig.engine.as_mut().unwrap().controls.starter = true;
    rig.run_for(1.5);
    rig.engine.as_mut().unwrap().controls.starter = false;
    rig.run_for(3.0);
    rig.set_lever("D").unwrap();
    rig.run_for(1.0);
    // The PCM reads the range switch and its pressure switches as D (range 3, 0xFFA3AF).
    assert_eq!(rig.machine.peek(0xffa3af, 1), Some(3));
    rig.machine.stop_at.insert(0x5f110);
    let mut failed = std::collections::BTreeSet::new();
    let misfires = rig.engine.as_ref().unwrap().log.misfires;
    // The pedal pressed to 30 % at once and held for a minute; at each shift, the PCM's own
    // vehicle speed (0xFFAEC0, PID 0D's source: km/h = x · 2 / 159).
    rig.engine.as_mut().unwrap().controls.pedal = 0.3;
    let start = rig.seconds();
    let mut at_shift = Vec::new();
    let mut lock_mph = None;
    let mut tps = None;
    let mut stepped = None;
    while rig.seconds() < start + 60.0 {
        if stepped.is_none() && rig.seconds() > start + 1.0 {
            stepped = Some(rig.engine.as_ref().unwrap().log.misfires);
        }
        let shifts = rig.drivetrain.as_ref().unwrap().shifts.len();
        if tps.is_none() && rig.seconds() > start + 5.0 {
            rig.receive(&[0x68, 0x6a, 0xf1, 0x01, 0x11]);
        }
        let end = rig.seconds() + 0.25;
        let before = rig.sent().len();
        while rig.seconds() < end {
            if let Stop::StopAddress { .. } = rig.run_cycles(((end - rig.seconds()) * rig.hz()) as u64 + 1) {
                failed.insert(rig.machine.d[0] & 0xffff);
            }
        }
        if let Some(f) = rig.sent()[before..].iter().find(|f| f.starts_with(&[0x48, 0x6b, 0x10, 0x41, 0x11])) {
            tps = tps.or(Some(f64::from(f[5]) * 100.0 / 255.0));
        }
        let mph = f64::from(rig.machine.peek(0xffaec0, 2).unwrap()) * 2.0 / 159.0 / 1.609;
        if rig.drivetrain.as_ref().unwrap().shifts.len() > shifts {
            at_shift.push(mph);
        }
        let (_, duty) = rig.transmission_outputs();
        if lock_mph.is_none() && duty > 0.0 {
            lock_mph = Some(mph);
        }
    }
    rig.machine.stop_at.clear();
    let d = rig.drivetrain.as_ref().unwrap();
    let shifts: Vec<(u8, u8)> = d.shifts.iter().map(|s| (s.1, s.2)).collect();
    assert_eq!(shifts, [(1, 2), (2, 3), (3, 4)], "{:?}", d.shifts);
    // A lean burn or two as the step fills the manifold faster than the PCM's fuel follows,
    // then none.
    let stepped = stepped.unwrap();
    assert!(stepped - misfires <= 3, "{} misfires on the step", stepped - misfires);
    assert_eq!(rig.engine.as_ref().unwrap().log.misfires, stepped, "the engine misfired while driving");
    // Against the image's own tables at the PCM's throttle: the upshift speeds (0x1A15E,
    // mph × 256, 1-2 / 2-3 / 3-4 rows of 17) and the converter clutch's apply in 4th (0x1A944,
    // 4th's row the third of 17), the 17 columns read as throttle 0–100 % [I].
    let tps = tps.expect("PID 11 answered");
    let row = |table: u32, r: u32| {
        let x = tps / 6.25;
        let (i, f) = (x.floor() as u32, x.fract());
        let at = |k: u32| f64::from(image.u16(u64::from(table + 2 * (17 * r + k.min(16)))).unwrap()) / 256.0;
        at(i) + (at(i + 1) - at(i)) * f
    };
    for (k, mph) in at_shift.iter().enumerate() {
        let want = row(0x1a15e, k as u32);
        assert!((mph - want).abs() < 0.15 * want + 1.5, "{}-{} at {mph:.1} mph, the table says {want:.1} at {tps:.0} %", k + 1, k + 2);
    }
    let lock = lock_mph.expect("the converter clutch applied");
    let want = row(0x1a944, 2);
    assert!((lock - want).abs() < 0.15 * want + 1.5, "lock-up at {lock:.1} mph, the table says {want:.1} at {tps:.0} %");
    assert!(d.lockup_nm > 50.0, "the clutch carries {:.0} N·m", d.lockup_nm);
    // The transmission's own circuit and sensor tests: none failed (P0705 / P0706 range
    // switch, P0711 / P0712 fluid temperature, P0716 / P0717 input speed, P0741 / P0742
    // converter clutch, P0748 pressure control, P0751–P0757 shift solenoids, P1810 pressure
    // switches).
    let code = |i: u32| format!("P{:04X}", rig.machine.peek(0x87f70 + 4 * i, 2).unwrap());
    let all: Vec<String> = failed.iter().map(|&i| code(i)).collect();
    eprintln!("tests failed on the drive: {all:?}; shifts {at_shift:.1?} mph, lock-up {lock:.1} mph at {tps:.0} %");
    for i in [139, 140, 141, 144, 145, 150, 151, 152, 153, 154, 156, 157, 215] {
        assert!(!failed.contains(&i), "{} failed", code(i));
    }
}

#[test]
fn a_pedal_step_from_idle_in_d_drives_off() {
    let Some(image) = image() else {
        eprintln!("no image of software 12587603 in a project's images/: skipped");
        return;
    };
    let lib = Library::load_default().unwrap();
    for pedal in [0.5, 1.0] {
        let mut rig = rig::for_image(&lib, &image.bytes).unwrap().start32(&image).unwrap();
        rig.run_for(2.0);
        rig.engine.as_mut().unwrap().controls.starter = true;
        rig.run_for(1.5);
        rig.engine.as_mut().unwrap().controls.starter = false;
        rig.run_for(3.0);
        rig.set_lever("D").unwrap();
        rig.run_for(2.0);
        // From idle in D, held on the converter, the pedal put down at once: the manifold
        // fills in about 50 ms, the cylinders burn what the PCM gives them (a lean burn or two
        // before its fuel catches up, none rich enough to misfire for long), and the truck
        // pulls away.
        let misfires = rig.engine.as_ref().unwrap().log.misfires;
        rig.engine.as_mut().unwrap().controls.pedal = pedal;
        let mut lowest = f64::MAX;
        let end = rig.seconds() + 4.0;
        while rig.seconds() < end {
            rig.run_for(0.01);
            lowest = lowest.min(rig.engine.as_ref().unwrap().rpm);
        }
        let e = rig.engine.as_ref().unwrap();
        let missed = e.log.misfires - misfires;
        let mph = rig.drivetrain.as_ref().unwrap().speed_mps() * 2.237;
        eprintln!("pedal {pedal}: lowest {lowest:.0} rpm, {missed} misfires, {:.0} rpm and {mph:.1} mph after 4 s", e.rpm);
        assert!(lowest > 400.0, "pedal {pedal}: the engine fell to {lowest:.0} rpm");
        assert!(missed <= 4, "pedal {pedal}: {missed} misfires");
        assert!(e.rpm > 1500.0 && mph > 10.0, "pedal {pedal}: {:.0} rpm, {mph:.1} mph", e.rpm);
    }
}
