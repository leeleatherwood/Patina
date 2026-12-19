//! The adapter registry: which interface drivers exist, what networks each reaches, and how
//! to open one from a channel URI.
//!
//! Adding an interface means implementing the channel trait(s) for the networks it can reach
//! and registering an [`AdapterKind`]. Crates outside this one can register their own (the
//! CLI registers the simulator as `sim:`), so tools never hard-code an adapter.

use crate::{CanChannel, ChannelUri, J1850Channel, KLineChannel, Network, NetworkFamily, Result, TransportError, loopback::LoopbackBus, slcan::SlcanChannel};

pub type OpenCan = fn(&ChannelUri) -> Result<Box<dyn CanChannel>>;
pub type OpenKLine = fn(&ChannelUri) -> Result<Box<dyn KLineChannel>>;
pub type OpenJ1850 = fn(&ChannelUri) -> Result<Box<dyn J1850Channel>>;
/// Which network a URI reaches, for an adapter where that depends on what it opens.
pub type NetworkOf = fn(&ChannelUri) -> Result<Network>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdapterStatus {
    /// Implemented and tested.
    Available,
    /// Designed for, not written yet.
    Planned,
}

/// One interface driver.
#[derive(Clone)]
pub struct AdapterKind {
    /// URI scheme, e.g. `slcan`.
    pub scheme: &'static str,
    pub name: &'static str,
    /// Networks the adapter family can reach (hardware permitting).
    pub networks: &'static [Network],
    pub status: AdapterStatus,
    /// Example URI.
    pub example: &'static str,
    pub notes: &'static str,
    pub open_can: Option<OpenCan>,
    pub open_kline: Option<OpenKLine>,
    pub open_j1850: Option<OpenJ1850>,
    /// For an adapter that opens more than one kind of network: which one a URI reaches (a
    /// virtual vehicle: its image's diagnostic link). Without it, an adapter that opens CAN is
    /// CAN.
    pub network_of: Option<NetworkOf>,
}

impl AdapterKind {
    /// A planned adapter: listed, but opening it explains that it is not written yet.
    pub const fn planned(scheme: &'static str, name: &'static str, networks: &'static [Network], example: &'static str, notes: &'static str) -> Self {
        Self { scheme, name, networks, status: AdapterStatus::Planned, example, notes, open_can: None, open_kline: None, open_j1850: None, network_of: None }
    }
}

fn open_slcan(uri: &ChannelUri) -> Result<Box<dyn CanChannel>> {
    if uri.target.is_empty() {
        return Err(TransportError::InvalidUri("slcan needs a port, e.g. slcan:COM5 or slcan:/dev/ttyACM0".into()));
    }
    Ok(Box::new(SlcanChannel::open_port(&uri.target, uri.can_config()?)?))
}

fn open_loopback(uri: &ChannelUri) -> Result<Box<dyn CanChannel>> {
    // A lone member hears nothing; useful only to exercise tools end to end.
    Ok(Box::new(LoopbackBus::new().channel(uri.can_config()?)))
}

use Network::*;

