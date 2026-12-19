//! Other modules on the bus, replayed from a message set.

use patina_core::{CanFrame, MessageSpec, SignalValues};
use patina_defs::Library;

use super::Node;
use crate::vehicle::Frame;

/// Other modules on the bus, as a message set describes them: every message of the set sent
/// at its period with its `data` bytes, its signals at their invalid markers, its `answers`
/// to the bytes last heard. The set's messages it does not send (`omit`) it hears: their
/// signals, decoded, it publishes to the vehicle (a valve lift module's command). Enough for a
/// firmware that times out messages it stops hearing, or that checks a partner by challenge
/// and response.
#[derive(Clone)]
pub struct ReplayNode {
    name: String,
    /// (message, next due ms).
    messages: Vec<(MessageSpec, u64)>,
    sent: u64,
    /// Each message's answers to the bytes last heard (None until heard), by message index.
    answered: Vec<Vec<Option<u8>>>,
    /// The set's messages it hears, with signals, and what they last carried.
    heard: Vec<MessageSpec>,
    decoded: SignalValues,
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
        let answered = messages.iter().map(|(m, _)| vec![None; m.answers.len()]).collect();
        let heard = set.messages.iter().filter(|m| omit.contains(&m.id) && !m.extended && !m.signals.is_empty()).cloned().collect();
        Ok(ReplayNode { name: id.to_string(), messages, sent: 0, answered, heard, decoded: SignalValues::new(), vehicle: SignalValues::new() })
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

    fn publish(&self, vehicle: &mut SignalValues) {
        vehicle.extend(self.decoded.iter().map(|(s, v)| (*s, *v)));
    }

    fn tick(&mut self, ms: u64, heard: &[Frame], _engine_rpm: Option<f64>, out: &mut Vec<Frame>) {
        for m in &self.heard {
            if let Some(f) = heard.iter().rev().find(|f| u32::from(f.0) == m.id) {
                let frame = CanFrame::zeroed(m.id, m.dlc);
                let mut data = frame.data;
                for (d, b) in data.iter_mut().zip(&f.1) {
                    *d = *b;
                }
                self.decoded.extend(m.decode(&CanFrame { data, ..frame }).values);
            }
        }
        for ((m, _), answered) in self.messages.iter().zip(&mut self.answered) {
            for (a, got) in m.answers.iter().zip(answered.iter_mut()) {
                if let Some(&b) = heard.iter().rev().find(|f| u32::from(f.0) == a.id).and_then(|f| f.1.get(usize::from(a.byte))) {
                    *got = Some(a.to(b));
                }
            }
        }
        for ((m, due), answered) in self.messages.iter_mut().zip(&self.answered) {
            if ms < *due {
                continue;
            }
            *due = ms + m.period_ms.max(1);
            let mut f = m.encode(&self.vehicle, 0);
            for (a, got) in m.answers.iter().zip(answered) {
                if let Some(b) = got {
                    f.data[usize::from(a.at)] = *b;
                }
            }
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

    #[test]
    fn a_partner_hears_what_it_does_not_send_and_answers_its_challenge() {
        use patina_core::Sig;
        let lib = lib();
        let set = lib.message_set("nissan-vvel").unwrap();
        let reply = set.messages.iter().find(|m| m.id == 0x22a).unwrap();
        let mut p = ReplayNode::new(&lib, "nissan-vvel", &[0x22b]).unwrap();
        p.observe(&SignalValues::from([(Sig::IntakeLift, 50.0)]));
        // The ECM's command: a lift target of 0x0800 × 0.02 % and its challenge in byte 6.
        let mut out = Vec::new();
        p.tick(0, &[(0x22b, vec![0x08, 0x00, 0, 0, 0, 0, 0x5a, 0])], None, &mut out);
        let mut vehicle = SignalValues::new();
        p.publish(&mut vehicle);
        assert!((vehicle[&Sig::IntakeLiftTarget] - 40.96).abs() < 1e-9, "{vehicle:?}");
        assert!(out.iter().all(|f| f.0 != 0x22b), "it never sends what it hears");
        let f = out.iter().find(|f| f.0 == 0x22a).expect("its reply");
        assert_eq!(f.1[6], !0x5a, "the challenge, complemented");
        let mut frame = CanFrame::zeroed(0x22a, reply.dlc);
        frame.data[..f.1.len()].copy_from_slice(&f.1);
        assert!((reply.decode(&frame).values[&Sig::IntakeLift] - 50.0).abs() < 0.02, "the lift reached");
    }
}
