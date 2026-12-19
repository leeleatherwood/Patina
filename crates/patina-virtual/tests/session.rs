//! Sessions on a real image: a checkpoint runs on exactly as the original does. On a 9GC4B
//! image in a project's `images/` (skipped without it).

use patina_defs::Library;
use patina_re::{Image, rig::EcuState};
use patina_sim::Range;
use patina_virtual::session::{Schedule, Session};

fn image() -> Option<Image> {
    match patina_re::rig::find_image(&Library::load_default().unwrap(), "9GC4B") {
        Some(p) => Some(Image::new(std::fs::read(p).expect("the 9GC4B image"))),
        None => {
            eprintln!("no image of software 9GC4B in a project's images/: skipped");
            None
        }
    }
}

#[test]
fn a_checkpoint_of_a_drive_runs_on_as_the_drive_itself() {
    let Some(img) = image() else { return };
    let lib = Library::load_default().expect("defs");
    let mut s = Session::open(&lib, &patina_vendor::behaviors(&[&patina_nissan::Nissan]), img, Some("nissan-armada-2011"), &EcuState::default(), None)
        .expect("session");
    s.probes.records = true;
    s.probes.watch = vec![(0xffff_111e, 2)];
    s.run(4000.0, 4000.0, &Schedule::default()).expect("boot and idle");
    let mut copy = s.fork().expect("fork");
    let then = Schedule { range: vec![(0.0, Range::Drive)], pedal: vec![(500.0, 0.2)], ..Schedule::default() };
    let a = s.run(3000.0, 1000.0, &then).expect("original");
    let b = copy.run(3000.0, 1000.0, &then).expect("copy");
    let key = |l: &patina_virtual::session::Line| (l.ms, l.rpm.to_bits(), l.plate.to_bits(), l.watch[0].value, l.records.len(), l.nodes.clone());
    assert_eq!(a.iter().map(key).collect::<Vec<_>>(), b.iter().map(key).collect::<Vec<_>>());
    assert!(a.last().expect("lines").rpm > 500.0, "the engine runs");
    // The two answer OBD alike too.
    assert_eq!(s.codes(0x03).expect("codes"), copy.codes(0x03).expect("codes"));
}