/// The drivers that ship with patina-transport.
pub fn builtin() -> Vec<AdapterKind> {
    vec![
        AdapterKind {
            scheme: "slcan",
            name: "SLCAN serial (CANable, CANable 2.0 / PRO, clones)",
            networks: &[HsCan, MsCan],
            status: AdapterStatus::Available,
            example: "slcan:COM5?bitrate=500k&mode=listen",
            notes: "Opens listen-only unless mode=normal. Classic CAN only (FD frames skipped). \
                    The stock CANable firmware cannot listen only, so it opens only with \
                    mode=normal.",
            open_can: Some(open_slcan),
            open_kline: None,
            open_j1850: None,
            network_of: None,
        },
        AdapterKind {
            scheme: "tcp",
            name: "SLCAN over TCP (a simulator's wire, or a network CAN bridge)",
            networks: &[HsCan, MsCan],
            status: AdapterStatus::Available,
            example: "tcp:127.0.0.1:35000?mode=normal",
            notes: "Connects and talks SLCAN as to a CANable; opens listen-only unless \
                    mode=normal. With ?serve it listens and plays the adapter (patina-bench's \
                    harness).",
            open_can: Some(crate::tcp::open),
            open_kline: None,
            open_j1850: None,
            network_of: None,
        },
        AdapterKind {
            scheme: "vpw",
            name: "J1850 VPW over TCP (a simulator's wire)",
            networks: &[J1850Vpw],
            status: AdapterStatus::Available,
            example: "vpw:127.0.0.1:35000?mode=normal",
            notes: "Whole J1850 frames (no CRC) as hex lines on a socket; opens listen-only \
                    unless mode=normal. With ?serve it listens and plays the bus's other end \
                    (patina-bench's harness for a J1850 controller).",
            open_can: None,
            open_kline: None,
            open_j1850: Some(crate::vpw::open),
            network_of: None,
        },
        AdapterKind {
            scheme: "loopback",
            name: "In-memory loopback",
            networks: &[HsCan],
            status: AdapterStatus::Available,
            example: "loopback:",
            notes: "For tests and demos; no hardware.",
            open_can: Some(open_loopback),
            open_kline: None,
            open_j1850: None,
            network_of: None,
        },
        AdapterKind::planned(
            "gsusb",
            "candleLight / gs_usb (CANable with candleLight firmware)",
            &[HsCan, MsCan],
            "gsusb:0",
            "Native USB, no serial port. Needs a libusb / WinUSB backend.",
        ),
        AdapterKind::planned(
            "socketcan",
            "Linux SocketCAN",
            &[HsCan, MsCan, SwCan],
            "socketcan:can0",
            "Any adapter Linux supports, including the CANable in either firmware.",
        ),
        AdapterKind::planned(
            "j2534",
            "SAE J2534 pass-thru (Tactrix OpenPort 2.0, Drew, Mongoose, VCX)",
            &[HsCan, MsCan, SwCan, KLine, J1850Vpw, J1850Pwm],
            "j2534:op20pt32?protocol=can",
            "Windows DLL interface; the route to K-line and J1850 for GM, Ford and older \
             Nissan. 32-bit DLLs need a helper process.",
        ),
        AdapterKind::planned(
            "m2",
            "Macchina M2 (GVRET / SavvyCAN firmware)",
            &[HsCan, MsCan, SwCan, KLine, J1850Vpw, J1850Pwm],
            "m2:COM8",
            "Arduino Due based: two CAN channels, single-wire CAN, K-line / LIN and J1850 on \
             the board; its firmware decides which a driver can reach.",
        ),
        AdapterKind::planned(
            "elm",
            "ELM327 / OBDLink (STN11xx/STN2xxx) scan tools",
            &[HsCan, MsCan, SwCan, KLine, J1850Vpw, J1850Pwm],
            "elm:COM6?protocol=6",
            "Request/response diagnostics and slow monitoring; not fast enough for flashing \
             or full-bus capture on ELM clones. STN chips do better.",
        ),
        AdapterKind::planned(
            "kline",
            "FTDI \"dumb\" K-line cable (KKL / VAG-COM style)",
            &[KLine],
            "kline:COM7?init=fast&target=0x10",
            "Bit-banged timing for 5-baud and fast init; what nisprog uses for pre-CAN Nissan.",
        ),
    ]
}

/// The set of adapters a program can open.
#[derive(Clone)]
pub struct Registry {
    kinds: Vec<AdapterKind>,
}

impl Default for Registry {
    fn default() -> Self {
        Self::with_builtin()
    }
}

impl Registry {
    pub fn empty() -> Self {
        Self { kinds: Vec::new() }
    }

    pub fn with_builtin() -> Self {
        Self { kinds: builtin() }
    }

    /// Add an adapter, replacing any with the same scheme.
    pub fn register(&mut self, kind: AdapterKind) {
        self.kinds.retain(|k| k.scheme != kind.scheme);
        self.kinds.push(kind);
    }

    pub fn kinds(&self) -> &[AdapterKind] {
        &self.kinds
    }

    pub fn find(&self, scheme: &str) -> Option<&AdapterKind> {
        self.kinds.iter().find(|k| k.scheme.eq_ignore_ascii_case(scheme))
    }

    fn lookup(&self, uri: &ChannelUri) -> Result<&AdapterKind> {
        self.find(&uri.scheme).ok_or_else(|| {
            let known: Vec<_> = self.kinds.iter().map(|k| k.scheme).collect();
            TransportError::InvalidUri(format!("no adapter '{}'; known: {}", uri.scheme, known.join(", ")))
        })
    }

