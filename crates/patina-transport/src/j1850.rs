//! The SAE J1850 channel interface: VPW (GM Class 2) and PWM (Ford SCP).
//!
//! Implemented by `vpw:` (J1850 VPW frames over a socket, [`crate::vpw`]: a simulator's
//! wire). Planned: J2534 devices and STN-based scan tools.

use std::time::Duration;

use crate::{ChannelInfo, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum J1850Variant {
    /// Variable pulse width, 10.4 kbit/s (GM Class 2).
    Vpw,
    /// Pulse width modulation, 41.6 kbit/s (Ford SCP).
    Pwm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct J1850Config {
    pub variant: J1850Variant,
    /// VPW 4× high-speed mode (41.6 kbit/s), used by some GM reflash tools.
    pub high_speed: bool,
    /// Receive only, never transmit: the default, as for CAN (`mode=normal` to transmit).
    pub listen_only: bool,
}

/// A J1850 channel. Messages are whole frames without the CRC (the driver adds / checks it).
pub trait J1850Channel: Send {
    fn info(&self) -> &ChannelInfo;

    fn config(&self) -> J1850Config;

    fn send(&mut self, message: &[u8]) -> Result<()>;

    fn recv(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>>;

    fn close(&mut self) -> Result<()>;
}
