//! A CAN bus of the vehicle: every frame to every member but the one that sent it.

use std::{collections::BTreeMap, fmt};

use patina_core::{Sig, SignalValues};
use patina_re::{sh::sh7058::board::CanPeer, sh::sh7058::chip};

use super::{Drive, DrivetrainState, Frame, Node};

/// Frames kept for the wire when nothing takes them.
const WIRE_BACKLOG: usize = 10_000;

/// An identifier's traffic on a bus.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Traffic {
    /// Who sends it (the last sender, if several do).
    pub from: String,
    /// Frames seen.
    pub count: u64,
    /// Mean time between frames, ms.
    pub period_ms: f64,
    /// The last frame's data.
    pub last: Vec<u8>,
    last_ms: u64,
}

/// A node as the inside view shows it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NodeView {
    /// The node's name.
    pub name: String,
    /// What kind of node: `behavior` or `replay`.
    pub kind: String,
    /// Frames it sent.
    pub sent: u64,
    /// Frames it heard.
    pub heard: u64,
    /// Its state, a line or two.
    pub status: Vec<String>,
    /// On the bus (else its CAN is unplugged: it runs, sends to nobody and hears nothing).
    pub connected: bool,
    /// The driver's selector and brake act on it.
    pub drives: bool,
    /// A transmission's state as numbers.
    pub drivetrain: Option<DrivetrainState>,
}

/// A bus as the inside view shows it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BusView {
    /// The bus's name.
    pub name: String,
    /// The firmware's CAN controller on it.
    pub controller: usize,
    /// The firmware's name.
    pub firmware: String,
    /// The diagnostic connector's wire is on it.
    pub wire: bool,
    /// The nodes on it.
    pub nodes: Vec<NodeView>,
    /// Each identifier's traffic.
    pub traffic: BTreeMap<u16, Traffic>,
}

/// Who sent a frame: a node by index, the firmware, or the wire.
#[derive(Debug, Clone, Copy, PartialEq)]
enum From {
    Node(usize),
    Firmware,
    Wire,
}

struct Member {
    node: Box<dyn Node>,
    sent: u64,
    heard: u64,
    connected: bool,
}

/// A CAN bus: the firmware's controller on it, the nodes, and the wire if it is here.
pub struct Bus {
    /// The bus's name.
    pub name: String,
    /// The firmware's CAN controller on it.
    pub controller: usize,
    /// The firmware's name.
    pub firmware: String,
    /// The diagnostic connector's wire is on it.
    pub wire: bool,
    members: Vec<Member>,
    /// What the nodes sent last tick: the other nodes hear it this one.
    pending: Vec<(From, Frame)>,
    wire_in: Vec<Frame>,
    wire_out: Vec<Frame>,
    traffic: BTreeMap<u16, Traffic>,
    /// Every frame on the bus since the last [`Bus::take_tapped`], while tapped: (ms, id,
    /// data).
    tap: Option<Vec<(u64, u16, Vec<u8>)>>,
    /// The engine's intake valve lift, 0–1, on an engine with variable lift: the nodes see
    /// it as `intake_lift`.
    lift: Option<f64>,
    /// The intake valve lift a node publishes as `intake_lift_target`, 0–1: the engine's
    /// command.
    lift_command: Option<f64>,
}

impl fmt::Debug for Bus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let nodes: Vec<String> = self.members.iter().map(|m| m.node.name()).collect();
        f.debug_struct("Bus").field("name", &self.name).field("controller", &self.controller).field("wire", &self.wire).field("nodes", &nodes).finish()
    }
}

