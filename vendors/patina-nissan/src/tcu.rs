//! A TCU speaking the legacy Nissan powertrain protocol, as a simulated controller.
//!
//! Shift decisions belong to the generic gearbox; this handles the protocol: gear codes in
//! 0x174 (through the profile's gear coding), speeds in 0x176, shift type and torque request
//! in 0x177, ATF temperature and identification pages in 0x560, monitors on the ECM's frames,
//! and the 0x160 pedal integrity check.

use std::collections::BTreeSet;

use patina_core::{CanFrame, GearCoding, MessageSpec, Millis, Sig, SignalValues};
use patina_defs::{ControllerDef, Library, MonitorAction};
use patina_sim::{GearboxSnapshot, Monitors, TcuBehavior, TcuLink};

use crate::codes::{IDENT_FIRST_PAGE, IDENT_LAST_PAGE, PedalPair, SHIFT_NONE, ident_byte, message, msg, shift_type_code};

#[derive(Clone)]
pub struct LegacyTcu {
    coding: GearCoding,
    monitors: Monitors,
    tx_gear: MessageSpec,
    tx_speeds: MessageSpec,
    tx_shift: MessageSpec,
    tx_status: MessageSpec,
    rx_torque: MessageSpec,
    rx_pedal: MessageSpec,
    rx_engine: MessageSpec,
    pedal_pair: PedalPair,
    pedal_fault: Option<String>,
    cal_id: [u8; 6],
    cvn: u16,
    atf_temp_c: f64,
    ecm_ok: bool,
    pedal_seen: f64,
    torque_seen: f64,
    rpm_seen: f64,
    counter: u8,
    ident_page: u8,
    faults: BTreeSet<String>,
}

impl LegacyTcu {
    pub fn make(def: &ControllerDef, lib: &Library) -> Result<Box<dyn TcuBehavior>, String> {
        Ok(Box::new(Self::new(def, lib)?))
    }

    pub fn new(def: &ControllerDef, lib: &Library) -> Result<Self, String> {
        let set_id = def.message_set.as_deref().ok_or("no message_set")?;
        let set = lib.message_set(set_id).ok_or_else(|| format!("message set {set_id} not loaded"))?;
        let coding = def.gear_coding().cloned().ok_or("profile.gear_codes is required for nissan-legacy-tcu")?;
        let cal = def.identity.calibration_id.as_deref().unwrap_or("UNKNWN");
        let cal_id: [u8; 6] =
            cal.as_bytes().try_into().ok().filter(|_| cal.is_ascii()).ok_or_else(|| format!("calibration_id '{cal}' must be 6 ASCII characters"))?;
        let cvn = def.identity.cvn.unwrap_or(0);
        let cvn = u16::try_from(cvn).map_err(|_| format!("cvn {cvn:#X} does not fit 16 bits"))?;
        let param_str = |k: &str| def.params.get(k).and_then(|v| v.as_str()).map(String::from);
        let atf_temp_c = match def.params.get("atf_temp_c") {
            Some(v) => v.as_float().or_else(|| v.as_integer().map(|i| i as f64)).ok_or("params.atf_temp_c must be a number")?,
            None => 70.0,
        };
        let rx_pedal = message(set, msg::ECM_PEDAL)?;
        Ok(Self {
            coding,
            monitors: Monitors::new(&def.profile.monitors, set)?,
            tx_gear: message(set, msg::TCU_GEAR)?,
            tx_speeds: message(set, msg::TCU_SPEEDS)?,
            tx_shift: message(set, msg::TCU_SHIFT)?,
            tx_status: message(set, msg::TCU_STATUS)?,
            rx_torque: message(set, msg::ECM_TORQUE)?,
            pedal_pair: PedalPair::from_message(&rx_pedal)?,
            rx_pedal,
            rx_engine: message(set, msg::ECM_ENGINE)?,
            pedal_fault: param_str("pedal_integrity_fault"),
            cal_id,
            cvn,
            atf_temp_c,
            ecm_ok: true,
            pedal_seen: 0.0,
            torque_seen: 0.0,
            rpm_seen: 0.0,
            counter: 0,
            ident_page: IDENT_FIRST_PAGE,
            faults: BTreeSet::new(),
        })
    }

