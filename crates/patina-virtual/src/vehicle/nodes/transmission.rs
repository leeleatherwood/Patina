//! A transmission on the bus: its gearbox, its TCU behaviour, the drivetrain behind it.

use patina_core::{CanFrame, GearReport, Sig, SignalValues};
use patina_defs::{Chassis, Library, ObdAddress};
use patina_sim::{
    Behaviors, Gearbox, GearboxSnapshot, Range, TcuBehavior, Vehicle, converter,
    vehicle::{FULL_BRAKE_MPS2, PARK_HOLD_MPS2},
};

use super::{DrivetrainState, Node};
use crate::responder::ObdResponder;
use crate::vehicle::{Drive, Frame};

/// A transmission on the bus: its gearbox shifts by its definition's calibration, its TCU
/// behaviour puts the gearbox's state on the bus and reads the others' frames. With a chassis
/// it drives the vehicle through its converter; without, its output turns at a fixed speed.
pub struct TransmissionNode {
    /// The transmission definition's id.
    pub id: String,
    name: String,
    gearbox: Gearbox,
    tcu: Box<dyn TcuBehavior>,
    vehicle: Option<Vehicle>,
    brake: f64,
    output_rpm: f64,
    engine_rpm: f64,
    load: f64,
    last: Option<GearboxSnapshot>,
    received: u64,
    sent: u64,
    /// Where it answers OBD-II, if the vehicle definition says.
    obd: Option<ObdResponder>,
}

impl TransmissionNode {
    /// Transmission `id`'s gearbox and its controller's TCU behaviour, reporting gears as
    /// `report`, in `range`, its output shaft at `output_rpm` (until a chassis drives it).
    #[cfg(test)]
    pub fn new(lib: &Library, behaviors: &Behaviors, id: &str, report: GearReport, range: Range, output_rpm: f64) -> Result<Self, String> {
        Self::with_controller(lib, behaviors, id, None, report, range, output_rpm)
    }

    /// The same with controller `tcu` (default: the transmission's own) — another TCU for the
    /// same gearbox, such as a reflashed one speaking another protocol.
    pub fn with_controller(
        lib: &Library,
        behaviors: &Behaviors,
        id: &str,
        tcu: Option<&str>,
        report: GearReport,
        range: Range,
        output_rpm: f64,
    ) -> Result<Self, String> {
        let def = lib.transmission(id).ok_or_else(|| format!("no transmission definition '{id}'"))?;
        let tcu_id = tcu.or(def.controller.as_deref()).ok_or_else(|| format!("transmission '{id}' names no controller"))?;
        let tcu_def = lib.controller(tcu_id).ok_or_else(|| format!("no controller definition '{tcu_id}'"))?;
        let tcu = behaviors.make_tcu(tcu_def, lib)?;
        let mut gearbox = Gearbox::new(def.clone(), report)?;
        gearbox.set_range(range);
        Ok(TransmissionNode {
            id: def.id.clone(),
            name: "TCU".into(),
            gearbox,
            tcu,
            vehicle: None,
            brake: 0.0,
            output_rpm,
            engine_rpm: 0.0,
            load: 0.0,
            last: None,
            received: 0,
            sent: 0,
            obd: None,
        })
    }

    /// Drive a vehicle of this chassis (from standstill).
    pub fn with_chassis(mut self, chassis: Chassis) -> Self {
        self.vehicle = Some(Vehicle::new(chassis));
        self
    }

    /// With `name` in place of `TCU`.
    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    /// Answering OBD-II at `address` (its faults as its trouble codes).
    pub fn with_obd(mut self, address: ObdAddress) -> Self {
        self.obd = Some(ObdResponder::new(address));
        self
    }

    /// Road speed, km/h (with a chassis).
    pub fn speed_kmh(&self) -> Option<f64> {
        self.vehicle.as_ref().map(|v| v.speed_mps * 3.6)
    }

    /// The gearbox's current gear.
    #[cfg(test)]
    pub fn gear(&self) -> u8 {
        self.gearbox.gear()
    }

    /// How many shifts the gearbox has started.
    #[cfg(test)]
    pub fn shifts(&self) -> usize {
        self.gearbox.shifts.len()
    }

