//! OBD-II over J1850 VPW (SAE J1979 framing) against a scripted bus: a PCM at node 0x10 and a
//! TCM at 0x18.

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use patina_obd::{Addressing, Dtc, Error, Module, Obd};
use patina_transport::{ChannelInfo, J1850Channel, J1850Config, J1850Variant, Network, Result};

/// Two nodes that answer as GM's do.
struct Bus {
    info: ChannelInfo,
    out: VecDeque<Vec<u8>>,
    sent: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl Bus {
    fn new() -> Bus {
        Bus {
            info: ChannelInfo { adapter: "script", port: "-".into(), network: Network::J1850Vpw, settings: String::new(), firmware: None },
            out: VecDeque::new(),
            sent: Arc::default(),
        }
    }

    /// What node `n` answers to `req` (service and data), as frames' bodies.
    fn answers(n: u8, req: &[u8]) -> Vec<Vec<u8>> {
        match (n, req) {
            (0x10, [0x01, 0x00]) => vec![vec![0x41, 0x00, 0xbe, 0x3e, 0xb8, 0x10]],
            (0x18, [0x01, 0x00]) => vec![vec![0x41, 0x00, 0x80, 0x00, 0x00, 0x00]],
            (0x10, [0x01, 0x0c]) => vec![vec![0x41, 0x0c, 0x0c, 0x80]],
            (0x10, [0x01, 0x05]) => vec![vec![0x41, 0x05, 0x7d]],
            (0x18, [0x01, 0x05]) => vec![vec![0x41, 0x05, 0x50]],
            // Four stored codes: two frames of three, zero-padded.
            (0x10, [0x03]) => vec![vec![0x43, 0x01, 0x01, 0x03, 0x00, 0x04, 0x20], vec![0x43, 0x07, 0x00, 0x00, 0x00, 0x00, 0x00]],
            (0x18, [0x03]) => vec![vec![0x43, 0, 0, 0, 0, 0, 0]],
            // The VIN in five numbered frames (out of order on purpose).
            (0x10, [0x09, 0x02]) => {
                let vin = b"\0\0\0".iter().chain(b"1GCHK29U04E000001").copied().collect::<Vec<u8>>();
                let mut f: Vec<Vec<u8>> = vin.chunks(4).enumerate().map(|(i, c)| [&[0x49, 0x02, i as u8 + 1][..], c].concat()).collect();
                f.swap(1, 2);
                f
            }
            // Mode 09 items: the PCM has the VIN only (01 and 02 of 01–20).
            (0x10, [0x09, 0x00]) => vec![vec![0x49, 0x00, 0x01, 0xc0, 0x00, 0x00, 0x00]],
            (0x10 | 0x18, [0x04]) => vec![vec![0x44]],
            // Mode 22 is not this node's: a negative answer (7F, the service, the request, the code).
            (0x10, [0x22, ..]) => vec![[&[0x7f][..], req, &[0x11]].concat()],
            _ => vec![],
        }
    }
}

impl J1850Channel for Bus {
    fn info(&self) -> &ChannelInfo {
        &self.info
    }

    fn config(&self) -> J1850Config {
        J1850Config { variant: J1850Variant::Vpw, high_speed: false, listen_only: false }
    }

    fn send(&mut self, m: &[u8]) -> Result<()> {
        self.sent.lock().unwrap().push(m.to_vec());
        let (functional, target) = (m[..3] == [0x68, 0x6a, 0xf1], m[1]);
        for n in [0x10u8, 0x18] {
            if functional || (m[0] == 0x6c && target == n) {
                for body in Self::answers(n, &m[3..]) {
                    let head = if functional { [0x48, 0x6b, n] } else { [0x6c, 0xf1, n] };
                    self.out.push_back([&head[..], &body].concat());
                }
            }
        }
        Ok(())
    }

    fn recv(&mut self, _timeout: Duration) -> Result<Option<Vec<u8>>> {
        Ok(self.out.pop_front())
    }

