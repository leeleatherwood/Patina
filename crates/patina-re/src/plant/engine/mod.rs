//! A digital engine for a simulated controller to run: a crank wheel and cam wheels turning,
//! as edges on the timer inputs the firmware captures them on.
//!
//! The firmware drives it: injector pulses put fuel in the cylinders, sparks burn it, and the
//! work turns the crank against friction and load; or the engine is held at a speed, as on a
//! motoring dyno. Sensors (air flow, speed, throttle, oxygen) feed the chip's analog inputs
//! through the vehicle's own curves. A deliberately simple model: one air charge per intake
//! stroke from a throttle-limited manifold, efficiency falling off either side of the best
//! spark advance, misfire outside lambda 0.6–1.6.

mod actuators;
mod air;
mod battery;
mod catalyst;
mod combustion;
mod evap;
mod fuel;
mod io;
mod sensors;
mod spec;
mod wheel;

pub use actuators::{CamPhaser, OutputDrive, PinShare, ThrottleMotor, ValveLift};
pub use catalyst::Catalyst;
pub use evap::{Evap, orifice_gps};
pub use fuel::{Pump, Rail};
pub use io::{ChipView, EngineIo, InputId};
pub use sensors::Sensor;
pub use spec::{EngineSpec, VolumetricMap};
pub use wheel::Wheel;

use serde::{Deserialize, Serialize};

/// Column `col` of `[x, ...]` rows (ascending in x) at `t`, linearly between rows and held
/// beyond the ends.
fn by_first<const N: usize>(rows: &[[f64; N]], t: f64, col: usize) -> f64 {
    let i = rows.partition_point(|r| r[0] < t);
    if i == 0 {
        rows[0][col]
    } else if i == rows.len() {
        rows[i - 1][col]
    } else {
        let (a, b) = (rows[i - 1], rows[i]);
        a[col] + (b[col] - a[col]) * (t - a[0]) / (b[0] - a[0])
    }
}

/// What the driver and the load do.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Controls {
    /// Throttle opening 0–1.
    pub throttle: f64,
    pub starter: bool,
    /// Load torque on the crank, N·m (a transmission, a dyno).
    pub load_nm: f64,
    /// Turn at this speed whatever the torque (a motoring dyno); None: speed follows torque.
    pub hold_rpm: Option<f64>,
    /// Accelerator pedal 0–1. With a throttle motor in the spec the ECM moves the plate from
    /// this; without one the plate follows `throttle`.
    pub pedal: f64,
    /// Coolant and intake-air temperatures, °C.
    pub coolant_c: f64,
    pub intake_c: f64,
    /// The supply voltage while the alternator charges (the engine running), and barometric
    /// pressure.
    pub battery_v: f64,
    pub baro_kpa: f64,
    /// The battery's own voltage, V, with the engine stopped (no charge), and its internal
    /// resistance with the cables', Ω: the starter's draw and the loads' pull the supply down
    /// by their current times it.
    pub battery_rest_v: f64,
    pub battery_ohm: f64,
    /// Fuel tank temperature, °C.
    pub fuel_c: f64,
    /// Power steering pressure, MPa (a few at full lock).
    pub steering_mpa: f64,
    /// Battery current while the engine turns, A (charging positive); with it stopped the
    /// battery supplies the loads instead (−6 A). Switching loads add a ripple of
    /// `battery_ripple_a`.
    pub battery_a: f64,
    pub battery_ripple_a: f64,
    /// A leak in the EVAP system, mm² (a fault to test the controller's leak monitor with):
    /// replaces the system's own `leak_mm2` while set.
    pub evap_leak_mm2: Option<f64>,
}

impl Controls {
    /// Coolant and intake air of an engine at running temperature, °C [I].
    pub const WARM_COOLANT_C: f64 = 88.0;
    pub const WARM_INTAKE_C: f64 = 30.0;

    /// The defaults, with the engine at running temperature.
    pub fn warm() -> Controls {
        Controls { coolant_c: Self::WARM_COOLANT_C, intake_c: Self::WARM_INTAKE_C, ..Controls::default() }
    }
}

impl Default for Controls {
    fn default() -> Controls {
        Controls {
            throttle: 0.0,
            starter: false,
            load_nm: 0.0,
            hold_rpm: None,
            pedal: 0.0,
            coolant_c: 85.0,
            intake_c: 25.0,
            battery_v: 14.0,
            baro_kpa: 101.3,
            battery_rest_v: 12.6,
            battery_ohm: 0.012,
            fuel_c: 25.0,
            steering_mpa: 0.3,
            battery_a: 8.0,
            battery_ripple_a: 2.5,
            evap_leak_mm2: None,
        }
    }
}

