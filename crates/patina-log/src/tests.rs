use std::io::Cursor;
use std::time::{Duration, UNIX_EPOCH};

use mf4_rs::{DecodedValue, Mdf, ReadOptions};

use super::*;

fn layout() -> Layout {
    Layout {
        can: true,
        groups: vec![
            Group { name: "Engine".into(), signals: vec![Signal::of("Engine speed", Quantity::EngineSpeed), Signal::in_unit("Lambda", "λ")] },
            Group { name: "Speed".into(), signals: vec![Signal::of("Vehicle speed", Quantity::VehicleSpeed)] },
        ],
    }
}

/// 3 s of traffic: a standard frame, an extended frame and engine signals every 10 ms, a
/// remote frame and the vehicle speed every 100 ms.
fn drive<W: Write + Seek>(w: &mut Writer<W>, until: usize) {
    for i in 0..until {
        let t = i as f64 * 0.01;
        w.frame(t, 1, &CanFrame::new(0x180, &[i as u8, 2, 3]), Dir::Rx).unwrap();
        w.frame(t + 0.001, 1, &CanFrame::new_extended(0x18FEF100, &(i as u64).to_le_bytes()), Dir::Tx).unwrap();
        w.record(0, t + 0.002, &[800.0 + i as f64, 1.0]).unwrap();
        if i % 10 == 0 {
            let mut rtr = CanFrame::new(0x7DF, &[]);
            rtr.rtr = true;
            rtr.len = 8;
            w.frame(t + 0.003, 2, &rtr, Dir::Tx).unwrap();
            w.record(1, t + 0.004, &[i as f64 / 10.0]).unwrap();
        }
    }
}

fn start() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_800_000_000)
}

fn bytes(v: &Option<DecodedValue>) -> Vec<u8> {
    match v {
        Some(DecodedValue::ByteArray(b)) => b.clone(),
        other => panic!("not a byte array: {other:?}"),
    }
}

#[test]
fn a_finished_log_reads_back() {
    let mut w = Writer::new(Cursor::new(Vec::new()), start(), &layout()).unwrap();
    drive(&mut w, 300);
    let file = w.finish().unwrap().into_inner();
    assert_eq!(&file[0..8], b"MDF     ");

    let mdf = Mdf::from_bytes(file).unwrap();
    let groups = mdf.groups().unwrap();
    let counts: Vec<u64> = groups.iter().map(|g| g.record_count).collect();
    assert_eq!(counts, [600, 30, 300, 30]);
    assert_eq!(groups[0].name.as_deref(), Some("CAN"));
    assert_eq!(groups[2].name.as_deref(), Some("Engine"));

    // The CAN data frames: the structure's bytes after the timestamp, in record order.
    let frames = mdf.read("CAN_DataFrame", &ReadOptions::new().group(0usize)).unwrap();
    assert_eq!(frames.timestamps[..2], [0.0, 0.001]);
    let first = bytes(&frames.values[0]);
    assert_eq!(first, [1, 0x80, 1, 0, 0, 0, 3, 3, 0, 2, 3, 0, 0, 0, 0, 0, 0]);
    let ext = bytes(&frames.values[3]);
    assert_eq!(ext[1..6], [0x00, 0xF1, 0xFE, 0x18, 1], "29-bit id, IDE set");
    assert_eq!(ext[16], 1, "sent");

    let rpm = mdf.read("Engine speed", &ReadOptions::new().group(2usize)).unwrap();
    assert_eq!(rpm.unit.as_deref(), Some("rpm"));
    assert_eq!(rpm.timestamps[299], 2.99 + 0.002);
    assert_eq!(rpm.values[299], Some(DecodedValue::Float(1099.0)));
    let speed = mdf.values("Vehicle speed", None).unwrap();
    assert_eq!(speed[29], 29.0);
}