impl Bus {
    /// A copy of the bus as it is now, every node copied ([`Node::fork`]), for a checkpoint of
    /// the vehicle. Err names a node that cannot be copied.
    pub fn fork(&self) -> Result<Bus, String> {
        let mut members = Vec::new();
        for m in &self.members {
            let node = m.node.fork().ok_or_else(|| format!("node '{}' on bus '{}' cannot be copied", m.node.name(), self.name))?;
            members.push(Member { node, sent: m.sent, heard: m.heard, connected: m.connected });
        }
        Ok(Bus {
            name: self.name.clone(),
            controller: self.controller,
            firmware: self.firmware.clone(),
            wire: self.wire,
            members,
            pending: self.pending.clone(),
            wire_in: self.wire_in.clone(),
            wire_out: self.wire_out.clone(),
            traffic: self.traffic.clone(),
            // A copy is not logged.
            tap: None,
            lift: self.lift,
            lift_command: self.lift_command,
        })
    }

    /// The bus the firmware's CAN controller `controller` sits on (`firmware` names it).
    pub fn new(name: impl Into<String>, controller: usize, firmware: impl Into<String>) -> Bus {
        Bus {
            name: name.into(),
            controller,
            firmware: firmware.into(),
            wire: false,
            members: Vec::new(),
            pending: Vec::new(),
            wire_in: Vec::new(),
            wire_out: Vec::new(),
            traffic: BTreeMap::new(),
            tap: None,
            lift: None,
            lift_command: None,
        }
    }

    /// With the diagnostic connector's wire on it.
    pub fn with_wire(mut self) -> Bus {
        self.wire = true;
        self
    }

    /// Put `node` on the bus, plugged in.
    pub fn add(&mut self, node: Box<dyn Node>) {
        self.members.push(Member { node, sent: 0, heard: 0, connected: true });
    }

    /// Plug member `name`'s CAN into the bus, or unplug it: unplugged it keeps running (a
    /// transmission still drives the car) but sends to nobody and hears nothing, as with its
    /// connector pulled. False if no member has that name.
    pub fn connect(&mut self, name: &str, on: bool) -> bool {
        let mut found = false;
        for m in self.members.iter_mut().filter(|m| m.node.name() == name) {
            m.connected = on;
            found = true;
        }
        found
    }

    /// A frame from the wire: everyone on the bus hears it at the next millisecond.
    pub fn from_wire(&mut self, id: u16, data: Vec<u8>) {
        self.wire_in.push((id, data));
    }

    /// What the nodes sent, for the wire (the firmware's frames reach it directly).
    pub fn take_for_wire(&mut self) -> Vec<Frame> {
        std::mem::take(&mut self.wire_out)
    }

    /// Pass the driver's controls to every node.
    pub fn drive(&mut self, d: &Drive) {
        for m in &mut self.members {
            m.node.drive(d);
        }
    }

    /// What the members on the bus know of the vehicle (a transmission: the road speed), as
    /// they publish it to each other.
    pub fn signals(&self) -> SignalValues {
        let mut v = SignalValues::new();
        for m in self.members.iter().filter(|m| m.connected) {
            m.node.publish(&mut v);
        }
        v
    }

    /// The first connected transmission's state on this bus.
    pub fn drivetrain(&self) -> Option<DrivetrainState> {
        self.members.iter().filter(|m| m.connected).find_map(|m| m.node.drivetrain())
    }

    /// Keep every frame on the bus for [`Bus::take_tapped`] (a log), or stop.
    pub fn tap(&mut self, on: bool) {
        self.tap = on.then(Vec::new);
    }

    /// The frames kept since the last call, oldest first.
    pub fn take_tapped(&mut self) -> Vec<(u64, u16, Vec<u8>)> {
        self.tap.as_mut().map(std::mem::take).unwrap_or_default()
    }

    /// The bus as the inside view shows it.
    pub fn view(&self) -> BusView {
        BusView {
            name: self.name.clone(),
            controller: self.controller,
            firmware: self.firmware.clone(),
            wire: self.wire,
            nodes: self
                .members
                .iter()
                .map(|m| NodeView {
                    name: m.node.name(),
                    kind: m.node.kind().into(),
                    sent: m.sent,
                    heard: m.heard,
                    status: m.node.status(),
                    connected: m.connected,
                    drives: m.node.takes_drive(),
                    drivetrain: m.node.drivetrain(),
                })
                .collect(),
            traffic: self.traffic.clone(),
        }
    }

