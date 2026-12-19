//! How OBD-II requests are addressed: CAN identifiers (11- and 29-bit, ISO 15765-4), J1850
//! headers (SAE J1979), and the modules they reach.

use std::fmt;

use crate::isotp;

/// OBD broadcast (functional) request id: every ECU on the bus listens.
pub const OBD_FUNCTIONAL: u32 = 0x7df;
/// First ECU's physical request id (flow control is sent here).
pub const ECU_PHYSICAL: u32 = 0x7e0;
/// First ECU's response id.
pub const ECU_RESPONSE: u32 = 0x7e8;
/// 29-bit broadcast (functional) request id (ISO 15765-4: target 0x33, tester 0xF1).
pub const OBD_FUNCTIONAL_29: u32 = 0x18db_33f1;
/// 29-bit physical request base: `0x18DA_xxF1` goes to the module at address xx.
pub(crate) const PHYSICAL_29: u32 = 0x18da_00f1;
/// 29-bit answer base: `0x18DA_F1xx` comes from the module at address xx.
pub(crate) const RESPONSE_29: u32 = 0x18da_f100;
/// The external test equipment's own 29-bit address.
pub(crate) const TESTER: u8 = 0xf1;
/// The module conventionally first on 29-bit buses (the engine controller), read on a broadcast.
pub(crate) const FIRST_29: u8 = 0x10;
/// J1850 (J1979) headers: a functional request from the tester (priority 6, functional target
/// 0x6A), its answers (0x48, target 0x6B), and the physical header byte (0x6C) of requests to
/// one node and of their answers.
pub const J1850_FUNCTIONAL: [u8; 3] = [0x68, 0x6a, TESTER];
pub(crate) const J1850_ANSWER: [u8; 2] = [0x48, 0x6b];
pub(crate) const J1850_PHYSICAL: u8 = 0x6c;
/// The node conventionally first on J1850 (the engine controller, GM's PCM).
pub(crate) const FIRST_J1850: u8 = 0x10;

/// How OBD-II requests are addressed on a CAN bus (ISO 15765-4). A vehicle uses one or the
/// other for its emissions modules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, PartialOrd, Ord)]
pub enum Addressing {
    /// 11-bit identifiers: broadcast 0x7DF, module n at 0x7E0+n / 0x7E8+n (n = 0..7).
    #[default]
    Standard,
    /// 29-bit identifiers (normal fixed addressing): broadcast 0x18DB33F1, the module at
    /// address xx at 0x18DAxxF1 (requests) / 0x18DAF1xx (answers).
    Extended,
    /// Not CAN: SAE J1850 (VPW), nodes by their one-byte address. Broadcast `68 6A F1`
    /// (answers `48 6B xx`), one node `6C xx F1` (answers `6C F1 xx`).
    J1850,
}

impl Addressing {
    /// Where broadcast requests go.
    pub fn functional_id(self) -> u32 {
        match self {
            Addressing::Standard => OBD_FUNCTIONAL,
            Addressing::Extended => OBD_FUNCTIONAL_29,
            Addressing::J1850 => u32::from_be_bytes([0, J1850_FUNCTIONAL[0], J1850_FUNCTIONAL[1], J1850_FUNCTIONAL[2]]),
        }
    }

    /// The module whose answer a broadcast request reads: 7E8, or 18DAF110.
    pub fn first_module(self) -> Module {
        match self {
            Addressing::Standard => Module { addressing: self, addr: 0 },
            Addressing::Extended => Module { addressing: self, addr: FIRST_29 },
            Addressing::J1850 => Module { addressing: self, addr: FIRST_J1850 },
        }
    }

    /// The other CAN addressing (J1850 has only itself).
    pub fn other(self) -> Addressing {
        match self {
            Addressing::Standard => Addressing::Extended,
            Addressing::Extended => Addressing::Standard,
            Addressing::J1850 => Addressing::J1850,
        }
    }

    /// "11-bit", "29-bit" or "J1850 VPW".
    pub fn label(self) -> &'static str {
        match self {
            Addressing::Standard => "11-bit",
            Addressing::Extended => "29-bit",
            Addressing::J1850 => "J1850 VPW",
        }
    }

    /// The module an answer on `id` (in this addressing) comes from.
    pub(crate) fn answer_from(self, id: u32) -> Option<Module> {
        match self {
            Addressing::Standard => (ECU_RESPONSE..=ECU_RESPONSE + 7).contains(&id).then(|| Module { addressing: self, addr: (id - ECU_RESPONSE) as u8 }),
            Addressing::Extended => Module::from_id(id).filter(|m| m.addressing == Addressing::Extended && m.response_id() == id),
            Addressing::J1850 => None,
        }
    }
}