/// One combustion (or a spark without it).
#[derive(Debug, Clone, Serialize)]
pub struct Firing {
    pub cycle: u64,
    pub cylinder: u8,
    /// Spark advance, degrees before compression TDC.
    pub advance: f64,
    /// How long the coil charged, ms.
    pub dwell_ms: f64,
    pub fuel_mg: f64,
    /// The injector pulses that made its fuel, ms each (opening time included).
    pub pulses_ms: Vec<f64>,
    pub air_mg: f64,
    /// Air/fuel ratio over stoichiometric (14.7).
    pub lambda: f64,
    /// Work done, J (0: misfire).
    pub work_j: f64,
}

/// What the engine did, for the report.
#[derive(Debug, Clone, Default, Serialize)]
pub struct EngineLog {
    /// (ms, rpm) and (ms, throttle plate opening 0–1) every 10 ms.
    pub rpm: Vec<(f64, f64)>,
    pub throttle: Vec<(f64, f64)>,
    pub firings: Vec<Firing>,
    pub misfires: u64,
    pub combustions: u64,
    /// Injector pulses seen per cylinder.
    pub injections: Vec<u64>,
    /// Fuel injected, mg, all cylinders (after the injectors' dead time): with the firings'
    /// fuel and the films, the engine's fuel balance.
    pub injected_mg: f64,
    /// Sparks seen with no cylinder near TDC.
    pub stray_sparks: u64,
}

/// An engine turning.
#[derive(Debug, Clone)]
pub struct Engine {
    pub spec: EngineSpec,
    pub rpm: f64,
    pub controls: Controls,
    /// Load from controllers on the bus (a transmission's converter), N·m, besides
    /// `controls.load_nm`.
    pub peer_load_nm: f64,
    /// The intake valve lift a module on the bus commands, 0–1 of full lift
    /// ([`EngineSpec::valve_lift`]); None while none does.
    pub lift_command: Option<f64>,
    /// The intake valves' lift now, 0–1 of full lift.
    lift: f64,
    /// Manifold pressure over the outside air's, with a manifold volume.
    manifold: f64,
    pub log: EngineLog,
    /// Throttle plate opening 0–1: `controls.throttle`, or where the motor has put it.
    pub plate: f64,
    /// The plate's opening as an actuator outside the engine sets it (a throttle module the
    /// controller commands over a link the board models): used instead of
    /// `controls.throttle` and `spec.idle_bypass` while set.
    pub driven_plate: Option<f64>,
    /// Crank angle (0..720) at cycle `at`.
    angle: f64,
    at: u64,
    /// Every edge in one cycle of 720°: (crank angle, input, rising), sorted.
    edges: Vec<(f64, InputId, bool)>,
    /// Each wheel's timer input, for rebuilding the edges when a phaser moves.
    wheel_inputs: Vec<InputId>,
    /// Per phaser: its wheel (index into `spec.wheels`) and its advance now, crank degrees.
    phases: Vec<(usize, f64)>,
    /// The advances the edges were last built for.
    built_phases: Vec<f64>,
    cpu_hz: f64,
    /// Pin events read so far ([`ChipView::pin_changes`]).
    pins_read: u64,
    /// Per cylinder: fuel waiting (mg), injector opened at (cycle).
    fuel: Vec<f64>,
    /// Per cylinder: the pulses since its last firing, ms.
    pulses: Vec<Vec<f64>>,
    /// Per cylinder: the port's wall film (mg) and when it was last brought up to date (cycle).
    film: Vec<(f64, u64)>,
    /// Vapour the film gave off before an injection landed on it, mg per cylinder: it goes
    /// in with the next charge.
    film_vapor: Vec<f64>,
    /// Per cylinder: the air it took in, mg, from its intake valve's closing to its spark.
    trapped: Vec<Option<f64>>,
    /// Burns still pushing on their pistons: (degrees of crank left, work per degree, J).
    burning: Vec<(f64, f64)>,
    /// The plate's rate of opening, per ms (an electronic throttle with inertia).
    plate_rate: f64,
    /// The intake ports' wall temperature, °C: the coolant's while the engine stands, followed
    /// slowly while it turns (None before the first step: the coolant's).
    port_c: Option<f64>,
    open: Vec<Option<u64>>,
    /// Per spark pin: charging since (cycle).
    charging: Vec<Option<u64>>,
    /// Exhaust lambda of the last firing, for an oxygen sensor.
    lambda: f64,
    /// Per cylinder: its last firing's exhaust lambda (a bank's sensor reads its cylinders').
    cylinder_lambda: Vec<f64>,
    /// Per catalyst: oxygen stored, mg, and the lambda after it.
    stored: Vec<f64>,
    post_lambda: Vec<f64>,
    /// The EVAP vapour space's pressure, kPa (absolute; None before the first step: the
    /// outside air's), and its purge and vent valves' openings, 0–1.
    tank_kpa: Option<f64>,
    purge_open: f64,
    vent_open: f64,
    /// The purge and vent drives' pins, when they are timer pins.
    evap_pins: [PinShare; 2],
    /// A direct injector's rail pressure, MPa (`spec.rail`).
    rail_mpa: f64,
    /// The share of its stroke the high-pressure pump delivered last.
    pump_share: f64,
    /// The high-pressure pump's solenoid energized, and the stroke under way's travel left
    /// when its valve closed (None: still spilling).
    pump_held: bool,
    pump_closed: Option<f64>,
    next_log: u64,
}