#[test]
fn a_log_cut_short_reads_to_its_last_second() {
    let mut w = Writer::new(Cursor::new(Vec::new()), start(), &layout()).unwrap();
    // 2.5 s: flushed at 1.0 s and 2.0 s (the first record at or after each), then the
    // process dies: nothing more reaches the file.
    drive(&mut w, 250);
    let file = w.out.into_inner();

    let mdf = Mdf::from_bytes(file).unwrap();
    let rpm = mdf.values("Engine speed", None).unwrap();
    // Up to the flush at 2.0 s: the engine record at 2.002 s came after it.
    assert_eq!(rpm.len(), 200);
    assert_eq!(rpm[199], 999.0);
    let frames = mdf.groups().unwrap()[0].record_count;
    assert_eq!(frames, 401, "two frames every 10 ms up to 2.0 s, and the one at 2.0 s");
}

#[test]
fn records_must_match_their_group() {
    let mut w = Writer::new(Cursor::new(Vec::new()), start(), &layout()).unwrap();
    assert!(w.record(0, 0.0, &[1.0]).is_err());
    assert!(w.record(2, 0.0, &[1.0]).is_err());
    let mut plain = Writer::new(Cursor::new(Vec::new()), start(), &Layout { can: false, groups: layout().groups }).unwrap();
    assert!(plain.frame(0.0, 1, &CanFrame::new(0x100, &[]), Dir::Rx).is_err());
    plain.record(0, 0.0, &[800.0, 1.0]).unwrap();
    let groups = Mdf::from_bytes(plain.finish().unwrap().into_inner()).unwrap().groups().unwrap();
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].record_count, 1);
}

#[test]
fn signals_read_back_with_their_quantities() {
    let dir = std::env::temp_dir().join(format!("patina-log-read-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("drive.mf4");
    let out = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
    let mut w = Writer::new(out, start(), &layout()).unwrap();
    drive(&mut w, 300);
    w.finish().unwrap();

    let series = read_signals(&path).unwrap();
    let names: Vec<&str> = series.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Engine speed", "Lambda", "Vehicle speed"], "frames are left out");
    let rpm = &series[0];
    assert_eq!((rpm.group.as_str(), rpm.unit.as_str(), rpm.quantity), ("Engine", "rpm", Some(Quantity::EngineSpeed)));
    // Times from the first sample read: the engine's at 2 ms (the frames are left out).
    assert_eq!(rpm.time[0], 0.0);
    assert!((series[2].time[0] - 0.002).abs() < 1e-12);
    assert_eq!(rpm.values[299], 1099.0);
    assert_eq!((series[1].unit.as_str(), series[1].quantity), ("λ", None));
    assert_eq!(series[2].values.len(), 30);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn groups_added_while_logging_read_back() {
    let mut w = Writer::new(Cursor::new(Vec::new()), start(), &Layout { can: true, groups: Vec::new() }).unwrap();
    for i in 0..300 {
        let t = i as f64 * 0.01;
        w.frame(t, 1, &CanFrame::new(0x180, &[i as u8]), Dir::Rx).unwrap();
        // The engine message first appears at 0.5 s, the gearbox's at 1.5 s, after a flush.
        if i == 50 {
            assert_eq!(w.add_group(&layout().groups[0]).unwrap(), 0);
        }
        if i == 150 {
            assert_eq!(w.add_group(&layout().groups[1]).unwrap(), 1);
        }
        if i >= 50 {
            w.record(0, t, &[800.0 + i as f64, 1.0]).unwrap();
        }
        if i >= 150 {
            w.record(1, t, &[i as f64]).unwrap();
        }
    }
    // Cut short after the flush at 2.0 s, as a crash would leave it.
    let cut = w.out.clone().into_inner();
    let file = w.finish().unwrap().into_inner();

    let mdf = Mdf::from_bytes(file).unwrap();
    let counts: Vec<(Option<String>, u64)> = mdf.groups().unwrap().into_iter().map(|g| (g.name, g.record_count)).collect();
    assert_eq!(counts, [(Some("CAN".into()), 300), (Some("CAN".into()), 0), (Some("Engine".into()), 250), (Some("Speed".into()), 150)]);
    assert_eq!(mdf.values("Vehicle speed", None).unwrap()[0], 150.0);

    let cut = Mdf::from_bytes(cut).unwrap();
    let counts: Vec<u64> = cut.groups().unwrap().iter().map(|g| g.record_count).collect();
    // The flush at 2.0 s came with that instant's frame, before its signals.
    assert_eq!(counts, [201, 0, 150, 50], "up to the flush at 2.0 s");
}
