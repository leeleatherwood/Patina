//! Vehicle-network transport.
//!
//! Tools talk to a **channel trait per network family** — [`CanChannel`], [`KLineChannel`],
//! [`J1850Channel`] — never to a specific adapter. Adapters (a CANable over SLCAN, a J2534
//! device, an ELM/STN scan tool, an FTDI K-line cable, …) implement the traits for the
//! networks they can reach, and are opened from a URI such as
//! `slcan:COM5?bitrate=500k&mode=listen` through an [`adapter::Registry`].
//!
//! Safety default: CAN channels open **listen-only** unless `mode=normal` is asked for, and
//! a listen-only channel refuses to transmit.

pub mod adapter;
pub mod can;
pub mod error;
pub mod j1850;
pub mod kline;
pub mod loopback;
pub mod mock_slcan;
pub mod network;
pub mod serial;
pub mod slcan;
pub mod tcp;
pub mod uri;
pub mod vpw;

pub use adapter::{AdapterKind, AdapterStatus, NetworkOf, Registry};
pub use can::{CanChannel, CanConfig, CanMode, ChannelInfo, Received};
pub use error::{Result, TransportError};
pub use j1850::{J1850Channel, J1850Config, J1850Variant};
pub use kline::{KLineChannel, KLineConfig, KLineInit, KLineProtocol};
pub use network::{Network, NetworkFamily};
pub use uri::ChannelUri;
