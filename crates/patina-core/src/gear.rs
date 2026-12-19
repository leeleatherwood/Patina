//! Gears: how a controller encodes them on the bus, and the virtual-gear reporting rule.

use std::fmt;

/// Gear state as a controller interprets it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GearState {
    ParkNeutral,
    Reverse,
    Forward(u8),
}

impl GearState {
    /// The forward gear number, if any.
    pub fn forward(self) -> Option<u8> {
        match self {
            GearState::Forward(n) => Some(n),
            _ => None,
        }
    }
}

impl fmt::Display for GearState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GearState::ParkNeutral => f.write_str("P/N"),
            GearState::Reverse => f.write_str("R"),
            GearState::Forward(n) => write!(f, "{n}"),
        }
    }
}

/// How a controller maps gear codes on the bus to gears. Forward gear *n* is code *n*.
///
/// This is part of a controller's capability profile: an ECM's coding says which codes it
/// understands and what it makes of the rest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GearCoding {
    /// Codes meaning park / neutral; the first is the one sent.
    pub park_neutral: Vec<u8>,
    /// Codes meaning reverse; the first is the one sent.
    pub reverse: Vec<u8>,
    /// Highest forward gear the controller understands.
    pub forward_max: u8,
    /// What any other code is read as.
    pub unknown_as: GearState,
}

impl GearCoding {
    /// Whether `code` is one the controller handles as intended.
    pub fn is_known(&self, code: u8) -> bool {
        self.park_neutral.contains(&code) || self.reverse.contains(&code) || (1..=self.forward_max).contains(&code)
    }

    /// How the controller reads `code`. P/N and reverse codes win over forward numbers.
    pub fn decode(&self, code: u8) -> GearState {
        if self.park_neutral.contains(&code) {
            GearState::ParkNeutral
        } else if self.reverse.contains(&code) {
            GearState::Reverse
        } else if (1..=self.forward_max).contains(&code) {
            GearState::Forward(code)
        } else {
            self.unknown_as
        }
    }

    /// The code a sender puts on the bus. Forward gears are sent as their number even when
    /// beyond `forward_max` (that is what "reporting true gears" means).
    pub fn encode(&self, gear: GearState) -> u8 {
        match gear {
            GearState::ParkNeutral => self.park_neutral.first().copied().unwrap_or(0),
            GearState::Reverse => self.reverse.first().copied().unwrap_or(0),
            GearState::Forward(n) => n,
        }
    }

    /// Check the coding is self-consistent.
    pub fn validate(&self) -> Result<(), String> {
        if self.park_neutral.is_empty() || self.reverse.is_empty() {
            return Err("gear coding needs at least one P/N code and one reverse code".into());
        }
        if self.forward_max == 0 {
            return Err("gear coding needs forward_max ≥ 1".into());
        }
        Ok(())
    }
}

/// How a transmission controller reports gears to an engine controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GearReport {
    /// Send the real gear number.
    True,
    /// Report gears above `cap` as `cap`; during an upshift at or above `cap`, report
    /// `cap → cap+1` so an ECM whose torque cut opens only on upshifts still applies it.
    /// The receiving ECM must understand `cap + 1`.
    Virtual { cap: u8 },
}

impl GearReport {
    /// The (target, engaged) forward gears to report for real (target, engaged) gears.
    pub fn report(self, target: u8, engaged: u8) -> (u8, u8) {
        match self {
            GearReport::True => (target, engaged),
            GearReport::Virtual { cap } => {
                let (rt, re) = (target.min(cap), engaged.min(cap));
                if target > engaged && rt == re { (re + 1, re) } else { (rt, re) }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nissan_ecm() -> GearCoding {
        GearCoding { park_neutral: vec![0, 10], reverse: vec![9], forward_max: 7, unknown_as: GearState::Forward(1) }
    }

    #[test]
    fn decoding_with_fallback() {
        let c = nissan_ecm();
        assert_eq!(c.decode(5), GearState::Forward(5));
        assert_eq!(c.decode(8), GearState::Forward(1));
        assert_eq!(c.decode(9), GearState::Reverse);
        assert_eq!(c.decode(10), GearState::ParkNeutral);
        assert!(!c.is_known(8) && c.is_known(7) && c.is_known(10));
        assert_eq!(c.encode(GearState::Forward(9)), 9, "true reporting");
        assert_eq!(c.encode(GearState::ParkNeutral), 0);
        assert!(c.validate().is_ok());
    }

    #[test]
    fn virtual_report_caps_gears_and_keeps_upshifts_visible() {
        let v = GearReport::Virtual { cap: 5 };
        assert_eq!(v.report(4, 3), (4, 3), "below the cap: unchanged");
        assert_eq!(v.report(6, 5), (6, 5));
        assert_eq!(v.report(8, 7), (6, 5), "above the cap: shown as 5→6");
        assert_eq!(v.report(9, 9), (5, 5));
        assert_eq!(v.report(6, 7), (5, 5), "downshift above the cap: no shift shown");
        assert_eq!(v.report(5, 6), (5, 5));
        assert_eq!(v.report(4, 5), (4, 5));
        assert_eq!(GearReport::True.report(9, 8), (9, 8));
    }
}