impl Engine {
    pub fn new(spec: EngineSpec, chip: &(impl ChipView + ?Sized), rpm: f64, cpu_hz: u64) -> Result<Engine, String> {
        let mut edges = Vec::new();
        let mut wheel_inputs = Vec::new();
        for w in &spec.wheels {
            let input = chip.timer_input(&w.input).ok_or_else(|| format!("no timer input {}", w.input))?;
            edges.extend(w.edges().into_iter().map(|(a, r)| (a, input, r)));
            wheel_inputs.push(input);
        }
        edges.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut phases = Vec::new();
        for p in &spec.phasers {
            let w = spec.wheels.iter().position(|w| w.input == p.input).ok_or_else(|| format!("cam phaser: no wheel on {}", p.input))?;
            phases.push((w, 0.0));
        }
        let mut e = Engine::detached(spec, rpm, cpu_hz);
        e.edges = edges;
        e.wheel_inputs = wheel_inputs;
        e.built_phases = vec![0.0; phases.len()];
        e.phases = phases;
        Ok(e)
    }

    /// An engine whose wheels no chip input reads directly: a board that decodes the crank
    /// itself (a CPU32 board's [`crate::cpu32::crank::Crank`]) turns at [`Engine::rpm`], and the
    /// firmware's outputs come in through [`Engine::inject`] and [`Engine::spark`]; step it
    /// with [`Engine::step`]. It has no cam phasers (they turn chip inputs' wheels).
    pub fn detached(spec: EngineSpec, rpm: f64, cpu_hz: u64) -> Engine {
        let (edges, wheel_inputs, phases, built_phases) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let spec_catalysts = spec.catalysts.clone();
        let n = spec.injectors.len().max(spec.firing_order.len());
        let spec_sparks = spec.spark.len();
        let controls = Controls { hold_rpm: Some(rpm), ..Controls::default() };
        let plate = spec.throttle_motor.map_or(0.0, |m| m.rest);
        let rail_mpa = spec.rail.as_ref().map_or(0.0, |r| r.feed_mpa);
        Engine {
            spec,
            rpm,
            controls,
            peer_load_nm: 0.0,
            lift_command: None,
            lift: 1.0,
            manifold: 1.0,
            plate,
            driven_plate: None,
            log: EngineLog { injections: vec![0; n], ..Default::default() },
            angle: 0.0,
            at: 0,
            edges,
            wheel_inputs,
            phases,
            built_phases,
            cpu_hz: cpu_hz as f64,
            pins_read: 0,
            fuel: vec![0.0; n],
            pulses: vec![Vec::new(); n],
            film: vec![(0.0, 0); n],
            film_vapor: vec![0.0; n],
            trapped: vec![None; n],
            burning: Vec::new(),
            plate_rate: 0.0,
            port_c: None,
            open: vec![None; n],
            charging: vec![None; spec_sparks],
            lambda: 1.0,
            cylinder_lambda: vec![1.0; n],
            stored: spec_catalysts.iter().map(|c| c.osc_mg / 2.0).collect(),
            post_lambda: vec![1.0; spec_catalysts.len()],
            tank_kpa: None,
            purge_open: 0.0,
            vent_open: 1.0,
            evap_pins: Default::default(),
            rail_mpa,
            pump_share: 0.0,
            pump_held: false,
            pump_closed: Some(1.0),
            next_log: 0,
        }
    }

    /// Crank angle now.
    pub fn angle(&self) -> f64 {
        self.angle
    }

    /// The intake valves' lift now, 0–1 of full lift, on an engine with variable lift.
    pub fn intake_lift(&self) -> Option<f64> {
        self.spec.valve_lift.as_ref().map(|_| self.lift)
    }

    /// Move the intake valve lift toward its command.
    fn move_lift(&mut self, dt_ms: f64) {
        if let (Some(v), Some(c)) = (&self.spec.valve_lift, self.lift_command) {
            self.lift = v.step(self.lift, c, dt_ms);
        }
    }

