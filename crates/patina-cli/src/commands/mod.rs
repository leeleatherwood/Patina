//! One file per command (or group of small ones); `run` in `lib.rs` dispatches to them.

pub(crate) mod defs;
pub(crate) mod flash;
pub(crate) mod identify;
pub(crate) mod info;
pub(crate) mod monitor;
pub(crate) mod patch;
pub(crate) mod read_write;
pub(crate) mod sim;
