//! The CAN channel interface every CAN adapter implements.

use std::time::{Duration, Instant};

use patina_core::CanFrame;

use crate::{Network, Result};

/// Whether the adapter may put anything on the bus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanMode {
    /// Receive only: no transmissions and no ACK bits. The default — observing a vehicle
    /// must never disturb it. On a bench with a single controller, nothing will ACK that
    /// controller's frames, so it may go error-passive; use `Normal` there.
    ListenOnly,
    /// Receive, ACK and transmit.
    Normal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CanConfig {
    pub bitrate: u32,
    pub mode: CanMode,
}

impl CanConfig {
    pub fn listen(bitrate: u32) -> Self {
        Self { bitrate, mode: CanMode::ListenOnly }
    }

    pub fn normal(bitrate: u32) -> Self {
        Self { bitrate, mode: CanMode::Normal }
    }
}

impl Default for CanConfig {
    /// 500 kbit/s, listen-only.
    fn default() -> Self {
        Self::listen(500_000)
    }
}

/// A received frame with its timing.
#[derive(Debug, Clone, Copy)]
pub struct Received {
    pub frame: CanFrame,
    /// When the frame was read from the adapter, on the channel's clock ([`CanChannel::now`]).
    pub at: Instant,
    /// The adapter's own timestamp, if it sends one (SLCAN: milliseconds, wraps at 60 000).
    pub device_timestamp_ms: Option<u16>,
}

/// Describes an open channel (any network family).
#[derive(Debug, Clone)]
pub struct ChannelInfo {
    /// Adapter driver, e.g. "SLCAN".
    pub adapter: &'static str,
    /// Port or device, e.g. "COM5".
    pub port: String,
    pub network: Network,
    /// Human-readable settings, e.g. "500 kbit/s, listen-only".
    pub settings: String,
    /// Adapter firmware / version string, if the adapter reports one.
    pub firmware: Option<String>,
}

/// A CAN channel. Implemented by every CAN-capable adapter.
pub trait CanChannel: Send {
    fn info(&self) -> &ChannelInfo;

    fn config(&self) -> CanConfig;

    /// Transmit a frame. Must fail with [`crate::TransportError::Unsupported`] when the
    /// channel is listen-only.
    fn send(&mut self, frame: &CanFrame) -> Result<()>;

    /// Wait up to `timeout` for the next frame; `Ok(None)` on timeout. The timeout is time on
    /// the channel's clock.
    fn recv(&mut self, timeout: Duration) -> Result<Option<Received>>;

    /// The channel's clock, which its timeouts count: the host's for an adapter on a bus. A
    /// simulated controller whose time passes only while it is waited on keeps its own, so a
    /// wait made of several `recv`s ends at `now() + timeout` on that clock and covers the same
    /// time on the bus however fast the computer runs.
    fn now(&self) -> Instant {
        Instant::now()
    }

    /// Take the adapter off the bus. Further sends / receives fail with `Closed`.
    fn close(&mut self) -> Result<()>;
}

/// "500 kbit/s, listen-only" style summary.
pub fn describe(config: &CanConfig) -> String {
    let rate = if config.bitrate.is_multiple_of(1000) { format!("{} kbit/s", config.bitrate / 1000) } else { format!("{} bit/s", config.bitrate) };
    let mode = match config.mode {
        CanMode::ListenOnly => "listen-only",
        CanMode::Normal => "normal (transmit enabled)",
    };
    format!("{rate}, {mode}")
}
