//! The simulation loop: mechanical coupling, controller ticks, frame delivery.

use patina_bus::{NodeId, VirtualBus};
use patina_core::{CanFrame, GearReport, Millis};
use patina_defs::Library;

use crate::{Behaviors, EcmBehavior, EcmInputs, EngineModel, Gearbox, TcuBehavior, Vehicle, converter};

/// The engine controller's node on the simulated bus.
pub const ENGINE_NODE: NodeId = 0;
/// The transmission controller's node on the simulated bus.
pub const TCU_NODE: NodeId = 1;

/// Engine speed follows its mechanical target with this time constant, s [I].
const ENGINE_RPM_TAU_S: f64 = 0.08;
/// Out of gear, the engine's speed above idle per % of pedal, rpm [I].
const FREE_RPM_PER_PEDAL_PCT: f64 = 45.0;

/// Which definitions to simulate. Anything left `None` comes from the vehicle definition
/// (and the transmission's own controller).
#[derive(Debug, Clone, Default)]
pub struct SimSetup {
    /// Vehicle id; `None` for the first vehicle (by id) whose transmission has its own
    /// controller, which is what this simulator runs (a vehicle whose engine controller shifts
    /// the gearbox runs only as an image, in `patina-virtual`).
    pub vehicle: Option<String>,
    /// Engine id; `None` for the vehicle's.
    pub engine: Option<String>,
    /// Engine controller id; `None` for the vehicle's.
    pub ecm: Option<String>,
    /// Transmission id; `None` for the vehicle's.
    pub transmission: Option<String>,
    /// Transmission controller id; `None` for the transmission's own.
    pub tcu: Option<String>,
    /// How the TCU reports gears; default: true gears if the ECM understands them all,
    /// otherwise virtual gears capped at the size of the ECM's ratio table.
    pub gear_report: Option<GearReport>,
    /// Force the ECM's ratio-plausibility monitor on or off.
    pub ratio_plausibility: Option<bool>,
}

impl SimSetup {
    /// The setup for vehicle `id`, everything else from its definition.
    pub fn vehicle(id: &str) -> Self {
        Self { vehicle: Some(id.to_string()), ..Self::default() }
    }

    /// With transmission `id` in place of the vehicle's.
    pub fn transmission(mut self, id: &str) -> Self {
        self.transmission = Some(id.to_string());
        self
    }

    /// The transmission's controller (default: the transmission's own).
    pub fn tcu(mut self, id: &str) -> Self {
        self.tcu = Some(id.to_string());
        self
    }

    /// With gears reported as `report`.
    pub fn gear_report(mut self, report: GearReport) -> Self {
        self.gear_report = Some(report);
        self
    }

    /// With the ECM's ratio-plausibility monitor forced on or off.
    pub fn ratio_plausibility(mut self, on: bool) -> Self {
        self.ratio_plausibility = Some(on);
        self
    }
}

/// How a TCU should report gears to an ECM: true gears if the ECM understands them all,
/// otherwise virtual gears capped at the size of the ECM's ratio table.
pub fn default_gear_report(ecm: &patina_defs::ControllerDef, trans: &patina_defs::TransmissionDef) -> GearReport {
    match ecm.gear_coding().map(|g| g.forward_max) {
        None => GearReport::True,
        Some(max) if trans.gears() <= max => GearReport::True,
        Some(max) => {
            let table = ecm.profile.ratio_table.as_ref().map(|(r, _)| r.len() as u8);
            GearReport::Virtual { cap: table.unwrap_or(max - 1).min(max - 1).max(1) }
        }
    }
}

/// An engine, its ECM, a gearbox, its TCU and the car, coupled and stepped 1 ms at a time,
/// the controllers talking over a virtual bus.
pub struct Simulation {
    /// Simulation time, ms.
    pub now: Millis,
    /// The engine.
    pub(crate) engine: EngineModel,
    /// The engine controller's behaviour.
    pub ecm: Box<dyn EcmBehavior>,
    /// The gearbox.
    pub gearbox: Gearbox,
    /// The transmission controller's behaviour.
    pub tcu: Box<dyn TcuBehavior>,
    /// The car.
    pub(crate) vehicle: Vehicle,
    /// The bus between the two controllers.
    pub bus: VirtualBus,
    /// When false, the ECM's frames never reach the bus (ECM unplugged from the TCU).
    pub ecm_connected: bool,
    /// When false, the TCU's frames never reach the bus (TCU unplugged).
    pub tcu_connected: bool,
    /// The highest road speed reached, m/s.
    pub(crate) top_speed_mps: f64,
    /// One-line description of what is being simulated.
    pub description: String,
    tx: Vec<CanFrame>,
}

