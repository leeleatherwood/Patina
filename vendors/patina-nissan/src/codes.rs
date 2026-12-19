//! Encodings of the Nissan legacy powertrain protocol that are logic rather than layout.

use patina_core::{MessageSet, MessageSpec, Sig, SignalSpec};

/// Message names the legacy behaviours expect in their message set.
pub mod msg {
    /// The TCU's gear message (0x174): target and engaged gear. [O]
    pub const TCU_GEAR: &str = "TCU_GEAR";
    /// The TCU's speeds message (0x176): output-shaft and turbine speed. [O]
    pub const TCU_SPEEDS: &str = "TCU_SPEEDS";
    /// The TCU's shift message (0x177): torque reduction and shift type. [O]
    pub const TCU_SHIFT: &str = "TCU_SHIFT";
    /// The TCU's status message (0x560): identification pages [O] and fluid temperature [I];
    /// its loss sets U0101 [O].
    pub const TCU_STATUS: &str = "TCU_STATUS";
    /// The ECM's torque message (0x180): actual and demanded torque, filtered pedal. [O]
    pub const ECM_TORQUE: &str = "ECM_TORQUE";
    /// The ECM's pedal message (0x160): demanded torque, pedal and its complement [O], a
    /// near-actual torque [I].
    pub const ECM_PEDAL: &str = "ECM_PEDAL";
    /// The ECM's engine message (0x1F9): engine speed. [O]
    pub const ECM_ENGINE: &str = "ECM_ENGINE";
}

/// 0x177 shift-type code for "no shift". [O]
pub const SHIFT_NONE: u8 = 0xF;
/// First identification page in 0x560 (calibration ID 0x10–0x15, CVN 0x16–0x17). [O]
pub const IDENT_FIRST_PAGE: u8 = 0x10;
/// Last identification page in 0x560: the CVN's low byte. [O]
pub const IDENT_LAST_PAGE: u8 = 0x17;

/// 0x177 shift-type code. Observed: 0 = 1→2, 1 = 2→3, 2 = 3→4, 3 = 4→5, 9 = 4→3,
/// 13 = 5→4 [O]. Upshifts beyond 4→5 continue the pattern (n→n+1 = n−1) [I]; other
/// downshifts are unknown and sent as 0xE [I].
pub fn shift_type_code(from: u8, to: u8) -> u8 {
    if from >= 1 && from.checked_add(1) == Some(to) {
        return (from - 1).min(0xE);
    }
    match (from, to) {
        (4, 3) => 9,
        (5, 4) => 13,
        _ => 0xE,
    }
}

/// Identification byte for a 0x560 page: calibration ID (6 ASCII bytes) then CVN. [O]
pub fn ident_byte(cal_id: &[u8; 6], cvn: u16, page: u8) -> u8 {
    match page {
        0x10..=0x15 => cal_id[(page - 0x10) as usize],
        0x16 => (cvn >> 8) as u8,
        0x17 => cvn as u8,
        _ => 0,
    }
}

/// A required message from the set.
pub fn message(set: &MessageSet, name: &str) -> Result<MessageSpec, String> {
    set.by_name(name).cloned().ok_or_else(|| format!("message set {} has no {name}", set.id))
}

/// A required signal of a message.
pub fn signal(m: &MessageSpec, sig: Sig) -> Result<SignalSpec, String> {
    m.signal(sig).cloned().ok_or_else(|| format!("{} has no {sig} signal", m.name))
}

/// The 0x160 pedal integrity pair: complement raw = field max − pedal raw. [O]
#[derive(Debug, Clone)]
pub struct PedalPair {
    pedal: SignalSpec,
    complement: SignalSpec,
}

impl PedalPair {
    /// The pair in `m`; an error when it lacks the pedal or its complement signal.
    pub fn from_message(m: &MessageSpec) -> Result<Self, String> {
        Ok(Self { pedal: signal(m, Sig::PedalPosition)?, complement: signal(m, Sig::PedalPositionComplement)? })
    }

    /// The complement value to send for `pedal_pct`.
    pub fn complement(&self, pedal_pct: f64) -> f64 {
        let raw = self.pedal.phys_to_raw(pedal_pct);
        let comp = self.complement.field.max_raw() - raw;
        self.complement.raw_to_phys(comp).unwrap_or(0.0)
    }

    /// Whether a decoded pair passes the integrity check.
    pub fn ok(&self, pedal_pct: f64, complement_pct: f64) -> bool {
        self.pedal.phys_to_raw(pedal_pct) + self.complement.phys_to_raw(complement_pct) == self.complement.field.max_raw()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_types() {
        assert_eq!(shift_type_code(1, 2), 0);
        assert_eq!(shift_type_code(4, 5), 3);
        assert_eq!(shift_type_code(8, 9), 7);
        assert_eq!(shift_type_code(4, 3), 9);
        assert_eq!(shift_type_code(5, 4), 13);
        assert_eq!(shift_type_code(9, 8), 0xE);
    }

    #[test]
    fn ident_pages() {
        let cal = *b"ABCDEF";
        assert_eq!(ident_byte(&cal, 0xBEEF, 0x10), b'A');
        assert_eq!(ident_byte(&cal, 0xBEEF, 0x15), b'F');
        assert_eq!(ident_byte(&cal, 0xBEEF, 0x16), 0xBE);
        assert_eq!(ident_byte(&cal, 0xBEEF, 0x17), 0xEF);
        assert_eq!(ident_byte(&cal, 0xBEEF, 0x20), 0);
    }
}
