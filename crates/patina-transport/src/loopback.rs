//! In-memory CAN: a shared bus that any number of channels can join. For tests, demos and
//! wiring tools together without hardware.

use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

use patina_core::CanFrame;

use crate::{CanChannel, CanConfig, CanMode, ChannelInfo, Network, Received, Result, TransportError, can::describe};

#[derive(Default)]
struct Shared {
    queues: Mutex<Vec<VecDeque<CanFrame>>>,
    wake: Condvar,
}

/// An in-memory bus. Every frame sent by one member is delivered to every other member.
#[derive(Clone, Default)]
pub struct LoopbackBus {
    shared: Arc<Shared>,
}

impl LoopbackBus {
    pub fn new() -> Self {
        Self::default()
    }

    /// Join the bus with a new channel.
    pub fn channel(&self, config: CanConfig) -> LoopbackChannel {
        let mut q = self.shared.queues.lock().expect("loopback lock");
        q.push(VecDeque::new());
        let index = q.len() - 1;
        LoopbackChannel {
            bus: self.clone(),
            index,
            config,
            open: true,
            info: ChannelInfo { adapter: "loopback", port: format!("member {index}"), network: Network::HsCan, settings: describe(&config), firmware: None },
        }
    }
}

pub struct LoopbackChannel {
    bus: LoopbackBus,
    index: usize,
    config: CanConfig,
    open: bool,
    info: ChannelInfo,
}

impl CanChannel for LoopbackChannel {
    fn info(&self) -> &ChannelInfo {
        &self.info
    }

    fn config(&self) -> CanConfig {
        self.config
    }

    fn send(&mut self, frame: &CanFrame) -> Result<()> {
        if !self.open {
            return Err(TransportError::Closed);
        }
        if self.config.mode == CanMode::ListenOnly {
            return Err(TransportError::Unsupported("channel is listen-only; reopen with mode=normal to transmit".into()));
        }
        let mut q = self.bus.shared.queues.lock().expect("loopback lock");
        for (i, queue) in q.iter_mut().enumerate() {
            if i != self.index {
                queue.push_back(*frame);
            }
        }
        self.bus.shared.wake.notify_all();
        Ok(())
    }

    fn recv(&mut self, timeout: Duration) -> Result<Option<Received>> {
        if !self.open {
            return Err(TransportError::Closed);
        }
        let end = Instant::now() + timeout;
        let mut q = self.bus.shared.queues.lock().expect("loopback lock");
        loop {
            if let Some(frame) = q[self.index].pop_front() {
                return Ok(Some(Received { frame, at: Instant::now(), device_timestamp_ms: None }));
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            q = self.bus.shared.wake.wait_timeout(q, left).expect("loopback lock").0;
        }
    }

    fn close(&mut self) -> Result<()> {
        self.open = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn members_hear_each_other_but_not_themselves() {
        let bus = LoopbackBus::new();
        let mut a = bus.channel(CanConfig::normal(500_000));
        let mut b = bus.channel(CanConfig::listen(500_000));
        let f = CanFrame::new(0x174, &[1, 2, 3]);
        a.send(&f).unwrap();
        assert_eq!(b.recv(Duration::ZERO).unwrap().unwrap().frame, f);
        assert!(a.recv(Duration::ZERO).unwrap().is_none());
        assert!(matches!(b.send(&f), Err(TransportError::Unsupported(_))));
    }

    #[test]
    fn recv_wakes_on_send_from_another_thread() {
        let bus = LoopbackBus::new();
        let mut rx = bus.channel(CanConfig::listen(500_000));
        let mut tx = bus.channel(CanConfig::normal(500_000));
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            tx.send(&CanFrame::new(0x560, &[0x5A])).unwrap();
        });
        let got = rx.recv(Duration::from_secs(5)).unwrap().expect("frame");
        assert_eq!(got.frame.id, 0x560);
        t.join().unwrap();
    }
}