    fn close(&mut self) -> Result<()> {
        Ok(())
    }
}

fn obd() -> Obd {
    obd_on(Bus::new())
}

fn obd_on(bus: Bus) -> Obd {
    let mut o = Obd::j1850(Box::new(bus));
    o.set_timeout(Duration::from_millis(300));
    o
}

#[test]
fn reads_pids_from_the_first_node_or_the_one_addressed() {
    let mut o = obd();
    assert_eq!(o.addressing(), Addressing::J1850);
    // Broadcast: both nodes hear it, the PCM's answer is read.
    assert_eq!(o.read_pid(0x0c).unwrap().value, 800.0);
    assert_eq!(o.read_pid(0x05).unwrap().value, 85.0);
    // The TCM, addressed physically (6C 18 F1).
    o.set_target(Module::j1850(0x18));
    assert_eq!(o.read_pid(0x05).unwrap().value, 40.0);
    assert!(matches!(o.read_pid(0x0c), Err(Error::Timeout)));
}

#[test]
fn finds_the_nodes_and_names_them() {
    let mut o = obd();
    let found = o.detect_modules().unwrap();
    assert_eq!(found, [Module::j1850(0x10).unwrap(), Module::j1850(0x18).unwrap()]);
    assert_eq!(found[0].to_string(), "J1850-10");
    assert_eq!(found[1].request_text(), "6C 18 F1");
    assert_eq!(Module::parse("j1850-18"), Module::j1850(0x18));
    assert_eq!(o.supported_pids().unwrap()[..3], [0x01, 0x03, 0x04]);
}

#[test]
fn gathers_multi_frame_answers() {
    let mut o = obd();
    let codes = o.read_dtcs(0x03).unwrap();
    assert_eq!(codes, [Dtc::from_bytes(0x01, 0x01), Dtc::from_bytes(0x03, 0x00), Dtc::from_bytes(0x04, 0x20), Dtc::from_bytes(0x07, 0x00)]);
    o.set_target(Module::j1850(0x18));
    assert!(o.read_dtcs(0x03).unwrap().is_empty());
    o.set_target(None);
    assert_eq!(o.vehicle_info().vin, "1GCHK29U04E000001");
    o.clear_dtcs().unwrap();
    assert!(matches!(o.read_did(0x1234), Err(Error::Negative { service: 0x22, code: 0x11 })));
}

#[test]
fn a_node_silent_on_a_code_read_has_none_if_it_answers_otherwise() {
    // No pending codes (mode 07): neither node answers it, as the GM P59 does not.
    let mut o = obd();
    assert!(o.read_dtcs(0x07).unwrap().is_empty());
    o.set_target(Module::j1850(0x18));
    assert!(o.read_dtcs(0x07).unwrap().is_empty());
    // A node that is not there: silent to everything, so no answer, not "no codes".
    o.set_target(Module::j1850(0x28));
    assert!(matches!(o.read_dtcs(0x07), Err(Error::Timeout)));
}

#[test]
fn vehicle_info_asks_only_for_the_items_the_node_has() {
    let bus = Bus::new();
    let sent = bus.sent.clone();
    let mut o = obd_on(bus);
    let t = std::time::Instant::now();
    let vi = o.vehicle_info();
    assert_eq!(vi.vin, "1GCHK29U04E000001");
    assert!(vi.cal_ids.is_empty() && vi.cvns.is_empty() && vi.ecu_name.is_empty());
    let asked: Vec<Vec<u8>> = sent.lock().unwrap().iter().filter(|m| m[3] == 0x09).map(|m| m[3..].to_vec()).collect();
    assert_eq!(asked, [vec![0x09, 0x00], vec![0x09, 0x02]]);
    // No waiting for the items it does not have.
    assert!(t.elapsed() < Duration::from_millis(300), "{:?}", t.elapsed());
}

#[test]
fn reads_go_out_functionally_and_a_clear_only_to_its_node() {
    let bus = Bus::new();
    let sent = bus.sent.clone();
    let mut o = obd_on(bus);
    o.set_target(Module::j1850(0x18));
    assert_eq!(o.read_pid(0x05).unwrap().value, 40.0);
    o.clear_dtcs().unwrap();
    let sent = sent.lock().unwrap();
    assert_eq!(sent[0], [0x68, 0x6a, 0xf1, 0x01, 0x05]);
    assert_eq!(sent[1], [0x6c, 0x18, 0xf1, 0x04]);
}

/// A PCM answering one request with frames at set delays, its own broadcasts among them.
struct Timed {
    info: ChannelInfo,
    script: Vec<(u64, Vec<u8>)>,
    frames: VecDeque<(Instant, Vec<u8>)>,
}

impl Timed {
    /// `script`: (ms after the request, frame).
    fn new(script: Vec<(u64, Vec<u8>)>) -> Timed {
        let info = ChannelInfo { adapter: "script", port: "-".into(), network: Network::J1850Vpw, settings: String::new(), firmware: None };
        Timed { info, script, frames: VecDeque::new() }
    }
}

impl J1850Channel for Timed {
    fn info(&self) -> &ChannelInfo {
        &self.info
    }

