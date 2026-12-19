//! Exercise the OBD client against a synthetic ECU on the in-memory loopback bus: no real ROM,
//! just the protocol. A fake ECU thread answers requests, including a multi-frame response so
//! the ISO-TP reassembly and flow control are covered.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use patina_core::CanFrame;
use patina_obd::Obd;
use patina_transport::{CanChannel, CanConfig, loopback::LoopbackBus};

const REQ: u32 = 0x7df;
const RESP: u32 = 0x7e8;
const FC: u32 = 0x7e0;
const PAD: u8 = 0x55;

/// Send `payload` from the fake ECU as ISO-TP (single or multi-frame, honouring flow control).
fn respond(ch: &mut dyn CanChannel, payload: &[u8]) {
    if payload.len() <= 7 {
        let mut d = vec![payload.len() as u8];
        d.extend_from_slice(payload);
        d.resize(8, PAD);
        ch.send(&CanFrame::new(RESP, &d)).unwrap();
        return;
    }
    // First frame: total length + first six bytes.
    let total = payload.len();
    let mut ff = vec![0x10 | ((total >> 8) as u8 & 0x0f), total as u8];
    ff.extend_from_slice(&payload[..6]);
    ch.send(&CanFrame::new(RESP, &ff)).unwrap();
    // Wait for the tester's flow-control frame on FC.
    let deadline = std::time::Instant::now() + Duration::from_millis(500);
    loop {
        if let Ok(Some(r)) = ch.recv(Duration::from_millis(50))
            && r.frame.id == FC
            && r.frame.payload().first() == Some(&0x30)
        {
            break;
        }
        if std::time::Instant::now() >= deadline {
            panic!("fake ECU never got flow control");
        }
    }
    // Consecutive frames: seq 1..=15 wrapping, seven bytes each.
    let mut seq = 1u8;
    let mut off = 6;
    while off < total {
        let mut cf = vec![0x20 | (seq & 0x0f)];
        let end = (off + 7).min(total);
        cf.extend_from_slice(&payload[off..end]);
        cf.resize(8, PAD);
        ch.send(&CanFrame::new(RESP, &cf)).unwrap();
        off = end;
        seq = seq.wrapping_add(1);
    }
}

/// Spawn a fake ECU that answers a fixed script of requests. Returns the stop flag and join
/// handle.
fn spawn_ecu(bus: &LoopbackBus) -> (Arc<AtomicBool>, thread::JoinHandle<()>) {
    let mut ch = bus.channel(CanConfig::normal(500_000));
    let running = Arc::new(AtomicBool::new(true));
    let flag = running.clone();
    let handle = thread::spawn(move || {
        // Two stored codes the clear service can wipe.
        let mut dtcs: Vec<(u8, u8)> = vec![(0x06, 0x03), (0x06, 0x05)];
        // Current diagnostic session; the enhanced DIDs need the Nissan one.
        let mut session = 0u8;
        while flag.load(Ordering::Relaxed) {
            let Ok(Some(r)) = ch.recv(Duration::from_millis(20)) else { continue };
            if r.frame.id != REQ {
                continue;
            }
            let d = r.frame.payload();
            let service = d.get(1).copied().unwrap_or(0);
            let pid = d.get(2).copied().unwrap_or(0);
            // DTC services carry no PID.
            match service {
                0x10 => {
                    session = pid;
                    respond(&mut ch, &[0x50, pid]);
                    continue;
                }
                0x22 => {
                    let (hi, lo) = (pid, d.get(3).copied().unwrap_or(0));
                    if session == 0xc0 {
                        respond(&mut ch, &[0x62, hi, lo, 0x8a]);
                    } else {
                        respond(&mut ch, &[0x7f, 0x22, 0x80]);
                    }
                    continue;
                }
                0x03 | 0x07 | 0x0a => {
                    let mut p = vec![service + 0x40, dtcs.len() as u8];
                    for (hi, lo) in &dtcs {
                        p.push(*hi);
                        p.push(*lo);
                    }
                    respond(&mut ch, &p);
                    continue;
                }
                0x04 => {
                    dtcs.clear();
                    respond(&mut ch, &[0x44]);
                    continue;
                }
                _ => {}
            }
            match (service, pid) {
                // Mode 01, engine speed: 0x41 0x0C 0x12 0xF2 = 1212.5 rpm.
                (0x01, 0x0c) => respond(&mut ch, &[0x41, 0x0c, 0x12, 0xf2]),
                // Mode 01 support bitmap (PID 0x00): PIDs 0x01, 0x0C supported, no next map.
                (0x01, 0x00) => respond(&mut ch, &[0x41, 0x00, 0x80, 0x10, 0x00, 0x00]),
                // Mode 01 refused PID (negative response).
                (0x01, 0x99) => respond(&mut ch, &[0x7f, 0x01, 0x31]),
                // Mode 02 freeze frame: PID 0C supported, triggered by P0605, rpm frozen at 575.
                (0x02, 0x00) => respond(&mut ch, &[0x42, 0x00, 0x00, 0x00, 0x10, 0x00, 0x00]),
                (0x02, 0x02) => respond(&mut ch, &[0x42, 0x02, 0x00, 0x06, 0x05]),
                (0x02, 0x0c) => respond(&mut ch, &[0x42, 0x0c, 0x00, 0x08, 0xfc]),
                // Mode 09, VIN: a 17-char string, forcing a multi-frame response.
                (0x09, 0x02) => {
                    let mut p = vec![0x49, 0x02, 0x01];
                    p.extend_from_slice(b"1N6AA06A08N000001");
                    respond(&mut ch, &p);
                }
                // Mode 09, CAL ID: one 16-byte block, space-padded.
                (0x09, 0x04) => {
                    let mut p = vec![0x49, 0x04, 0x01];
                    let mut id = b"19GC4B".to_vec();
                    id.resize(16, 0);
                    p.extend_from_slice(&id);
                    respond(&mut ch, &p);
                }
                // Mode 09, ECU name.
                (0x09, 0x0a) => {
                    let mut p = vec![0x49, 0x0a, 0x01];
                    p.extend_from_slice(b"ECM\0-EngineControl\0\0");
                    respond(&mut ch, &p);
                }
                _ => {}
            }
        }
    });
    (running, handle)
}