    fn who(&self, from: From) -> String {
        match from {
            From::Node(i) => self.members[i].node.name(),
            From::Firmware => self.firmware.clone(),
            From::Wire => "wire".into(),
        }
    }

    fn record(&mut self, from: From, id: u16, data: &[u8], ms: u64) {
        let who = self.who(from);
        let t = self.traffic.entry(id).or_default();
        if t.count > 0 {
            let gap = ms.saturating_sub(t.last_ms) as f64;
            t.period_ms = if t.count == 1 { gap } else { t.period_ms * 0.9 + gap * 0.1 };
        }
        t.from = who;
        t.count += 1;
        t.last = data.to_vec();
        t.last_ms = ms;
        if let Some(tap) = &mut self.tap {
            tap.push((ms, id, data.to_vec()));
        }
    }
}

impl CanPeer for Bus {
    fn tick(&mut self, ms: u64, sent: &[(usize, chip::CanFrame)], engine_rpm: Option<f64>, out: &mut Vec<(usize, chip::CanFrame)>) {
        let mut heard = std::mem::take(&mut self.pending);
        let controller = self.controller;
        for (_, f) in sent.iter().filter(|(k, _)| *k == controller) {
            self.record(From::Firmware, f.id, &f.data, ms);
            heard.push((From::Firmware, (f.id, f.data.clone())));
        }
        for (id, data) in std::mem::take(&mut self.wire_in) {
            self.record(From::Wire, id, &data, ms);
            out.push((self.controller, chip::CanFrame { cycle: 0, id, data: data.clone() }));
            heard.push((From::Wire, (id, data)));
        }
        // What the nodes know of the vehicle, for the others (a replayed meter's road speed).
        let mut vehicle = SignalValues::new();
        if let Some(rpm) = engine_rpm {
            vehicle.insert(Sig::EngineSpeed, rpm);
        }
        if let Some(l) = self.lift {
            vehicle.insert(Sig::IntakeLift, l * 100.0);
        }
        for m in self.members.iter().filter(|m| m.connected) {
            m.node.publish(&mut vehicle);
        }
        self.lift_command = vehicle.get(&Sig::IntakeLiftTarget).map(|p| p / 100.0);
        for m in self.members.iter_mut().filter(|m| m.connected) {
            m.node.observe(&vehicle);
        }
        let mut produced = Vec::new();
        for (i, m) in self.members.iter_mut().enumerate() {
            let theirs: Vec<Frame> = if m.connected { heard.iter().filter(|(f, _)| *f != From::Node(i)).map(|(_, x)| x.clone()).collect() } else { Vec::new() };
            m.heard += theirs.len() as u64;
            let mut o = Vec::new();
            m.node.tick(ms, &theirs, engine_rpm, &mut o);
            if m.connected {
                m.sent += o.len() as u64;
                produced.extend(o.into_iter().map(|x| (From::Node(i), x)));
            }
        }
        for (from, (id, data)) in &produced {
            self.record(*from, *id, data, ms);
            // The firmware's controller receives it now; the other nodes hear it next tick.
            out.push((self.controller, chip::CanFrame { cycle: 0, id: *id, data: data.clone() }));
            if self.wire && self.wire_out.len() < WIRE_BACKLOG {
                self.wire_out.push((*id, data.clone()));
            }
        }
        self.pending = produced;
    }

    fn load_nm(&self) -> f64 {
        self.members.iter().map(|m| m.node.load_nm()).sum()
    }

    fn lift_command(&self) -> Option<f64> {
        self.lift_command
    }