    fn due(m: &MessageSpec, now: Millis) -> bool {
        m.period_ms > 0 && now % m.period_ms == 0
    }
}

impl TcuBehavior for LegacyTcu {
    fn on_frame(&mut self, now: Millis, frame: &CanFrame) {
        self.monitors.on_frame(now, frame);
        if self.rx_torque.matches(frame) {
            let d = self.rx_torque.decode(frame);
            if let Some(t) = d.values.get(&Sig::EngineTorqueActual) {
                self.torque_seen = *t;
            }
            if let Some(p) = d.values.get(&Sig::PedalPosition) {
                self.pedal_seen = *p;
            }
        } else if self.rx_engine.matches(frame) {
            if let Some(r) = self.rx_engine.decode(frame).values.get(&Sig::EngineSpeed) {
                self.rpm_seen = *r;
            }
        } else if self.rx_pedal.matches(frame) {
            let d = self.rx_pedal.decode(frame);
            if let (Some(p), Some(c)) = (d.values.get(&Sig::PedalPosition), d.values.get(&Sig::PedalPositionComplement)) {
                if !self.pedal_pair.ok(*p, *c) {
                    if let Some(f) = &self.pedal_fault {
                        self.faults.insert(f.clone());
                    }
                }
            }
        }
    }

    fn link(&mut self, now: Millis) -> TcuLink {
        for m in self.monitors.tripped(now) {
            self.faults.insert(m.dtc.clone());
            if m.action == MonitorAction::Limp {
                self.ecm_ok = false;
            }
        }
        TcuLink { ecm_ok: self.ecm_ok, pedal_pct: self.pedal_seen, engine_torque_nm: self.torque_seen, engine_rpm: self.rpm_seen }
    }

    fn transmit(&mut self, now: Millis, s: &GearboxSnapshot, tx: &mut Vec<CanFrame>) {
        let target = self.coding.encode(s.reported_target);
        let engaged = self.coding.encode(s.reported_engaged);
        let mut v = SignalValues::new();
        v.insert(Sig::GearTargetCode, f64::from(target));
        v.insert(Sig::GearEngagedCode, f64::from(engaged));
        v.insert(Sig::OutputShaftSpeed, s.output_rpm);
        v.insert(Sig::TurbineSpeed, s.turbine_rpm);
        let shift_code = if target != engaged { shift_type_code(engaged, target) } else { SHIFT_NONE };
        v.insert(Sig::ShiftTypeCode, f64::from(shift_code));
        v.insert(Sig::TorqueReductionRequest, s.torque_request);

        let mut sent_counted = false;
        for m in [&self.tx_gear, &self.tx_speeds, &self.tx_shift] {
            if Self::due(m, now) {
                tx.push(m.encode(&v, self.counter));
                sent_counted |= m.counter.is_some();
            }
        }
        if sent_counted {
            self.counter = (self.counter + 1) & 0x0F;
        }

        if Self::due(&self.tx_status, now) {
            v.insert(Sig::AtfTemperature, self.atf_temp_c);
            v.insert(Sig::IdentPage, f64::from(self.ident_page));
            v.insert(Sig::IdentData, f64::from(ident_byte(&self.cal_id, self.cvn, self.ident_page)));
            tx.push(self.tx_status.encode(&v, 0));
            self.ident_page = if self.ident_page >= IDENT_LAST_PAGE { IDENT_FIRST_PAGE } else { self.ident_page + 1 };
        }
    }

    fn faults(&self) -> &BTreeSet<String> {
        &self.faults
    }
    fn fork(&self) -> Option<Box<dyn TcuBehavior>> {
        Some(Box::new(self.clone()))
    }
}
