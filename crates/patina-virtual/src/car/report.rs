//! The car's records: the flight recorder, the log, captures, and the inside view as CSV and
//! JSON.

use std::{
    collections::BTreeMap,
    fmt::Write as _,
    fs::File,
    io::BufWriter,
    path::{Path, PathBuf},
};

use patina_re::board::Board;

use super::runner::Runner;
use super::view::{CanStat, Power, Snapshot};

/// The flight recorder's interval, emulated ms, and how many records it keeps (five minutes).
pub(super) const RECORD_MS: f64 = 100.0;
const RECORDS: usize = 3000;

/// One line of the flight recorder: the car every `RECORD_MS` of emulated time.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Record {
    pub boot: u32,
    /// Emulated time since that boot, s.
    pub t: f64,
    pub power: &'static str,
    pub rpm: f64,
    pub plate: f64,
    pub throttle_duty: Option<f64>,
    pub pedal: f64,
    pub load_nm: f64,
    pub coolant_c: f64,
    pub range: &'static str,
    pub brake: f64,
    /// The forward gear engaged and the road speed, when a transmission is simulated.
    pub gear: Option<u8>,
    pub speed_kmh: Option<f64>,
    /// The rig's named RAM values, in [`Car::ram_names`](super::Car::ram_names)' order.
    pub ram: Vec<Option<f64>>,
}

/// A log being written: the car's values with each record, and the frames its buses carried.
pub(super) struct CarLog {
    writer: patina_log::Writer<BufWriter<File>>,
    /// Whether the controller's named RAM has a group (group 1).
    ram: bool,
    /// The log's time at the emulated 0 ms of this boot (or reset), ms.
    zero_ms: f64,
    /// The last record's emulated time, and its time in the log, ms.
    prev_ms: f64,
    last_ms: f64,
}

impl Drop for CarLog {
    /// A log ends by being dropped: write what is held in memory.
    fn drop(&mut self) {
        let _ = self.writer.flush();
    }
}

impl CarLog {
    /// The car's values as logged: fractions as %, each with what it measures where Patina
    /// models it.
    fn signals() -> Vec<patina_log::Signal> {
        use patina_core::Quantity as Q;
        use patina_log::Signal;
        vec![
            Signal::of("Engine speed", Q::EngineSpeed),
            Signal::of("Throttle plate", Q::ThrottleAngle),
            Signal::in_unit("Throttle motor duty", "%"),
            Signal::of("Pedal", Q::PedalPosition),
            Signal::of("Load torque", Q::Torque),
            Signal::of("Coolant", Q::Temperature),
            Signal::in_unit("Brake", "%"),
            Signal::in_unit("Gear", ""),
            Signal::of("Vehicle speed", Q::VehicleSpeed),
        ]
    }

    fn values(r: &Record) -> [f64; 9] {
        let nan = f64::NAN;
        [
            r.rpm,
            r.plate * 100.0,
            r.throttle_duty.map_or(nan, |d| d * 100.0),
            r.pedal * 100.0,
            r.load_nm,
            r.coolant_c,
            r.brake * 100.0,
            r.gear.map_or(nan, f64::from),
            r.speed_kmh.unwrap_or(nan),
        ]
    }
}

impl Runner {
    /// Start logging to `path`, its time 0 now.
    pub(super) fn start_log(&mut self, path: &Path) -> Result<(), String> {
        let mut groups = vec![patina_log::Group { name: "Car".into(), signals: CarLog::signals() }];
        let ram = !self.spec.rig.ram.is_empty();
        if ram {
            let signals = self.spec.rig.ram.iter().map(|r| patina_log::Signal::in_unit(&r.name, &r.unit)).collect();
            groups.push(patina_log::Group { name: format!("{} RAM", self.spec.rig.controller_name), signals });
        }
        let layout = patina_log::Layout { can: !self.buses.is_empty(), groups };
        let file = File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let writer = patina_log::Writer::new(BufWriter::new(file), std::time::SystemTime::now(), &layout).map_err(|e| format!("{}: {e}", path.display()))?;
        let now = self.sim.as_ref().map_or(0.0, |b| self.ms(b.cycle()));
        for b in &self.buses {
            b.borrow_mut().tap(true);
        }
        self.log = Some(CarLog { writer, ram, zero_ms: -now, prev_ms: now, last_ms: 0.0 });
        self.event(format!("logging to {}", path.display()));
        Ok(())
    }

