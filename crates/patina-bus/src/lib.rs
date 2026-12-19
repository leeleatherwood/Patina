//! CAN bus abstractions. For now: a deterministic in-memory bus used by the simulator and
//! tests. Real adapters (SLCAN / CANable, candleLight, SocketCAN, J2534) will live here too.

use patina_core::{CanFrame, Millis};

/// Identifies a node attached to a bus.
pub type NodeId = usize;

/// A frame as seen on the bus: when, from whom, what.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Envelope {
    pub time: Millis,
    pub src: NodeId,
    pub frame: CanFrame,
}

/// An in-memory CAN bus. Frames transmitted during a step are collected and handed to the
/// owner with [`VirtualBus::take_pending`], which delivers them; an optional trace keeps
/// every frame for later decoding or export.
#[derive(Debug, Default)]
pub struct VirtualBus {
    pending: Vec<Envelope>,
    trace: Option<Vec<Envelope>>,
    frames_sent: u64,
}

impl VirtualBus {
    pub fn new() -> Self {
        Self::default()
    }

    /// A bus that records every frame.
    pub fn with_trace() -> Self {
        Self { trace: Some(Vec::new()), ..Self::default() }
    }

    pub fn transmit(&mut self, time: Millis, src: NodeId, frame: CanFrame) {
        let env = Envelope { time, src, frame };
        self.frames_sent += 1;
        if let Some(t) = &mut self.trace {
            t.push(env);
        }
        self.pending.push(env);
    }

    /// Frames transmitted since the last call, in transmit order.
    pub fn take_pending(&mut self) -> Vec<Envelope> {
        std::mem::take(&mut self.pending)
    }

    /// Every frame since the bus was created (empty unless built with [`Self::with_trace`]).
    pub fn trace(&self) -> &[Envelope] {
        self.trace.as_deref().unwrap_or(&[])
    }

    /// Remove and return the traced frames so far (for streaming observers). Tracing
    /// continues; empty unless built with [`Self::with_trace`].
    pub fn drain_trace(&mut self) -> Vec<Envelope> {
        self.trace.as_mut().map(std::mem::take).unwrap_or_default()
    }

    pub fn frames_sent(&self) -> u64 {
        self.frames_sent
    }
}

/// One line of a candump log: `(12.340) vcan0 174#FFE71C43...`.
pub fn candump_line(env: &Envelope, iface: &str) -> String {
    format!("({}.{:03}) {iface} {}", env.time / 1000, env.time % 1000, env.frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_and_trace() {
        let mut bus = VirtualBus::with_trace();
        bus.transmit(5, 1, CanFrame::new(0x174, &[0x43]));
        bus.transmit(5, 0, CanFrame::new(0x180, &[0x01]));
        let p = bus.take_pending();
        assert_eq!(p.len(), 2);
        assert!(bus.take_pending().is_empty());
        assert_eq!(bus.trace().len(), 2);
        assert_eq!(bus.frames_sent(), 2);
        assert_eq!(candump_line(&p[0], "vcan0"), "(0.005) vcan0 174#43");
    }

    #[test]
    fn untraced_bus_keeps_no_history() {
        let mut bus = VirtualBus::new();
        bus.transmit(0, 0, CanFrame::new(0x1, &[]));
        assert!(bus.trace().is_empty());
        assert_eq!(bus.take_pending().len(), 1);
    }
}
