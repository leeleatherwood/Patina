//! The legacy Nissan ECM (VQ40DE / VK56DE generation) as a simulated controller.
//!
//! Behaviour modelled from the AllDogs VQ40DE ROM decode; every parameter comes from the
//! controller definition's profile:
//! - sends its messages at their defined periods, with a rolling counter;
//! - communication monitors set DTCs (U1001 / U0101 in the Armada definition);
//! - reads gear codes through the profile's gear coding (8 and up → 1st on this ECM);
//! - applies the TCU's torque-reduction request according to the profile's gate
//!   (upshift-only on this ECM);
//! - optionally, the profile's ratio-plausibility monitor (hypothetical, off by default).

use std::collections::BTreeSet;

use patina_core::{CanFrame, GearCoding, GearState, MessageSpec, Millis, Sig, SignalValues};
use patina_defs::{ControllerDef, CutGate, Library, Plausibility};
use patina_sim::{EcmBehavior, EcmInputs, EcmStats, Monitors};

use crate::codes::{PedalPair, message, msg};

pub struct LegacyEcm {
    coding: GearCoding,
    gate: CutGate,
    ratio_table: Vec<f64>,
    plausibility: Option<Plausibility>,
    monitors: Monitors,
    rx_gear: MessageSpec,
    rx_speeds: MessageSpec,
    rx_shift: MessageSpec,
    tx_torque: MessageSpec,
    tx_pedal: MessageSpec,
    tx_engine: MessageSpec,
    pedal_pair: PedalPair,
    /// Last 0x174 codes: (target, engaged).
    gear_codes: Option<(u8, u8)>,
    torque_request: f64,
    output_rpm: f64,
    cut_active: bool,
    mismatch_run_ms: u64,
    counter: u8,
    dtcs: BTreeSet<String>,
    stats: EcmStats,
}

impl LegacyEcm {
    pub fn make(def: &ControllerDef, lib: &Library) -> Result<Box<dyn EcmBehavior>, String> {
        Ok(Box::new(Self::new(def, lib)?))
    }

    pub fn new(def: &ControllerDef, lib: &Library) -> Result<Self, String> {
        let set_id = def.message_set.as_deref().ok_or("no message_set")?;
        let set = lib.message_set(set_id).ok_or_else(|| format!("message set {set_id} not loaded"))?;
        let coding = def.gear_coding().cloned().ok_or("profile.gear_codes is required for nissan-legacy-ecm")?;
        let gate = def.profile.torque_cut_gate.as_ref().map_or(CutGate::Never, |(g, _)| *g);
        let tx_pedal = message(set, msg::ECM_PEDAL)?;
        Ok(Self {
            coding,
            gate,
            ratio_table: def.profile.ratio_table.as_ref().map(|(r, _)| r.clone()).unwrap_or_default(),
            plausibility: def.profile.ratio_plausibility.clone().filter(|p| p.enabled),
            monitors: Monitors::new(&def.profile.monitors, set)?,
            rx_gear: message(set, msg::TCU_GEAR)?,
            rx_speeds: message(set, msg::TCU_SPEEDS)?,
            rx_shift: message(set, msg::TCU_SHIFT)?,
            tx_torque: message(set, msg::ECM_TORQUE)?,
            pedal_pair: PedalPair::from_message(&tx_pedal)?,
            tx_pedal,
            tx_engine: message(set, msg::ECM_ENGINE)?,
            gear_codes: None,
            torque_request: 0.0,
            output_rpm: 0.0,
            cut_active: false,
            mismatch_run_ms: 0,
            counter: 0,
            dtcs: BTreeSet::new(),
            stats: EcmStats::default(),
        })
    }