    /// Write a record and the frames the buses carried since the last one to the log.
    fn log(&mut self, rec: &Record, ms: f64) -> Result<(), String> {
        let Some(log) = &mut self.log else { return Ok(()) };
        // A boot or a reset starts emulated time from 0 again: the log carries on from its
        // last record. Frames still held from before it keep the old reckoning.
        let before = log.zero_ms;
        let restarted = ms < log.prev_ms;
        if restarted {
            log.zero_ms = log.last_ms + RECORD_MS - ms;
        }
        let t = |zero: f64, ms: f64| (zero + ms).max(0.0) / 1000.0;
        for (i, b) in self.buses.iter().enumerate() {
            for (fms, id, data) in b.borrow_mut().take_tapped() {
                let fms = fms as f64;
                let zero = if restarted && fms > ms { before } else { log.zero_ms };
                let frame = patina_core::CanFrame::new(u32::from(id) & 0x7FF, &data[..data.len().min(8)]);
                log.writer.frame(t(zero, fms), i as u8 + 1, &frame, patina_log::Dir::Rx).map_err(|e| e.to_string())?;
            }
        }
        let t = |ms: f64| t(log.zero_ms, ms);
        log.writer.record(0, t(ms), &CarLog::values(rec)).map_err(|e| e.to_string())?;
        if log.ram {
            let ram: Vec<f64> = rec.ram.iter().map(|v| v.unwrap_or(f64::NAN)).collect();
            log.writer.record(1, t(ms), &ram).map_err(|e| e.to_string())?;
        }
        log.last_ms = log.zero_ms + ms;
        log.prev_ms = ms;
        Ok(())
    }

    /// A flight-recorder line, every [`RECORD_MS`] of emulated time.
    pub(super) fn record(&mut self) {
        let Some(board) = &self.sim else { return };
        let ms = self.ms(board.cycle());
        if ms < self.next_record_ms {
            return;
        }
        self.next_record_ms = ms + RECORD_MS;
        let (gear, speed_kmh) = match board {
            Board::Cpu32(r) => r.drivetrain.as_ref().map_or((None, None), |d| (Some(d.gear), Some(d.speed_kmh()))),
            Board::Sh(_) => self.buses.iter().find_map(|b| b.borrow().drivetrain()).map_or((None, None), |d| (Some(d.gear), d.speed_kmh)),
        };
        let engine = board.engine();
        let c = self.view.controls;
        let rec = Record {
            boot: self.view.boots,
            t: ms / 1000.0,
            power: power_word(&self.view.power),
            rpm: engine.map_or(0.0, |e| e.rpm),
            plate: engine.map_or(0.0, |e| e.plate),
            throttle_duty: match board {
                Board::Sh(s) => s.engine.as_ref().and_then(|e| e.spec.throttle_motor.map(|m| m.duty(&s.chip.borrow()))),
                Board::Cpu32(_) => None,
            },
            pedal: c.pedal,
            load_nm: c.load_nm,
            coolant_c: c.coolant_c,
            range: self.view.drive.range.letter(),
            brake: self.view.drive.brake,
            gear,
            speed_kmh,
            ram: self.spec.rig.ram.iter().map(|x| x.read(|a| board.peek(a))).collect(),
        };
        if let Err(e) = self.log(&rec, ms) {
            self.log = None;
            for b in &self.buses {
                b.borrow_mut().tap(false);
            }
            self.event(format!("log stopped: {e}"));
        }
        if let Ok(mut r) = self.recorder.lock() {
            r.push_back(rec);
            while r.len() > RECORDS {
                r.pop_front();
            }
        }
    }