    /// The converter (or the lock-up clutch) between the engine and the turbine: (torque on
    /// the engine, torque on the turbine), N·m. Negative when the wheels drive the engine.
    fn converter(&self, turbine_rpm: f64) -> (f64, f64) {
        if !matches!(self.gearbox.range(), Range::Drive | Range::Reverse) {
            return (0.0, 0.0);
        }
        // The definition's converter (the simulator's generic one when it gives none) [I].
        let c = &self.gearbox.def.converter;
        if self.gearbox.converter_locked() {
            let t = converter::lockup(c, self.engine_rpm, turbine_rpm, 1.0);
            return (t, t);
        }
        converter::torque(c, self.engine_rpm, turbine_rpm)
    }
}

impl Node for TransmissionNode {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn fork(&self) -> Option<Box<dyn Node>> {
        Some(Box::new(TransmissionNode {
            id: self.id.clone(),
            name: self.name.clone(),
            gearbox: self.gearbox.clone(),
            tcu: self.tcu.fork()?,
            vehicle: self.vehicle.clone(),
            brake: self.brake,
            output_rpm: self.output_rpm,
            engine_rpm: self.engine_rpm,
            load: self.load,
            last: self.last,
            received: self.received,
            sent: self.sent,
            obd: self.obd.clone(),
        }))
    }

