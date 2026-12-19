//! Other modules on the bus, replayed from a message set.

use patina_core::{MessageSpec, SignalValues};
use patina_defs::Library;

use super::Node;
use crate::vehicle::Frame;

/// Other modules on the bus, as a message set describes them: every message of the set sent
/// at its period with its `data` bytes, its signals at their invalid markers. Enough for a
/// firmware that times out messages it stops hearing.
#[derive(Clone)]
pub struct ReplayNode {
    name: String,
    /// (message, next due ms).
    messages: Vec<(MessageSpec, u64)>,
    sent: u64,
    /// The vehicle's state from the bus: the messages' signals are sent from it, the rest of
    /// each message is its `data`.
    vehicle: SignalValues,
}

impl ReplayNode {
    /// The messages of set `id` but those in `omit` (identifiers).
    pub fn new(lib: &Library, id: &str, omit: &[u32]) -> Result<Self, String> {
        let set = lib.message_set(id).ok_or_else(|| format!("no message set '{id}' (list_definitions lists them)"))?;
        let messages: Vec<_> = set.messages.iter().filter(|m| !omit.contains(&m.id) && !m.extended).map(|m| (m.clone(), 0)).collect();
        if messages.is_empty() {
            return Err(format!("message set '{id}': no messages left to send"));
        }
        Ok(ReplayNode { name: id.to_string(), messages, sent: 0, vehicle: SignalValues::new() })
    }

    /// With `name` in place of the message set's id.
    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }
}

impl Node for ReplayNode {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn fork(&self) -> Option<Box<dyn Node>> {
        Some(Box::new(self.clone()))
    }

    fn kind(&self) -> &'static str {
        "replay"
    }

    fn observe(&mut self, vehicle: &SignalValues) {
        self.vehicle.clone_from(vehicle);
    }

    fn tick(&mut self, ms: u64, _heard: &[Frame], _engine_rpm: Option<f64>, out: &mut Vec<Frame>) {
        for (m, due) in &mut self.messages {
            if ms < *due {
                continue;
            }
            *due = ms + m.period_ms.max(1);
            let f = m.encode(&self.vehicle, 0);
            let Ok(id) = u16::try_from(f.id) else { continue };
            out.push((id, f.data[..usize::from(f.len)].to_vec()));
            self.sent += 1;
        }
    }

    fn status(&self) -> Vec<String> {
        let ids: Vec<String> = self.messages.iter().map(|(m, _)| format!("{:03X}", m.id)).collect();
        let mut lines = vec![format!("replays {}", ids.join(" "))];
        let live: Vec<String> = self
            .messages
            .iter()
            .flat_map(|(m, _)| m.signals.iter().map(move |s| (m.id, s)))
            .map(|(id, s)| match self.vehicle.get(&s.sig) {
                Some(v) => format!("{id:03X} {} {v:.1}", s.sig),
                None => format!("{id:03X} {} (nobody publishes it)", s.sig),
            })
            .collect();
        if live.is_empty() {
            lines.push("fixed data".into());
        } else {
            lines.push(format!("fixed data; from the vehicle: {}", live.join(", ")));
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lib() -> Library {
        Library::load(concat!(env!("CARGO_MANIFEST_DIR"), "/../../defs")).unwrap()
    }

    #[test]
    fn bus_modules_send_each_message_at_its_period_with_its_bytes() {
        let lib = lib();
        let set = lib.message_set("nissan-legacy-body").unwrap();
        let fuel = set.messages.iter().find(|m| m.id == 0x280).unwrap();
        let mut p = ReplayNode::new(&lib, "nissan-legacy-body", &[0x245]).unwrap();
        let mut out = Vec::new();
        for ms in 0..100 {
            p.tick(ms, &[], None, &mut out);
        }
        assert!(out.iter().all(|f| f.0 != 0x245));
        let frames = |id: u16| out.iter().filter(|f| f.0 == id).collect::<Vec<_>>();
        assert_eq!(frames(0x280).len() as u64, 100 / fuel.period_ms);
        assert_eq!(frames(0x280)[0].1, fuel.data);
        assert_eq!(frames(0x625).len(), 1);
        assert!(ReplayNode::new(&lib, "nissan-legacy-body", &set.messages.iter().map(|m| m.id).collect::<Vec<_>>()).is_err());
    }
}