    /// Write the controller's state, registers, the inside view and the recorder to `dir`.
    pub(super) fn capture(&mut self, dir: &Path, note: &str) -> Result<Vec<PathBuf>, String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let mut files = Vec::new();
        let mut write = |name: &str, bytes: &[u8]| -> Result<(), String> {
            let p = dir.join(name);
            std::fs::write(&p, bytes).map_err(|e| format!("{}: {e}", p.display()))?;
            files.push(p);
            Ok(())
        };
        // What the controller would keep: loadable as a car's state folder.
        let state = self.sim.as_ref().map_or_else(|| self.kept.clone(), Board::state);
        if let Some(e) = &state.eeprom {
            write(patina_re::rig::STATE_EEPROM, e)?;
        }
        if let Some(r) = &state.ram {
            write(patina_re::rig::STATE_RAM, r)?;
        }
        let mut regs = String::new();
        match &self.sim {
            Some(Board::Sh(s)) => {
                let m = &s.machine;
                for (i, r) in m.r.iter().enumerate() {
                    let _ = writeln!(regs, "r{i:<3} {r:08x}");
                }
                for (n, v) in [("pc", m.pc), ("pr", m.pr), ("sr", m.sr), ("gbr", m.gbr), ("vbr", m.vbr), ("mach", m.mach), ("macl", m.macl)] {
                    let _ = writeln!(regs, "{n:<4} {v:08x}");
                }
                let _ = writeln!(regs, "cycle {}", m.cycle);
            }
            Some(Board::Cpu32(r)) => {
                let m = &r.machine;
                for (i, v) in m.d.iter().enumerate() {
                    let _ = writeln!(regs, "d{i}  {v:08x}");
                }
                for (i, v) in m.a.iter().enumerate() {
                    let _ = writeln!(regs, "a{i}  {v:08x}");
                }
                let _ = writeln!(regs, "pc  {:08x}\nsr  {:04x}\nvbr {:08x}\ncycle {}", m.pc, m.sr, m.vbr, m.cycle);
            }
            None => regs.push_str("no board running\n"),
        }
        write("registers.txt", regs.as_bytes())?;
        let snap = serde_json::to_string_pretty(&snapshot_json(&self.view, true)).map_err(|e| e.to_string())?;
        write("snapshot.json", snap.as_bytes())?;
        let names: Vec<(String, String)> = self.spec.rig.ram.iter().map(|r| (r.name.clone(), r.unit.clone())).collect();
        let records: Vec<Record> = self.recorder.lock().map(|r| r.iter().cloned().collect()).unwrap_or_default();
        write("recording.csv", recording_csv(&names, &records).as_bytes())?;
        let r = &self.spec.rig;
        let mut sum = String::new();
        let _ = writeln!(sum, "Patina virtual car capture");
        let _ = writeln!(sum, "note: {note}");
        let _ = writeln!(
            sum,
            "controller: {} ({}), software {}, cpu {}",
            r.controller_name,
            r.controller,
            r.software.as_deref().unwrap_or("not identified"),
            r.cpu
        );
        let _ = writeln!(sum, "engine: {}; vehicle: {}", r.engine_id.as_deref().unwrap_or("none"), self.view.vehicle.as_deref().unwrap_or("none"));
        let _ = writeln!(sum, "image: {} bytes", self.spec.image.len());
        let _ = writeln!(sum, "boot {}, {:.1} s emulated since it, power {}", self.view.boots, self.view.ms / 1000.0, power_word(&self.view.power));
        let _ = writeln!(sum, "state from: {}", self.spec.state_dir.as_ref().map_or("memory only".into(), |d| d.display().to_string()));
        let _ = writeln!(sum, "eeprom.bin and ram.bin are the state this controller keeps; start a car with this folder as its state to continue from here.");
        if self.spec.rig.board32.is_some() {
            let _ = writeln!(sum, "(a CPU32 board keeps only its kept RAM: ram.bin is that, not all of RAM)");
        }
        let _ = writeln!(sum, "recent events:");
        for e in &self.view.events {
            let _ = writeln!(sum, "  {e}");
        }
        write("capture.txt", sum.as_bytes())?;
        self.event(format!("captured to {} ({note})", dir.display()));
        Ok(files)
    }
}

fn power_word(p: &Power) -> &'static str {
    match p {
        Power::On => "on",
        Power::AfterRun => "after-run",
        Power::Off => "off",
        Power::Stopped(_) => "stopped",
    }
}

/// The flight recorder as CSV, with the RAM columns named.
pub fn recording_csv(ram: &[(String, String)], records: &[Record]) -> String {
    let mut s = String::from("boot,t_s,power,rpm,plate,throttle_duty,pedal,load_nm,coolant_c,range,brake,gear,speed_kmh");
    for (n, u) in ram {
        let _ = write!(s, ",{}", if u.is_empty() { n.clone() } else { format!("{n} ({u})") }.replace(',', ";"));
    }
    s.push('\n');
    let opt = |v: Option<f64>| v.map_or(String::new(), |x| format!("{x:.4}"));
    for r in records {
        let _ = write!(
            s,
            "{},{:.2},{},{:.1},{:.4},{},{:.3},{:.1},{:.1},{},{:.2},{},{}",
            r.boot,
            r.t,
            r.power,
            r.rpm,
            r.plate,
            opt(r.throttle_duty),
            r.pedal,
            r.load_nm,
            r.coolant_c,
            r.range,
            r.brake,
            r.gear.map_or(String::new(), |g| g.to_string()),
            opt(r.speed_kmh)
        );
        for v in &r.ram {
            let _ = write!(s, ",{}", opt(*v));
        }
        s.push('\n');
    }
    s
}