/// One module on the bus, by its physical address (ISO 15765-4). With 11-bit ids: requests to
/// `0x7E0 + n`, answers from `0x7E8 + n`, n = 0..7. With 29-bit ids: requests to
/// `0x18DA_xxF1`, answers from `0x18DA_F1xx`, xx the module's address (any but the tester's,
/// F1). Which module sits at which address is the vehicle's business (commonly the engine
/// controller at 7E8 / 18DAF110, the transmission at 7E9 / 18DAF118); ask a module its name
/// with [`Obd::ecu_name`]. On J1850 a module is a node by its address (the PCM at 0x10),
/// written `J1850-10`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Module {
    pub(crate) addressing: Addressing,
    pub(crate) addr: u8,
}

impl Module {
    /// The 11-bit module at position `n` (0..=7): 7E0+n / 7E8+n.
    pub fn new(n: u8) -> Option<Module> {
        (n < 8).then_some(Module { addressing: Addressing::Standard, addr: n })
    }

    /// The 29-bit module at address `addr` (not F1, the tester's): 18DA<addr>F1 / 18DAF1<addr>.
    pub fn extended(addr: u8) -> Option<Module> {
        (addr != TESTER).then_some(Module { addressing: Addressing::Extended, addr })
    }

    /// The J1850 node at address `addr` (not F1, the tester's).
    pub fn j1850(addr: u8) -> Option<Module> {
        (addr != TESTER).then_some(Module { addressing: Addressing::J1850, addr })
    }

    /// From either of its ids: the request id (0x7E0–0x7E7, 0x18DAxxF1) or the answer id
    /// (0x7E8–0x7EF, 0x18DAF1xx).
    pub fn from_id(id: u32) -> Option<Module> {
        match id {
            0x7e0..=0x7e7 => Module::new((id - ECU_PHYSICAL) as u8),
            0x7e8..=0x7ef => Module::new((id - ECU_RESPONSE) as u8),
            _ if id & 0xffff_ff00 == RESPONSE_29 => Module::extended(id as u8),
            _ if id & 0xffff_00ff == PHYSICAL_29 => Module::extended((id >> 8) as u8),
            _ => None,
        }
    }

    /// From text: an id in hex, with or without `0x` ("7E9", "0x7e1", "18DAF118"), or a J1850
    /// node ("J1850-10").
    pub fn parse(text: &str) -> Option<Module> {
        let t = text.trim();
        if let Some(node) = t.get(..6).filter(|p| p.eq_ignore_ascii_case("J1850-")).and(t.get(6..)) {
            return u8::from_str_radix(node, 16).ok().and_then(Module::j1850);
        }
        let hex = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).unwrap_or(t);
        u32::from_str_radix(hex, 16).ok().and_then(Module::from_id)
    }

    /// Its addressing.
    pub fn addressing(self) -> Addressing {
        self.addressing
    }

    /// Its address: n (0..7) for an 11-bit module, the address byte for a 29-bit one.
    pub fn address(self) -> u8 {
        self.addr
    }

    /// Where requests to it go (on J1850 the request header, e.g. 0x6C10F1).
    pub fn request_id(self) -> u32 {
        match self.addressing {
            Addressing::Standard => ECU_PHYSICAL + u32::from(self.addr),
            Addressing::Extended => PHYSICAL_29 | u32::from(self.addr) << 8,
            Addressing::J1850 => u32::from_be_bytes([0, J1850_PHYSICAL, self.addr, TESTER]),
        }
    }

    /// Where its answers come from (how modules are usually named: "7E8", "18DAF110"; on
    /// J1850 the answer header, e.g. 0x6CF110).
    pub fn response_id(self) -> u32 {
        match self.addressing {
            Addressing::Standard => ECU_RESPONSE + u32::from(self.addr),
            Addressing::Extended => RESPONSE_29 | u32::from(self.addr),
            Addressing::J1850 => u32::from_be_bytes([0, J1850_PHYSICAL, TESTER, self.addr]),
        }
    }

    /// Where requests to it go, as written: "7E1", "18DA10F1", or a J1850 header "6C 10 F1".
    pub fn request_text(self) -> String {
        match self.addressing {
            Addressing::J1850 => format!("{J1850_PHYSICAL:02X} {:02X} {TESTER:02X}", self.addr),
            _ => id_text(self.request_id()),
        }
    }
}

/// An id as it is written: three hex digits for 11 bits, eight for 29.
pub fn id_text(id: u32) -> String {
    if isotp::is_extended(id) { format!("{id:08X}") } else { format!("{id:03X}") }
}

impl fmt::Display for Module {
    /// The answer id, e.g. `7E9` or `18DAF118`; a J1850 node as `J1850-10`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.addressing {
            Addressing::J1850 => write!(f, "J1850-{:02X}", self.addr),
            _ => f.write_str(&id_text(self.response_id())),
        }
    }
}
