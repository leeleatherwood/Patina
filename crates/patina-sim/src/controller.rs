//! The plug-in point for controller behaviour: what a simulated ECM or TCU does on the bus.
//!
//! Vendor crates implement these traits for a controller family and register a constructor
//! under a name; a controller definition selects it with `behavior = "<name>"`.

use std::collections::{BTreeMap, BTreeSet};

use patina_core::{CanFrame, GearState, MessageSet, Millis};
use patina_defs::{ControllerDef, Library, Monitor};

use crate::gearbox::Range;

/// What the engine model tells the ECM each step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EcmInputs {
    /// Engine speed, rpm.
    pub rpm: f64,
    /// Accelerator pedal, %.
    pub pedal_pct: f64,
    /// Driver-demand torque before any intervention, N·m.
    pub torque_demand: f64,
}

impl EcmInputs {
    /// Torque after removing `cut` (a fraction) from positive demand.
    pub fn torque_after(&self, cut: f64) -> f64 {
        if self.torque_demand > 0.0 { self.torque_demand * (1.0 - cut.clamp(0.0, 1.0)) } else { self.torque_demand }
    }
}

/// What the ECM saw and did, for assertions and reports.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EcmStats {
    /// Torque-cut episodes actually applied (rising edges).
    pub cut_episodes: u32,
    /// Total time a torque cut was applied, ms.
    pub cut_ms: u64,
    /// Gear codes received that the ECM does not understand (counted per code).
    pub invalid_gear_codes: u32,
    /// Engaged-gear states the ECM decoded.
    pub gears_seen: BTreeSet<GearState>,
    /// Time the ECM believed reverse was engaged while the output shaft turned, ms.
    pub reverse_while_moving_ms: u64,
    /// Time a ratio-plausibility monitor saw a mismatch, ms.
    pub ratio_mismatch_ms: u64,
}

/// A simulated engine controller's bus behaviour.
pub trait EcmBehavior: Send {
    /// A frame from another node.
    fn on_frame(&mut self, now: Millis, frame: &CanFrame);

    /// Advance `dt_ms`; frames to send go into `tx`. Returns the torque-reduction fraction
    /// the ECM applies this step.
    fn tick(&mut self, now: Millis, dt_ms: u64, inputs: &EcmInputs, tx: &mut Vec<CanFrame>) -> f64;

    /// Diagnostic trouble codes the ECM has set.
    fn dtcs(&self) -> &BTreeSet<String>;

    /// What the ECM has seen and done so far.
    fn stats(&self) -> &EcmStats;

    /// The gear the ECM currently believes is engaged.
    fn believed_gear(&self) -> Option<GearState>;
}

/// The gearbox state a TCU puts on the bus.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GearboxSnapshot {
    /// The selected range.
    pub range: Range,
    /// Gears as the TCU reports them (after any virtual-gear mapping).
    pub reported_target: GearState,
    /// The engaged gear as reported (the target is in `reported_target`).
    pub reported_engaged: GearState,
    /// Output-shaft speed, rpm.
    pub output_rpm: f64,
    /// Turbine (input-shaft) speed, rpm.
    pub turbine_rpm: f64,
    /// Torque reduction the gearbox wants (fraction).
    pub torque_request: f64,
}

/// What a TCU learned from the ECM.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TcuLink {
    /// False once a monitor with a limp action has tripped.
    pub ecm_ok: bool,
    /// The pedal as the ECM last reported it, %.
    pub pedal_pct: f64,
    /// Engine torque as the ECM last reported it, N·m.
    pub engine_torque_nm: f64,
    /// Engine speed as the ECM last reported it, rpm.
    pub engine_rpm: f64,
}

/// A simulated transmission controller's bus behaviour. Shift decisions are the generic
/// gearbox's; the behaviour handles the protocol.
pub trait TcuBehavior: Send {
    /// A frame from another node.
    fn on_frame(&mut self, now: Millis, frame: &CanFrame);

    /// Check monitors and report what the TCU knows about the ECM.
    fn link(&mut self, now: Millis) -> TcuLink;

    /// Put the gearbox state on the bus.
    fn transmit(&mut self, now: Millis, state: &GearboxSnapshot, tx: &mut Vec<CanFrame>);

    /// Faults the TCU has set.
    fn faults(&self) -> &BTreeSet<String>;