    fn kind(&self) -> &'static str {
        "behavior"
    }

    fn publish(&self, vehicle: &mut SignalValues) {
        if let Some(v) = self.speed_kmh() {
            vehicle.insert(Sig::VehicleSpeed, v.abs());
        }
    }

    fn tick(&mut self, ms: u64, heard: &[Frame], engine_rpm: Option<f64>, out: &mut Vec<Frame>) {
        for (id, data) in heard {
            self.tcu.on_frame(ms, &CanFrame::new(u32::from(*id), data));
            self.received += 1;
        }
        let link = self.tcu.link(ms);
        self.engine_rpm = engine_rpm.unwrap_or(link.engine_rpm);
        let output = self.vehicle.as_ref().map_or(self.output_rpm, Vehicle::output_shaft_rpm);
        self.gearbox.set_output_rpm(output);
        self.gearbox.tick(ms, link.pedal_pct, link.ecm_ok);
        let snap = self.gearbox.snapshot();
        // Reverse is not driven: the turbine is held (a stalled converter).
        let turbine = if self.gearbox.range() == Range::Drive { snap.turbine_rpm } else { 0.0 };
        let (pump, turbine_nm) = self.converter(turbine);
        self.load = pump;
        let range = self.gearbox.range();
        let ratio = self.gearbox.ratio();
        if let Some(v) = &mut self.vehicle {
            let c = &v.chassis;
            let wheel = turbine_nm * ratio * c.final_drive * c.driveline_efficiency;
            v.brake_decel_mps2 = if range == Range::Park { PARK_HOLD_MPS2 } else { self.brake.clamp(0.0, 1.0) * FULL_BRAKE_MPS2 };
            v.step(wheel, 0.001);
        }
        let mut tx = Vec::new();
        self.tcu.transmit(ms, &snap, &mut tx);
        for f in tx {
            // The board's bus carries standard (11-bit) ids only; an extended id is not cut
            // down to another controller's.
            let Ok(id) = u16::try_from(f.id) else { continue };
            out.push((id, f.data[..usize::from(f.len)].to_vec()));
            self.sent += 1;
        }
        if let Some(obd) = &mut self.obd {
            let codes: Vec<String> = self.tcu.faults().iter().cloned().collect();
            obd.tick(heard, &codes, out);
        }
        self.last = Some(snap);
    }

    fn load_nm(&self) -> f64 {
        self.load
    }

    fn drive(&mut self, d: &Drive) {
        if d.range != self.gearbox.range() {
            self.gearbox.set_range(d.range);
        }
        self.brake = d.brake;
        if let Some(v) = &mut self.vehicle {
            v.grade = d.grade;
        }
    }

    fn takes_drive(&self) -> bool {
        true
    }

    fn drivetrain(&self) -> Option<DrivetrainState> {
        let drive = self.gearbox.range() == Range::Drive;
        Some(DrivetrainState {
            gear: if drive { self.gearbox.gear() } else { 0 },
            shifting: drive && self.gearbox.is_shifting(),
            locked_up: self.gearbox.converter_locked(),
            limp: self.gearbox.in_limp(),
            speed_kmh: self.speed_kmh(),
            turbine_rpm: self.gearbox.turbine_rpm(),
        })
    }

    fn status(&self) -> Vec<String> {
        let range = self.gearbox.range().letter();
        let mut first = format!("{} · {range}", self.id);
        if self.gearbox.range() == Range::Drive {
            first += &format!(" gear {}", self.gearbox.gear());
            if self.gearbox.is_shifting() {
                first += " (shifting)";
            }
            if self.gearbox.converter_locked() {
                first += " · locked up";
            }
            if self.gearbox.in_limp() {
                first += " · LIMP";
            }
        }
        if let Some(s) = &self.last {
            first += &format!(" · reports {} → {}", s.reported_engaged, s.reported_target);
        }
        let mut second = format!("turbine {:.0} rpm · converter {:.0} N·m", self.gearbox.turbine_rpm(), self.load);
        if let Some(k) = self.speed_kmh() {
            second = format!("{k:.0} km/h · {second}");
        }
        let faults: Vec<&str> = self.tcu.faults().iter().map(String::as_str).collect();
        let mut lines = vec![first, second];
        if !faults.is_empty() {
            lines.push(format!("faults: {}", faults.join(", ")));
        }
        if let Some(o) = &self.obd {
            let a = &o.address;
            lines.push(format!("OBD-II at {:03X} → {:03X} as \"{}\" · {} request(s)", a.request, a.response, a.name, o.requests));
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lib() -> Library {
        Library::load(concat!(env!("CARGO_MANIFEST_DIR"), "/../../defs")).unwrap()
    }

    #[test]
    fn the_transmission_drives_the_vehicle_through_its_converter_and_shifts() {
        let lib = lib();
        let behaviors = {
            // The Nissan TCU behaviour is a vendor crate's; a stand-in that reports nothing.
            let mut b = Behaviors::new();
            b.register_tcu("nissan-legacy-tcu", |_, _| Ok(Box::new(Quiet(std::collections::BTreeSet::new()))));
            b
        };
        let v = lib.vehicle("nissan-armada-2011").unwrap();
        let mut t = TransmissionNode::new(&lib, &behaviors, "re5r05a", GearReport::True, Range::Park, 0.0).unwrap().with_chassis(v.chassis.clone());
        let mut out = Vec::new();
        // Park: the engine at 700 rpm goes nowhere and carries no load.
        for ms in 0..1000 {
            t.tick(ms, &[], Some(700.0), &mut out);
        }
        assert_eq!((t.speed_kmh(), t.load_nm()), (Some(0.0), 0.0));
        // Drive, brake on: a stalled converter loads the idling engine (tens of N·m).
        t.drive(&Drive { range: Range::Drive, brake: 1.0, ..Drive::default() });
        t.tick(1000, &[], Some(700.0), &mut out);
        let creep = t.load_nm();
        assert!((15.0..40.0).contains(&creep), "{creep}");
        assert_eq!(t.speed_kmh(), Some(0.0));
        // Brake off, the engine at 3000 rpm: the car pulls away and the gearbox shifts up.
        t.drive(&Drive { range: Range::Drive, brake: 0.0, ..Drive::default() });
        for ms in 1001..30_000 {
            t.tick(ms, &[], Some(3000.0), &mut out);
        }
        let k = t.speed_kmh().unwrap();
        assert!(k > 40.0 && t.gear() >= 3 && t.shifts() >= 2, "{k} km/h, gear {}", t.gear());
        // Neutral: no load, and the car coasts down.
        t.drive(&Drive { range: Range::Neutral, brake: 0.0, ..Drive::default() });
        t.tick(30_000, &[], Some(3000.0), &mut out);
        assert_eq!(t.load_nm(), 0.0);
        for ms in 30_001..35_000 {
            t.tick(ms, &[], Some(700.0), &mut out);
        }
        assert!(t.speed_kmh().unwrap() < k);
    }

    struct Quiet(std::collections::BTreeSet<String>);

    impl TcuBehavior for Quiet {
        fn on_frame(&mut self, _now: u64, _frame: &CanFrame) {}
        fn link(&mut self, _now: u64) -> patina_sim::TcuLink {
            patina_sim::TcuLink { pedal_pct: 10.0, ecm_ok: true, engine_torque_nm: 0.0, engine_rpm: 0.0 }
        }
        fn transmit(&mut self, _now: u64, _s: &GearboxSnapshot, _out: &mut Vec<CanFrame>) {}
        fn faults(&self) -> &std::collections::BTreeSet<String> {
            &self.0
        }
    }
}