/// The inside view as JSON. `detail` adds the pins, CAN traffic, cylinders and buses.
pub fn snapshot_json(s: &Snapshot, detail: bool) -> serde_json::Value {
    use serde_json::json;
    let power = match &s.power {
        Power::Stopped(e) => format!("stopped: {e}"),
        p => power_word(p).to_string(),
    };
    let ram: Vec<_> = s.ram.iter().map(|r| json!({ "name": r.name, "value": r.value, "unit": r.unit })).collect();
    let gearbox = s.gearbox.as_ref().map(|g| {
        json!({
            "transmission": g.transmission, "lever": g.lever, "levers": g.levers, "gear": g.gear, "shifting": g.shifting,
            "solenoids": g.solenoids.iter().map(|x| json!({ "name": x.name, "on": x.on })).collect::<Vec<_>>(),
            "converter_duty": g.converter_duty, "lockup_nm": g.lockup_nm, "speed_kmh": g.speed_kmh,
            "output_rpm": g.output_rpm, "turbine_rpm": g.turbine_rpm, "brake": g.brake,
            "shifts": g.shifts.iter().map(|x| json!({ "t_s": x.t_s, "from": x.from, "to": x.to })).collect::<Vec<_>>(),
        })
    });
    let transmissions: Vec<_> = s
        .buses
        .iter()
        .flat_map(|b| b.nodes.iter().filter_map(move |n| n.drivetrain.map(|d| (b, n, d))))
        .map(|(b, n, d)| json!({ "bus": b.name, "node": n.name, "gear": d.gear, "shifting": d.shifting, "locked_up": d.locked_up, "limp": d.limp, "speed_kmh": d.speed_kmh, "turbine_rpm": d.turbine_rpm, "status": n.status }))
        .collect();
    let mut v = json!({
        "power": power,
        "boots": s.boots,
        "emulated_s": s.ms / 1000.0,
        "real_time_speed": s.speed,
        "capacity": s.capacity,
        "lag_ms": s.lag_ms,
        "rpm": s.rpm,
        "plate": s.plate,
        "throttle_duty": s.throttle_duty,
        "cranking": s.cranking,
        "combustions": s.combustions,
        "misfires": s.misfires,
        "controls": serde_json::to_value(s.controls).unwrap_or_default(),
        "drive": { "range": s.drive.range.letter(), "brake": s.drive.brake, "grade": s.drive.grade },
        "gearbox": gearbox,
        "transmissions": transmissions,
        "vehicle": s.vehicle,
        "ram": ram,
        "events": s.events,
    });
    if detail {
        v["cylinders"] = json!(s.cylinders.iter().enumerate().map(|(i, c)| json!({ "cylinder": i + 1, "injection_ms": c.injection_ms, "advance_deg": c.advance_deg, "dwell_ms": c.dwell_ms, "lambda": c.lambda })).collect::<Vec<_>>());
        v["pins"] = json!(
            s.pins
                .iter()
                .map(|(n, p)| json!({ "pin": n, "high": p.high, "changes": p.changes, "last_high_ms": p.last_high_ms, "last_low_ms": p.last_low_ms }))
                .collect::<Vec<_>>()
        );
        let can = |m: &BTreeMap<(usize, u16), CanStat>| {
            m.iter().map(|((k, id), c)| json!({ "controller": k, "id": format!("{id:03X}"), "count": c.count, "period_ms": c.period_ms, "last": patina_core::hex::spaced(&c.last) })).collect::<Vec<_>>()
        };
        v["can_sent"] = json!(can(&s.can_sent));
        v["can_received"] = json!(can(&s.can_received));
        v["buses"] = json!(s.buses.iter().map(|b| json!({
            "name": b.name, "controller": b.controller, "firmware": b.firmware, "wire": b.wire,
            "nodes": b.nodes.iter().map(|n| json!({ "name": n.name, "kind": n.kind, "sent": n.sent, "heard": n.heard, "connected": n.connected, "status": n.status })).collect::<Vec<_>>(),
            "traffic": b.traffic.iter().map(|(id, t)| json!({ "id": format!("{id:03X}"), "from": t.from, "count": t.count, "period_ms": t.period_ms })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>());
        if s.j1850_sent + s.j1850_received > 0 {
            v["j1850"] = json!({ "sent": s.j1850_sent, "received": s.j1850_received, "last": patina_core::hex::spaced(&s.j1850_last) });
        }
    }
    v
}