    fn transmit(&mut self, now: Millis, inputs: &EcmInputs, torque_actual: f64, tx: &mut Vec<CanFrame>) {
        let mut v = SignalValues::new();
        v.insert(Sig::EngineTorqueActual, torque_actual);
        v.insert(Sig::EngineTorqueDemand, inputs.torque_demand);
        v.insert(Sig::PedalPosition, inputs.pedal_pct);
        v.insert(Sig::PedalPositionComplement, self.pedal_pair.complement(inputs.pedal_pct));
        v.insert(Sig::EngineSpeed, inputs.rpm);
        let mut sent_counted = false;
        for m in [&self.tx_torque, &self.tx_pedal, &self.tx_engine] {
            if m.period_ms > 0 && now % m.period_ms == 0 {
                tx.push(m.encode(&v, self.counter));
                sent_counted |= m.counter.is_some();
            }
        }
        if sent_counted {
            self.counter = (self.counter + 1) & 0x0F;
        }
    }
}

impl EcmBehavior for LegacyEcm {
    fn on_frame(&mut self, now: Millis, frame: &CanFrame) {
        self.monitors.on_frame(now, frame);
        if self.rx_gear.matches(frame) {
            let d = self.rx_gear.decode(frame);
            let code = |sig| d.values.get(&sig).copied().unwrap_or(0.0) as u8;
            let (t, e) = (code(Sig::GearTargetCode), code(Sig::GearEngagedCode));
            for c in [t, e] {
                if !self.coding.is_known(c) {
                    self.stats.invalid_gear_codes += 1;
                }
            }
            self.stats.gears_seen.insert(self.coding.decode(e));
            self.gear_codes = Some((t, e));
        } else if self.rx_speeds.matches(frame) {
            if let Some(v) = self.rx_speeds.decode(frame).values.get(&Sig::OutputShaftSpeed) {
                self.output_rpm = *v;
            }
        } else if self.rx_shift.matches(frame) {
            self.torque_request = self.rx_shift.decode(frame).values.get(&Sig::TorqueReductionRequest).copied().unwrap_or(0.0);
        }
    }

    fn tick(&mut self, now: Millis, dt_ms: u64, inputs: &EcmInputs, tx: &mut Vec<CanFrame>) -> f64 {
        for m in self.monitors.tripped(now) {
            self.dtcs.insert(m.dtc.clone());
        }

        let decoded = self.gear_codes.map(|(t, e)| (self.coding.decode(t), self.coding.decode(e)));
        let gate_open = match self.gate {
            CutGate::Always => true,
            CutGate::Never => false,
            CutGate::UpshiftOnly => matches!(
                decoded,
                Some((GearState::Forward(t), GearState::Forward(e))) if t > e
            ),
        };
        let cut = if gate_open && inputs.torque_demand > 0.0 { self.torque_request.clamp(0.0, 1.0) } else { 0.0 };
        let active = cut > 0.0;
        if active && !self.cut_active {
            self.stats.cut_episodes += 1;
        }
        if active {
            self.stats.cut_ms += dt_ms;
        }
        self.cut_active = active;

        if let (Some(p), Some((GearState::Forward(t), GearState::Forward(e)))) = (&self.plausibility, decoded) {
            let idx = usize::from(e.max(1) - 1).min(self.ratio_table.len().saturating_sub(1));
            if t == e && e >= p.min_gear && self.output_rpm > p.min_output_rpm {
                if let Some(ratio) = self.ratio_table.get(idx) {
                    let expected = self.output_rpm * ratio;
                    if (inputs.rpm - expected).abs() / expected > p.tolerance {
                        self.mismatch_run_ms += dt_ms;
                        self.stats.ratio_mismatch_ms += dt_ms;
                        if self.mismatch_run_ms > p.sustain_ms {
                            self.dtcs.insert(p.dtc.clone());
                        }
                    } else {
                        self.mismatch_run_ms = 0;
                    }
                }
            }
        }

        if let Some((_, GearState::Reverse)) = decoded {
            if self.output_rpm > 100.0 {
                self.stats.reverse_while_moving_ms += dt_ms;
            }
        }

        let torque_actual = inputs.torque_after(cut);
        self.transmit(now, inputs, torque_actual, tx);
        cut
    }

    fn dtcs(&self) -> &BTreeSet<String> {
        &self.dtcs
    }

    fn stats(&self) -> &EcmStats {
        &self.stats
    }

    fn believed_gear(&self) -> Option<GearState> {
        self.gear_codes.map(|(_, e)| self.coding.decode(e))
    }
}