    fn engine_lift(&mut self, lift: f64) {
        self.lift = Some(lift);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    /// A node that sends one frame a millisecond and keeps what it hears.
    struct Echo {
        name: &'static str,
        id: u16,
        heard: Arc<Mutex<Vec<u16>>>,
    }

    impl Node for Echo {
        fn name(&self) -> String {
            self.name.into()
        }
        fn kind(&self) -> &'static str {
            "behavior"
        }
        fn tick(&mut self, _ms: u64, heard: &[Frame], _rpm: Option<f64>, out: &mut Vec<Frame>) {
            self.heard.lock().unwrap().extend(heard.iter().map(|f| f.0));
            out.push((self.id, vec![1]));
        }
    }

    #[test]
    fn every_member_hears_every_frame_but_its_own() {
        let (a_heard, b_heard) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())));
        let mut bus = Bus::new("can", 1, "ECM").with_wire();
        bus.add(Box::new(Echo { name: "A", id: 0x100, heard: a_heard.clone() }));
        bus.add(Box::new(Echo { name: "B", id: 0x200, heard: b_heard.clone() }));
        let ecm = |id| (1usize, chip::CanFrame { cycle: 0, id, data: vec![0] });
        let mut out = Vec::new();
        // ms 0: the firmware sends 0x300 on its bus controller (and 0x400 on another bus).
        bus.tick(0, &[ecm(0x300), (0usize, chip::CanFrame { cycle: 0, id: 0x400, data: vec![0] })], None, &mut out);
        // ms 1: a scan tool on the wire asks.
        bus.from_wire(0x7df, vec![2, 1, 0]);
        bus.tick(1, &[], None, &mut out);
        let a = a_heard.lock().unwrap().clone();
        let b = b_heard.lock().unwrap().clone();
        // Each node heard the firmware, the wire and the other node (a tick later), never itself.
        assert_eq!(a, [0x300, 0x200, 0x7df]);
        assert_eq!(b, [0x300, 0x100, 0x7df]);
        // The firmware's controller got the nodes' frames and the wire's, never its own.
        let to_fw: Vec<u16> = out
            .iter()
            .map(|(k, f)| {
                assert_eq!(*k, 1);
                f.id
            })
            .collect();
        assert_eq!(to_fw, [0x100, 0x200, 0x7df, 0x100, 0x200]);
        // The wire gets the nodes' frames (the firmware's reach it directly).
        assert_eq!(bus.take_for_wire().iter().map(|f| f.0).collect::<Vec<_>>(), [0x100, 0x200, 0x100, 0x200]);
        let v = bus.view();
        assert_eq!((v.traffic[&0x300].from.as_str(), v.traffic[&0x7df].from.as_str(), v.traffic[&0x100].count), ("ECM", "wire", 2));
        assert!(!v.traffic.contains_key(&0x400));
        assert_eq!((v.nodes[0].sent, v.nodes[0].heard), (2, 3));
    }

    #[test]
    fn an_unplugged_member_neither_sends_nor_hears() {
        let (a_heard, b_heard) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())));
        let mut bus = Bus::new("can", 1, "ECM").with_wire();
        bus.add(Box::new(Echo { name: "A", id: 0x100, heard: a_heard.clone() }));
        bus.add(Box::new(Echo { name: "B", id: 0x200, heard: b_heard.clone() }));
        assert!(bus.connect("B", false));
        assert!(!bus.connect("C", false));
        let mut out = Vec::new();
        for ms in 0..3 {
            bus.tick(ms, &[(1usize, chip::CanFrame { cycle: 0, id: 0x300, data: vec![0] })], None, &mut out);
        }
        assert!(b_heard.lock().unwrap().is_empty());
        assert!(!a_heard.lock().unwrap().contains(&0x200));
        assert!(out.iter().all(|(_, f)| f.id == 0x100));
        let v = bus.view();
        assert_eq!((v.nodes[1].connected, v.nodes[1].sent, v.nodes[0].connected), (false, 0, true));
        // Plugged back in, it is heard again.
        bus.connect("B", true);
        bus.tick(3, &[], None, &mut out);
        bus.tick(4, &[], None, &mut out);
        assert!(a_heard.lock().unwrap().contains(&0x200));
    }
}