    /// Turn the engine on to cycle `until`, giving the chip the edges on the way and taking
    /// in what the firmware did.
    pub fn turn(&mut self, chip: &mut (impl EngineIo + ?Sized), until: u64) {
        if until <= self.at {
            return;
        }
        self.read_outputs(&*chip);
        let duty = self.spec.throttle_motor.as_ref().map(|m| m.duty(&*chip));
        self.turn_phasers(&*chip, (until - self.at) as f64 / self.cpu_hz * 1000.0);
        self.move_lift((until - self.at) as f64 / self.cpu_hz * 1000.0);
        self.vent_evap(Some(&*chip), until);
        self.breathe(until, duty);
        self.drive_sensors(chip);
        let Some((deg_per_cycle, end)) = self.spin(until) else {
            return;
        };
        // Edges in (angle, end], over as many 720° cycles as it spans.
        let mut base = 0.0;
        while base <= end {
            for &(a, input, rising) in &self.edges {
                let a = a + base;
                if a > self.angle && a <= end {
                    let cycle = self.at + ((a - self.angle) / deg_per_cycle) as u64;
                    chip.input_edge(cycle, input, rising);
                }
            }
            base += 720.0;
        }
        self.pump_strokes(self.angle, end);
        self.close_valves(until, end);
    }

    /// Turn a [`Engine::detached`] engine on to cycle `until` (the throttle at
    /// `controls.throttle`). Returns the crank degrees turned.
    pub fn step(&mut self, until: u64) -> f64 {
        if until <= self.at {
            return 0.0;
        }
        self.move_lift((until - self.at) as f64 / self.cpu_hz * 1000.0);
        self.vent_evap(None::<&dyn ChipView>, until);
        self.breathe(until, None);
        let Some((_, end)) = self.spin(until) else {
            return 0.0;
        };
        let turned = end - self.angle;
        self.close_valves(until, end);
        turned
    }

    /// The speed over the step to `until` (held, or friction, load, starter and the burns),
    /// logged. Returns the degrees per cycle and the crank angle at `until` (unwrapped), or
    /// None with the engine stopped (`at` moved to `until`).
    fn spin(&mut self, until: u64) -> Option<(f64, f64)> {
        let dt = (until - self.at) as f64 / self.cpu_hz;
        if let Some(r) = self.controls.hold_rpm {
            self.rpm = r;
        } else {
            let (a, b) = self.spec.friction;
            let turning = if self.rpm > 0.0 { 1.0 } else { 0.0 };
            let losses = (a + b * self.rpm) * turning + if self.spec.pumping { self.pumping_nm() } else { 0.0 };
            let mut torque = -losses - self.controls.load_nm - self.peer_load_nm;
            if self.controls.starter && self.rpm < self.spec.starter.1 {
                torque += self.spec.starter.0;
            }
            let dw = torque / self.spec.inertia * dt * 30.0 / std::f64::consts::PI;
            // The burns' work over the angle turned in this step.
            let turned = self.rpm * 6.0 * dt;
            let mut work = 0.0;
            for b in &mut self.burning {
                let d = b.0.min(turned);
                work += d * b.1;
                b.0 -= d;
            }
            self.burning.retain(|b| b.0 > 0.0);
            let w = (self.rpm + dw).max(0.0) * std::f64::consts::PI / 30.0;
            let e = 0.5 * self.spec.inertia * w * w + work;
            self.rpm = (2.0 * e / self.spec.inertia).sqrt() * 30.0 / std::f64::consts::PI;
        }
        if until >= self.next_log {
            if self.log.rpm.len() == 20_000 {
                self.log.rpm.remove(0);
            }
            self.log.rpm.push((until as f64 * 1000.0 / self.cpu_hz, (self.rpm * 10.0).round() / 10.0));
            if self.log.throttle.len() == 20_000 {
                self.log.throttle.remove(0);
            }
            self.log.throttle.push((until as f64 * 1000.0 / self.cpu_hz, (self.plate * 1000.0).round() / 1000.0));
            self.next_log = until + (self.cpu_hz / 100.0) as u64;
        }
        let deg_per_cycle = self.rpm * 6.0 / self.cpu_hz;
        if deg_per_cycle <= 0.0 {
            self.at = until;
            return None;
        }
        Some((deg_per_cycle, self.angle + (until - self.at) as f64 * deg_per_cycle))
    }

    /// Intake valves closing in (angle, end] take their cylinders' air; the crank moves on to
    /// `end` at `until`.
    fn close_valves(&mut self, until: u64, end: f64) {
        if self.spec.ivc_btdc > 0.0 {
            let air = self.air_per_cylinder();
            for (i, &c) in self.spec.firing_order.iter().enumerate() {
                let n = self.spec.firing_order.len() as f64;
                let ivc = (self.spec.tdc + 720.0 * i as f64 / n - self.spec.ivc_btdc).rem_euclid(720.0);
                if (ivc > self.angle && ivc <= end) || ivc + 720.0 <= end {
                    self.trapped[usize::from(c - 1)] = Some(air);
                }
            }
        }
        self.angle = end.rem_euclid(720.0);
        self.at = until;
    }
}
