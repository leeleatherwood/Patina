//! The 2011 QX56's own engine controller (VK56VD, software 11LS2E, read from the truck) in its
//! virtual car: key on, then cranked, it starts and idles in closed loop. On an 11LS2E image in
//! a project's `images/` (skipped without it).

use patina_defs::Library;
use patina_re::{Image, rig::EcuState};
use patina_virtual::session::{Schedule, Session};

#[test]
fn the_11ls2e_starts_and_idles_in_closed_loop() {
    let lib = Library::load_default().expect("defs");
    let Some(path) = patina_re::rig::find_image(&lib, "11LS2E") else {
        eprintln!("no image of software 11LS2E in a project's images/: skipped");
        return;
    };
    let img = Image::new(std::fs::read(path).expect("the 11LS2E image"));
    let mut s = Session::open(&lib, &patina_vendor::behaviors(&[&patina_nissan::Nissan]), img, Some("nissan-qx56-2011"), &EcuState::default(), None)
        .expect("session");
    // Key on, engine stopped, then a driver's start: the ECM sees it on its start-signal input
    // (the board's `starter` switch) and takes its air flow meter into its air model.
    s.stop_cranking();
    s.run(2000.0, 2000.0, &Schedule::default()).expect("key on");
    s.start();
    let lines = s.run(30_000.0, 1000.0, &Schedule::default()).expect("start and idle");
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
}