impl Simulation {
    /// Build a simulation from definitions, with behaviours from `behaviors`.
    pub fn build(lib: &Library, behaviors: &Behaviors, setup: &SimSetup) -> Result<Self, String> {
        let vehicle = match &setup.vehicle {
            Some(id) => lib.vehicle(id).ok_or_else(|| format!("no vehicle '{id}'"))?,
            None => lib
                .vehicles()
                .values()
                .find(|v| lib.transmission(&v.transmission).is_some_and(|t| t.shift.is_some()))
                .ok_or("no vehicle definition whose transmission has its own controller")?,
        };
        let engine_id = setup.engine.as_deref().unwrap_or(&vehicle.engine);
        let engine = lib.engine(engine_id).ok_or_else(|| format!("no engine '{engine_id}'"))?;
        let ecm_id = setup.ecm.as_deref().unwrap_or(&vehicle.ecm);
        let mut ecm = lib.controller(ecm_id).ok_or_else(|| format!("no controller '{ecm_id}'"))?.clone();
        let trans_id = setup.transmission.as_deref().unwrap_or(&vehicle.transmission);
        let trans = lib.transmission(trans_id).ok_or_else(|| format!("no transmission '{trans_id}'"))?;
        let tcu_id = setup.tcu.as_deref().or(trans.controller.as_deref()).ok_or_else(|| format!("transmission {} has no controller; name a tcu", trans.id))?;
        let tcu = lib.controller(tcu_id).ok_or_else(|| format!("no controller '{tcu_id}'"))?;

        if ecm.message_set != tcu.message_set {
            return Err(format!(
                "{} speaks {} but {} speaks {}: no common protocol (one side needs a patch)",
                ecm.id,
                ecm.message_set.as_deref().unwrap_or("nothing"),
                tcu.id,
                tcu.message_set.as_deref().unwrap_or("nothing"),
            ));
        }
        if let (Some(on), Some(p)) = (setup.ratio_plausibility, ecm.profile.ratio_plausibility.as_mut()) {
            p.enabled = on;
        }

        let understood = ecm.gear_coding().map(|g| g.forward_max);
        let report = setup.gear_report.unwrap_or_else(|| default_gear_report(&ecm, trans));
        if let GearReport::Virtual { cap } = report {
            let max = understood.unwrap_or(u8::MAX);
            if cap == 0 || cap >= max {
                return Err(format!(
                    "virtual gear cap {cap} needs the ECM to understand gear {}; {} understands \
                     forward gears up to {max}",
                    cap + 1,
                    ecm.id
                ));
            }
        }

        let description = format!(
            "{} + {} ({}) + {} ({}) in {}; gears reported {}",
            engine.name,
            ecm.name,
            ecm.id,
            trans.name,
            tcu.id,
            vehicle.name,
            match report {
                GearReport::True => "as-is".to_string(),
                GearReport::Virtual { cap } => format!("virtually (cap {cap})"),
            }
        );
        Ok(Self {
            now: 0,
            engine: EngineModel::new(engine.clone()),
            ecm: behaviors.make_ecm(&ecm, lib)?,
            gearbox: Gearbox::new(trans.clone(), report)?,
            tcu: behaviors.make_tcu(tcu, lib)?,
            vehicle: Vehicle::new(vehicle.chassis.clone()),
            bus: VirtualBus::new(),
            ecm_connected: true,
            tcu_connected: true,
            top_speed_mps: 0.0,
            description,
            tx: Vec::new(),
        })
    }

    /// Record every frame on the bus.
    pub fn with_trace(mut self) -> Self {
        self.bus = VirtualBus::with_trace();
        self
    }

    /// Set the accelerator pedal, %.
    pub fn set_pedal(&mut self, pct: f64) {
        self.engine.set_pedal(pct);
    }

    /// Apply the brakes as a deceleration, m/s² (0 releases them).
    pub fn set_brake(&mut self, decel_mps2: f64) {
        self.vehicle.brake_decel_mps2 = decel_mps2.max(0.0);
    }

    /// Advance 1 ms.
    pub fn step(&mut self) {
        let dt_s = 0.001;
        let now = self.now;

        // Mechanical coupling.
        let output = self.vehicle.output_shaft_rpm();
        self.gearbox.set_output_rpm(output);
        let ratio = self.gearbox.ratio();
        let idle = self.engine.def.idle_rpm;
        let te = self.engine.torque_actual;
        let (target_rpm, wheel_torque) = if ratio > 0.0 {
            let turbine = output * ratio;
            // Locked, the engine turns with the turbine; open, where the transmission
            // definition's converter takes the engine's torque.
            let (engine_rpm, turbine_nm) =
                if self.gearbox.converter_locked() { (turbine, te) } else { converter::balance(&self.gearbox.def.converter, te, turbine) };
            let c = &self.vehicle.chassis;
            (engine_rpm.max(idle), turbine_nm * ratio * c.final_drive * c.driveline_efficiency)
        } else {
            (idle + self.engine.pedal() * FREE_RPM_PER_PEDAL_PCT, 0.0)
        };
        self.engine.rpm += (target_rpm - self.engine.rpm) * (dt_s / ENGINE_RPM_TAU_S);
        self.vehicle.step(wheel_torque, dt_s);
        self.top_speed_mps = self.top_speed_mps.max(self.vehicle.speed_mps);

        // Engine controller.
        let inputs = EcmInputs { rpm: self.engine.rpm, pedal_pct: self.engine.pedal(), torque_demand: self.engine.demand() };
        let cut = self.ecm.tick(now, 1, &inputs, &mut self.tx);
        self.engine.torque_actual = inputs.torque_after(cut);
        for f in self.tx.drain(..) {
            if self.ecm_connected {
                self.bus.transmit(now, ENGINE_NODE, f);
            }
        }

        // Transmission controller.
        let link = self.tcu.link(now);
        self.gearbox.tick(now, link.pedal_pct, link.ecm_ok);
        let snapshot = self.gearbox.snapshot();
        self.tcu.transmit(now, &snapshot, &mut self.tx);
        for f in self.tx.drain(..) {
            if self.tcu_connected {
                self.bus.transmit(now, TCU_NODE, f);
            }
        }

        // Delivery: every node hears every frame it did not send.
        for env in self.bus.take_pending() {
            if env.src != TCU_NODE {
                self.tcu.on_frame(now, &env.frame);
            }
            if env.src != ENGINE_NODE {
                self.ecm.on_frame(now, &env.frame);
            }
        }

        self.now += 1;
    }

    /// Advance `ms` steps of 1 ms.
    pub fn run_for(&mut self, ms: Millis) {
        for _ in 0..ms {
            self.step();
        }
    }
}
