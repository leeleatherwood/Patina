//! Core types shared by every Patina crate: CAN frames, evidence grades, canonical
//! powertrain signals, quantities and units, gear coding and the bit-level signal codec.
//!
//! Nothing here knows about a particular engine, transmission, controller or vendor. Those
//! live in definition files (`defs/`, loaded by `patina-defs`) and vendor crates.

pub mod can;
pub mod codec;
pub mod dtc;
pub mod evidence;
pub mod gear;
pub mod hex;
pub mod quantity;
pub mod signal;

pub use can::CanFrame;
pub use codec::{Answer, BitField, Decoded, MessageSet, MessageSpec, SignalSpec};
pub use evidence::Evidence;
pub use gear::{GearCoding, GearReport, GearState};
pub use quantity::{Quantity, Unit};
pub use signal::{Sig, SignalValues};

/// `s` with its first letter capitalised: a message or a name as a sentence.
pub fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str())
}

/// Time in milliseconds (simulated or wall clock).
pub type Millis = u64;
