//! Deterministic powertrain simulator for testing Patina without a vehicle.
//!
//! Everything here is generic. The engine, gearbox and vehicle models are built from
//! definition files (`patina-defs`); the controllers' bus behaviour comes from vendor crates
//! that implement [`EcmBehavior`] / [`TcuBehavior`] and register them in a [`Behaviors`]
//! table under the names definition files use (`behavior = "nissan-legacy-ecm"`).
//!
//! Controllers exchange real protocol frames over a [`patina_bus::VirtualBus`] while the
//! mechanical models are coupled directly. Time advances in 1 ms steps; runs are fully
//! reproducible. Torque curves, shift maps and the converter model are invented for testing
//! and make no claim about real hardware (the definition files grade them [I]).

pub mod controller;
pub mod converter;
pub mod engine;
pub mod gearbox;
pub mod scenario;
pub mod sim;
pub mod vehicle;

pub use controller::{Behaviors, EcmBehavior, EcmInputs, EcmStats, GearboxSnapshot, Monitors, TcuBehavior, TcuLink};
pub use engine::EngineModel;
pub use gearbox::{Gearbox, Range, ShiftEvent};
pub use scenario::RunSummary;
pub use sim::{SimSetup, Simulation, default_gear_report};
pub use vehicle::Vehicle;
