//! A vehicle on the bench: the controller whose image runs on its rig, and the other
//! controllers of a vehicle definition on the same CAN buses, as in the vehicle. Code knows the
//! kinds of node; the vehicle definition's `[sim]` names the members:
//!
//! - `firmware`: the image on its rig (`patina_re::sh::sh7058::board::Sim`): one per vehicle, since one CPU
//!   is emulated. Its CAN controllers sit on the buses its `can` table names;
//! - `behavior`: a behaviour model from a vendor crate — a transmission: its definition's
//!   gearbox and its controller's TCU behaviour, with the drivetrain behind it (converter,
//!   gearbox, the vehicle's road load from its chassis);
//! - `replay`: the messages of a message set at their periods with their `data` bytes (the
//!   body modules a firmware times out without).
//!
//! A [`Bus`] carries every frame to every member but the one that sent it: the firmware, the
//! nodes, and the diagnostic connector's wire when it is on that bus, so a scan tool on the
//! wire sees the whole car. One emulated clock: the bus is a `CanPeer` of the firmware's
//! `Sim`, ticked every emulated millisecond.

mod build;
mod bus;
mod nodes;

use patina_sim::Range;

pub use build::{VehicleBuild, build, build_with, check, firmware, vehicles_for};
pub use bus::{Bus, BusView, NodeView, Traffic};
pub use nodes::{DrivetrainState, Node, ReplayNode, TransmissionNode};

/// A frame on a bus: identifier and data.
pub type Frame = (u16, Vec<u8>);

/// What the driver does to the drivetrain.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drive {
    /// The selector.
    pub range: Range,
    /// Service brake, 0–1.
    pub brake: f64,
    /// Road grade, rise over run (negative downhill).
    pub grade: f64,
}

impl Drive {
    /// Set the switches on the firmware's board that follow the driver: `park_neutral` (the
    /// selector in P or N). A board without one is left alone.
    pub fn switches(&self, sim: &mut patina_re::sh::sh7058::board::Sim) {
        sim.set_switch("park_neutral", matches!(self.range, Range::Park | Range::Neutral));
    }
}

impl Default for Drive {
    fn default() -> Drive {
        Drive { range: Range::Park, brake: 0.0, grade: 0.0 }
    }
}
