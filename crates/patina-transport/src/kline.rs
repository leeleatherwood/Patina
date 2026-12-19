//! The K-line channel interface (ISO 9141-2 / ISO 14230 KWP2000).
//!
//! No adapter implements it yet. Planned: an FTDI "dumb" K-line cable (as nisprog uses),
//! J2534 devices and ELM/STN scan tools. The trait works at the message level: the adapter
//! (or its driver) handles inter-byte timing, header framing and checksums.

use std::time::Duration;

use crate::{ChannelInfo, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KLineProtocol {
    /// ISO 9141-2.
    Iso9141,
    /// ISO 14230 (KWP2000 on K-line).
    Iso14230,
}

/// How the link is woken up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KLineInit {
    /// 5-baud slow init to `address`.
    FiveBaud { address: u8 },
    /// ISO 14230 fast init (25 ms low / 25 ms high, then StartCommunication).
    Fast,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KLineConfig {
    pub protocol: KLineProtocol,
    /// Usually 10 400 bit/s.
    pub baud: u32,
    pub init: KLineInit,
    /// Tester (our) address, usually 0xF1.
    pub tester_address: u8,
    /// Target module address.
    pub target_address: u8,
}

/// A K-line channel.
pub trait KLineChannel: Send {
    fn info(&self) -> &ChannelInfo;

    fn config(&self) -> KLineConfig;

    /// Wake the target; returns the key bytes it answered with.
    fn initialize(&mut self) -> Result<Vec<u8>>;

    /// Send one message (service + data; the driver adds header and checksum).
    fn send(&mut self, message: &[u8]) -> Result<()>;

    /// Wait up to `timeout` for the next message (header and checksum stripped).
    fn recv(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>>;

    fn close(&mut self) -> Result<()>;
}