    fn not_available(kind: &AdapterKind, what: &str) -> TransportError {
        match kind.status {
            AdapterStatus::Planned => TransportError::Unsupported(format!("the {} adapter ({}) is planned but not written yet", kind.scheme, kind.name)),
            AdapterStatus::Available => TransportError::Unsupported(format!("the {} adapter has no {what} support", kind.scheme)),
        }
    }

    /// The family of network `uri` reaches: the adapter's own answer when it has one, else CAN
    /// when it opens CAN, else J1850, else K-line.
    pub fn family(&self, uri: &str) -> Result<NetworkFamily> {
        let uri = ChannelUri::parse(uri)?;
        let kind = self.lookup(&uri)?;
        if let Some(network_of) = kind.network_of {
            return Ok(network_of(&uri)?.family());
        }
        if kind.open_can.is_some() {
            Ok(NetworkFamily::Can)
        } else if kind.open_j1850.is_some() {
            Ok(NetworkFamily::J1850)
        } else if kind.open_kline.is_some() {
            Ok(NetworkFamily::KLine)
        } else {
            Err(Self::not_available(kind, "any network"))
        }
    }

    /// Open a CAN channel, e.g. `slcan:COM5?bitrate=500k`.
    pub fn open_can(&self, uri: &str) -> Result<Box<dyn CanChannel>> {
        let uri = ChannelUri::parse(uri)?;
        let kind = self.lookup(&uri)?;
        let open = kind.open_can.ok_or_else(|| Self::not_available(kind, "CAN"))?;
        open(&uri)
    }

    /// Open a K-line channel.
    pub fn open_kline(&self, uri: &str) -> Result<Box<dyn KLineChannel>> {
        let uri = ChannelUri::parse(uri)?;
        let kind = self.lookup(&uri)?;
        let open = kind.open_kline.ok_or_else(|| Self::not_available(kind, "K-line"))?;
        open(&uri)
    }

    /// Open a J1850 channel.
    pub fn open_j1850(&self, uri: &str) -> Result<Box<dyn J1850Channel>> {
        let uri = ChannelUri::parse(uri)?;
        let kind = self.lookup(&uri)?;
        let open = kind.open_j1850.ok_or_else(|| Self::not_available(kind, "J1850"))?;
        open(&uri)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_uri_reaches_the_family_its_adapter_opens_or_says() {
        let mut reg = Registry::with_builtin();
        assert_eq!(reg.family("slcan:COM5").unwrap(), NetworkFamily::Can);
        assert_eq!(reg.family("vpw:127.0.0.1:35000").unwrap(), NetworkFamily::J1850);
        // An adapter opening both answers by what it opens.
        let mut both = reg.find("loopback").unwrap().clone();
        both.scheme = "both";
        both.open_j1850 = reg.find("vpw").unwrap().open_j1850;
        both.network_of = Some(|uri| Ok(if uri.target == "vpw" { Network::J1850Vpw } else { Network::HsCan }));
        reg.register(both);
        assert_eq!(reg.family("both:vpw").unwrap(), NetworkFamily::J1850);
        assert_eq!(reg.family("both:can").unwrap(), NetworkFamily::Can);
        assert!(reg.family("nope:x").is_err());
    }

    #[test]
    fn opens_loopback_and_refuses_planned_or_unknown() {
        let r = Registry::with_builtin();
        let mut ch = r.open_can("loopback:?mode=listen").unwrap();
        assert!(ch.recv(Duration::ZERO).unwrap().is_none());

        let err = r.open_can("j2534:op20").err().unwrap().to_string();
        assert!(err.contains("planned"), "{err}");
        let err = r.open_kline("slcan:COM5").err().unwrap().to_string();
        assert!(err.contains("no K-line"), "{err}");
        let err = r.open_can("bogus:x").err().unwrap().to_string();
        assert!(err.contains("slcan"), "lists known adapters: {err}");
    }

    #[test]
    fn every_network_has_a_route() {
        let r = Registry::with_builtin();
        for n in Network::ALL {
            assert!(r.kinds().iter().any(|k| k.networks.contains(&n)), "no adapter reaches {n}");
        }
    }

    #[test]
    fn register_replaces_by_scheme() {
        let mut r = Registry::empty();
        r.register(AdapterKind::planned("x", "first", &[], "x:", ""));
        r.register(AdapterKind::planned("x", "second", &[], "x:", ""));
        assert_eq!(r.kinds().len(), 1);
        assert_eq!(r.find("X").unwrap().name, "second");
    }
}