fn client(bus: &LoopbackBus) -> Obd {
    Obd::new(Box::new(bus.channel(CanConfig::normal(500_000))))
}

#[test]
fn reads_and_decodes_a_single_frame_pid() {
    let bus = LoopbackBus::new();
    let (flag, ecu) = spawn_ecu(&bus);
    let mut obd = client(&bus);

    let r = obd.read_pid(0x0c).expect("rpm");
    assert_eq!(r.name, "Engine speed");
    assert_eq!(r.unit, "rpm");
    assert!((r.value - 1212.5).abs() < 0.01, "got {}", r.value);

    flag.store(false, Ordering::Relaxed);
    ecu.join().unwrap();
}

#[test]
fn lists_supported_pids_from_the_bitmap() {
    let bus = LoopbackBus::new();
    let (flag, ecu) = spawn_ecu(&bus);
    let mut obd = client(&bus);

    let pids = obd.supported_pids().expect("supported");
    assert_eq!(pids, vec![0x01, 0x0c]);

    flag.store(false, Ordering::Relaxed);
    ecu.join().unwrap();
}

#[test]
fn surfaces_a_negative_response() {
    let bus = LoopbackBus::new();
    let (flag, ecu) = spawn_ecu(&bus);
    let mut obd = client(&bus);

    match obd.read_pid(0x99) {
        Err(patina_obd::Error::Negative { service: 0x01, code: 0x31 }) => {}
        other => panic!("expected a negative response, got {other:?}"),
    }

    flag.store(false, Ordering::Relaxed);
    ecu.join().unwrap();
}

#[test]
fn reassembles_a_multi_frame_response_with_flow_control() {
    let bus = LoopbackBus::new();
    let (flag, ecu) = spawn_ecu(&bus);
    let mut obd = client(&bus);

    let payload = obd.request(0x09, &[0x02]).expect("vin");
    // payload is after the 0x49 echo: [0x02, 0x01, <17 bytes>].
    assert_eq!(payload[0], 0x02);
    assert_eq!(&payload[2..], b"1N6AA06A08N000001");

    flag.store(false, Ordering::Relaxed);
    ecu.join().unwrap();
}

#[test]
fn reads_mode_09_vehicle_info() {
    let bus = LoopbackBus::new();
    let (flag, ecu) = spawn_ecu(&bus);
    let mut obd = client(&bus);

    let vi = obd.vehicle_info();
    assert_eq!(vi.vin, "1N6AA06A08N000001");
    assert_eq!(vi.cal_ids, vec!["19GC4B".to_string()]);
    assert_eq!(vi.ecu_name, "ECM-EngineControl");

    flag.store(false, Ordering::Relaxed);
    ecu.join().unwrap();
}