    fn config(&self) -> J1850Config {
        J1850Config { variant: J1850Variant::Vpw, high_speed: false, listen_only: false }
    }

    fn send(&mut self, _: &[u8]) -> Result<()> {
        let now = Instant::now();
        self.frames = self.script.iter().map(|(ms, f)| (now + Duration::from_millis(*ms), f.clone())).collect();
        Ok(())
    }

    fn recv(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>> {
        let until = Instant::now() + timeout;
        match self.frames.front() {
            Some((at, _)) if *at <= until => {
                std::thread::sleep(at.saturating_duration_since(Instant::now()));
                Ok(self.frames.pop_front().map(|f| f.1))
            }
            _ => {
                std::thread::sleep(timeout);
                Ok(None)
            }
        }
    }

    fn close(&mut self) -> Result<()> {
        Ok(())
    }
}

fn vin_frame(n: u8) -> Vec<u8> {
    let vin: Vec<u8> = [0u8; 3].iter().chain(b"1GCHK29U04E000001").copied().collect();
    [&[0x48, 0x6b, 0x10, 0x49, 0x02, n][..], &vin[usize::from(n - 1) * 4..usize::from(n) * 4]].concat()
}

#[test]
fn a_multi_frame_answer_is_gathered_past_the_timeout_while_it_keeps_coming() {
    // The VIN's frames 200 ms apart, the PCM's broadcasts between them, the last 800 ms after
    // the request: the timeout (300 ms) is for the first frame only.
    let broadcast = vec![0x88, 0x1b, 0x10, 0x50, 0x00, 0x00];
    let mut script = Vec::new();
    for n in 1..=5u8 {
        script.push((u64::from(n) * 200 - 100, broadcast.clone()));
        script.push((u64::from(n) * 200 - 200 + 10, vin_frame(n)));
    }
    script.sort_by_key(|s| s.0);
    let mut o = Obd::j1850(Box::new(Timed::new(script)));
    o.set_timeout(Duration::from_millis(300));
    let t = Instant::now();
    let vin = o.request(0x09, &[0x02]).unwrap();
    // Complete at its fifth frame (at 810 ms): no wait for the bus to go quiet.
    assert!(t.elapsed() < Duration::from_millis(900), "{:?}", t.elapsed());
    assert_eq!(vin[..2], [0x02, 5]);
    assert_eq!(&vin[5..], b"1GCHK29U04E000001");
}

#[test]
fn a_code_list_ends_at_its_padded_frame_or_when_no_more_of_it_comes() {
    let codes = |c: [u8; 6]| [&[0x48, 0x6b, 0x10, 0x43][..], &c].concat();
    // Four codes: a full frame, then one padded with 0000 — read without waiting for a gap.
    let script = vec![(20, codes([0x01, 0x01, 0x03, 0x00, 0x04, 0x20])), (60, codes([0x07, 0x00, 0, 0, 0, 0]))];
    let mut o = Obd::j1850(Box::new(Timed::new(script)));
    let t = Instant::now();
    assert_eq!(o.read_dtcs(0x03).unwrap().len(), 4);
    assert!(t.elapsed() < Duration::from_millis(120), "{:?}", t.elapsed());
    // Three codes, one full frame: it may be the last, so the read ends when the bus is quiet.
    let script = vec![(20, codes([0x01, 0x01, 0x03, 0x00, 0x04, 0x20]))];
    let mut o = Obd::j1850(Box::new(Timed::new(script)));
    assert_eq!(o.read_dtcs(0x03).unwrap().len(), 3);
    // A node that keeps the bus busy with its own frames but sends no more of the answer: the
    // read ends a second after the answer's last frame.
    let mut script = vec![(20, codes([0x01, 0x01, 0x03, 0x00, 0x04, 0x20]))];
    script.extend((1..40).map(|i| (20 + i * 50, vec![0x88, 0x1b, 0x10, 0x50, 0x00, 0x00])));
    let mut o = Obd::j1850(Box::new(Timed::new(script)));
    let t = Instant::now();
    assert_eq!(o.read_dtcs(0x03).unwrap().len(), 3);
    assert!((Duration::from_millis(900)..Duration::from_millis(1300)).contains(&t.elapsed()), "{:?}", t.elapsed());
}
