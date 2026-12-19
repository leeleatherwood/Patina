//! A simulated SLCAN adapter, so the SLCAN driver can be tested without a CANable plugged in.
//!
//! It emulates the [`Firmware`] kinds: the stock CANable firmware, as observed on a CANable 2.0
//! [O], and two that answer every command [I], with `L` for listen-only or with `M1` before `O`.
//! Frames injected through the [`MockSlcanHandle`] appear on the serial side only while the
//! channel is open, as on a real adapter.

use std::{
    collections::VecDeque,
    io,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

use patina_core::CanFrame;

use crate::{serial::ByteStream, slcan};

pub use crate::slcan::Firmware;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MockState {
    Closed,
    Normal,
    ListenOnly,
}

#[derive(Debug)]
struct Inner {
    device: slcan::Device,
    clock_ms: u16,
    /// Bytes the adapter has sent towards the host.
    to_host: VecDeque<u8>,
    /// Partial command line from the host.
    from_host: Vec<u8>,
    /// Every command line received, in order.
    commands: Vec<String>,
    /// Frames the host transmitted onto the (mock) bus.
    transmitted: Vec<CanFrame>,
    /// Deliver at most this many bytes per read (to exercise line reassembly).
    chunk: usize,
}

impl Inner {
    fn reply(&mut self, s: &str) {
        self.to_host.extend(s.as_bytes());
    }

    fn handle(&mut self, line: &str) {
        self.commands.push(line.to_string());
        let (reply, frame) = self.device.handle(line);
        self.transmitted.extend(frame);
        self.reply(&reply);
    }

    fn state(&self) -> MockState {
        match self.device.open {
            None => MockState::Closed,
            Some(true) => MockState::ListenOnly,
            Some(false) => MockState::Normal,
        }
    }
}

/// The serial side, handed to [`crate::slcan::SlcanChannel::open`].
pub struct MockSlcanStream {
    shared: Arc<(Mutex<Inner>, Condvar)>,
}

/// The test side: inject bus traffic and inspect what the host did.
#[derive(Clone)]
pub struct MockSlcanHandle {
    shared: Arc<(Mutex<Inner>, Condvar)>,
}

/// Create a mock adapter with the given firmware behaviour.
pub fn mock_adapter(firmware: Firmware) -> (MockSlcanStream, MockSlcanHandle) {
    let version = match firmware {
        Firmware::Lawicel => "Vmock-lawicel",
        Firmware::SilentMode => "V1013",
        Firmware::StockCanable => "16e7497-dirty github.com/normaldotcom/canable2.git",
    };
    let shared = Arc::new((
        Mutex::new(Inner {
            device: slcan::Device::new(firmware, version),
            clock_ms: 0,
            to_host: VecDeque::new(),
            from_host: Vec::new(),
            commands: Vec::new(),
            transmitted: Vec::new(),
            chunk: usize::MAX,
        }),
        Condvar::new(),
    ));
    (MockSlcanStream { shared: shared.clone() }, MockSlcanHandle { shared })
}

impl MockSlcanHandle {
    fn with<T>(&self, f: impl FnOnce(&mut Inner) -> T) -> T {
        let (lock, cv) = &*self.shared;
        let mut g = lock.lock().expect("mock lock");
        let out = f(&mut g);
        cv.notify_all();
        out
    }

    /// A new serial handle onto the same adapter, as when the port is reopened.
    pub fn reopen(&self) -> MockSlcanStream {
        MockSlcanStream { shared: self.shared.clone() }
    }

    /// Put a frame on the bus. Dropped (like on real hardware) while the channel is closed.
    pub fn inject(&self, frame: &CanFrame) {
        self.with(|m| {
            if m.state() == MockState::Closed {
                return;
            }
            let mut line = slcan::encode_frame(frame);
            if m.device.timestamps {
                line.push_str(&format!("{:04X}", m.clock_ms));
                m.clock_ms = (m.clock_ms + 1) % 60_000;
            }
            line.push('\r');
            m.reply(&line);
        });
    }

    /// Send raw bytes to the host (garbage, FD frames, stray BELs…).
    pub fn inject_raw(&self, bytes: &[u8]) {
        self.with(|m| m.to_host.extend(bytes));
    }

    /// Deliver at most `n` bytes per read.
    pub fn set_chunk(&self, n: usize) {
        self.with(|m| m.chunk = n.max(1));
    }

    /// Append the device timestamp to injected frames (as after `Z1`).
    pub fn set_timestamps(&self, on: bool) {
        self.with(|m| m.device.timestamps = on);
    }

    pub fn state(&self) -> MockState {
        self.with(|m| m.state())
    }

    pub fn bitrate_code(&self) -> Option<u8> {
        self.with(|m| m.device.bitrate.and_then(slcan::bitrate_code))
    }

    pub fn commands(&self) -> Vec<String> {
        self.with(|m| m.commands.clone())
    }

    pub fn transmitted(&self) -> Vec<CanFrame> {
        self.with(|m| m.transmitted.clone())
    }
}

impl ByteStream for MockSlcanStream {
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        let (lock, cv) = &*self.shared;
        let mut m = lock.lock().expect("mock lock");
        for &b in bytes {
            if b == b'\r' {
                let line = String::from_utf8_lossy(&m.from_host).into_owned();
                m.from_host.clear();
                m.handle(&line);
            } else {
                m.from_host.push(b);
            }
        }
        cv.notify_all();
        Ok(())
    }

    fn read_some(&mut self, buf: &mut [u8], timeout: Duration) -> io::Result<usize> {
        let (lock, cv) = &*self.shared;
        let end = Instant::now() + timeout;
        let mut m = lock.lock().expect("mock lock");
        loop {
            if !m.to_host.is_empty() {
                let n = buf.len().min(m.to_host.len()).min(m.chunk);
                for (slot, b) in buf.iter_mut().zip(m.to_host.drain(..n)) {
                    *slot = b;
                }
                return Ok(n);
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(0);
            }
            m = cv.wait_timeout(m, left).expect("mock lock").0;
        }
    }
}