#[test]
fn the_vin_is_asked_for_only_when_wanted() {
    let bus = LoopbackBus::new();
    let (flag, ecu) = spawn_ecu(&bus);
    let mut tap = bus.channel(CanConfig::normal(500_000));
    let mut obd = client(&bus);

    let vi = obd.identity(false);
    assert_eq!(vi.vin, "");
    assert_eq!(vi.cal_ids, vec!["19GC4B".to_string()]);
    flag.store(false, Ordering::Relaxed);
    ecu.join().unwrap();
    let mut asked = Vec::new();
    while let Ok(Some(r)) = tap.recv(Duration::from_millis(5)) {
        if r.frame.id == REQ {
            asked.push(r.frame.payload()[2]);
        }
    }
    assert!(asked.contains(&0x04) && !asked.contains(&0x02), "{asked:02X?}");
}

#[test]
fn a_module_without_mode_09_is_asked_once() {
    let bus = LoopbackBus::new();
    let mut ch = bus.channel(CanConfig::normal(500_000));
    let mut obd = client(&bus);
    let module = thread::spawn(move || {
        let mut asked = 0;
        while let Ok(Some(r)) = ch.recv(Duration::from_millis(300)) {
            if r.frame.id == REQ {
                asked += 1;
                respond(&mut ch, &[0x7f, 0x09, 0x11]);
            }
        }
        asked
    });
    let vi = obd.identity(true);
    assert!(vi.vin.is_empty() && vi.cal_ids.is_empty() && vi.ecu_name.is_empty());
    assert_eq!(module.join().unwrap(), 1);
}

#[test]
fn reads_and_clears_trouble_codes() {
    let bus = LoopbackBus::new();
    let (flag, ecu) = spawn_ecu(&bus);
    let mut obd = client(&bus);

    let codes: Vec<String> = obd.read_dtcs(patina_obd::SVC_STORED_DTCS).unwrap().into_iter().map(|d| d.code).collect();
    assert_eq!(codes, vec!["P0603", "P0605"]);

    obd.clear_dtcs().unwrap();
    assert!(obd.read_dtcs(patina_obd::SVC_STORED_DTCS).unwrap().is_empty());

    flag.store(false, Ordering::Relaxed);
    ecu.join().unwrap();
}

#[test]
fn reads_the_freeze_frame() {
    let bus = LoopbackBus::new();
    let (flag, ecu) = spawn_ecu(&bus);
    let mut obd = client(&bus);

    let ff = obd.freeze_frame(0).unwrap();
    assert_eq!(ff.dtc.map(|d| d.code), Some("P0605".to_string()));
    let rpm = ff.readings.iter().find(|r| r.pid == 0x0c).unwrap();
    assert!((rpm.value - 575.0).abs() < 0.01, "frozen rpm {}", rpm.value);

    flag.store(false, Ordering::Relaxed);
    ecu.join().unwrap();
}

#[test]
fn enhanced_dids_need_the_nissan_session() {
    let bus = LoopbackBus::new();
    let (flag, ecu) = spawn_ecu(&bus);
    let mut obd = client(&bus);

    // Without the session, the enhanced read is refused.
    assert!(matches!(obd.read_did(0x1101), Err(patina_obd::Error::Negative { .. })));
    // Open the Nissan enhanced session (a plain session switch, no security), then it works.
    obd.enter_session(0xc0).unwrap();
    assert_eq!(obd.read_did(0x1101).unwrap(), vec![0x8a]);

    flag.store(false, Ordering::Relaxed);
    ecu.join().unwrap();
}

/// The tail of an earlier multi-frame answer (a module answering a broadcast, late) waiting on
/// the wire is not taken for the start of the next answer.
#[test]
fn a_stray_consecutive_frame_before_an_answer_is_ignored() {
    let bus = LoopbackBus::new();
    let mut ecu = bus.channel(CanConfig::normal(500_000));
    let mut tester = bus.channel(CanConfig::normal(500_000));
    ecu.send(&CanFrame::new(RESP, &[0x22, 1, 2, 3, 4, 5, 6, 7])).unwrap();
    ecu.send(&CanFrame::new(RESP, &[0x30, 0, 0, PAD, PAD, PAD, PAD, PAD])).unwrap();
    ecu.send(&CanFrame::new(RESP, &[0x03, 0x41, 0x0d, 0x30, PAD, PAD, PAD, PAD])).unwrap();
    let answer = patina_obd::isotp::recv(&mut tester, RESP, FC, Duration::from_millis(500)).expect("the answer after the stray frames");
    assert_eq!(answer, [0x41, 0x0d, 0x30]);
}