    /// A copy in its present state (a checkpoint of a simulation); None if it cannot be copied.
    fn fork(&self) -> Option<Box<dyn TcuBehavior>> {
        None
    }
}

/// Communication monitors from a controller profile, resolved against its message set.
#[derive(Debug, Clone)]
pub struct Monitors {
    entries: Vec<(Monitor, Vec<(bool, u32)>)>,
    last_rx: BTreeMap<(bool, u32), Millis>,
}

impl Monitors {
    /// The monitors in `monitors`, their messages looked up in `set`; an error names a message
    /// the set does not hold.
    pub fn new(monitors: &[Monitor], set: &MessageSet) -> Result<Self, String> {
        let mut entries = Vec::new();
        for m in monitors {
            let mut ids = Vec::new();
            for name in &m.messages {
                let spec = set.by_name(name).ok_or_else(|| format!("monitored message {name} is not in {}", set.id))?;
                ids.push((spec.extended, spec.id));
            }
            entries.push((m.clone(), ids));
        }
        Ok(Self { entries, last_rx: BTreeMap::new() })
    }

    /// Note when `frame`'s id was last heard.
    pub fn on_frame(&mut self, now: Millis, frame: &CanFrame) {
        self.last_rx.insert((frame.extended, frame.id), now);
    }

    /// Monitors whose messages have not all been heard within their timeout. A message never
    /// heard counts from time 0.
    pub fn tripped(&self, now: Millis) -> impl Iterator<Item = &Monitor> {
        self.entries
            .iter()
            .filter_map(move |(m, ids)| ids.iter().any(|k| now.saturating_sub(self.last_rx.get(k).copied().unwrap_or(0)) > m.timeout_ms).then_some(m))
    }
}

/// Builds an ECM behaviour for a controller definition.
pub type MakeEcm = fn(&ControllerDef, &Library) -> Result<Box<dyn EcmBehavior>, String>;
/// Builds a TCU behaviour for a controller definition.
pub type MakeTcu = fn(&ControllerDef, &Library) -> Result<Box<dyn TcuBehavior>, String>;

/// Constructors for controller behaviours, by the name definition files use.
#[derive(Clone, Default)]
pub struct Behaviors {
    ecm: BTreeMap<String, MakeEcm>,
    tcu: BTreeMap<String, MakeTcu>,
}

impl Behaviors {
    /// An empty table.
    pub fn new() -> Self {
        Self::default()
    }

    /// Register `make` as the ECM behaviour named `name`.
    pub fn register_ecm(&mut self, name: &str, make: MakeEcm) {
        self.ecm.insert(name.to_string(), make);
    }

    /// Register `make` as the TCU behaviour named `name`.
    pub fn register_tcu(&mut self, name: &str, make: MakeTcu) {
        self.tcu.insert(name.to_string(), make);
    }

    /// The names registered: ECM behaviours, then TCU behaviours.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.ecm.keys().chain(self.tcu.keys()).map(String::as_str)
    }

    fn behavior_name(def: &ControllerDef) -> Result<&str, String> {
        def.behavior.as_deref().ok_or_else(|| format!("controller {} has no simulated behavior", def.id))
    }

    /// The ECM behaviour `def` names (`behavior = "..."`), built; an error when it names none
    /// or one not registered.
    pub fn make_ecm(&self, def: &ControllerDef, lib: &Library) -> Result<Box<dyn EcmBehavior>, String> {
        let name = Self::behavior_name(def)?;
        let make = self.ecm.get(name).ok_or_else(|| format!("no ECM behavior '{name}' (for {}) in this build; is its vendor crate registered?", def.id))?;
        make(def, lib).map_err(|e| format!("{}: {e}", def.id))
    }

    /// The TCU behaviour `def` names (`behavior = "..."`), built; an error when it names none
    /// or one not registered.
    pub fn make_tcu(&self, def: &ControllerDef, lib: &Library) -> Result<Box<dyn TcuBehavior>, String> {
        let name = Self::behavior_name(def)?;
        let make = self.tcu.get(name).ok_or_else(|| format!("no TCU behavior '{name}' (for {}) in this build; is its vendor crate registered?", def.id))?;
        make(def, lib).map_err(|e| format!("{}: {e}", def.id))
    }
}
