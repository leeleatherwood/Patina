//! Evidence grades. Every controller fact in Patina carries one.

use std::{fmt, str::FromStr};

/// How a fact is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Evidence {
    /// [M] Factory documentation (service manual, wiring diagram).
    Manual,
    /// [O] Observed: bus capture, bench read, RAM diff, disassembly read by hand.
    Observed,
    /// [I] Inferred from other facts; not directly observed.
    Inferred,
    /// [D] Derived: computed from other facts.
    Derived,
    /// [W] Web source, not independently verified.
    Web,
}

impl Evidence {
    /// The one-letter code used in the docs: M, O, I, D, W.
    pub const fn code(self) -> char {
        match self {
            Evidence::Manual => 'M',
            Evidence::Observed => 'O',
            Evidence::Inferred => 'I',
            Evidence::Derived => 'D',
            Evidence::Web => 'W',
        }
    }
}

impl fmt::Display for Evidence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}]", self.code())
    }
}

/// Parses the one-letter code: `M`, `O`, `I`, `D` or `W`.
impl FromStr for Evidence {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s {
            "M" => Evidence::Manual,
            "O" => Evidence::Observed,
            "I" => Evidence::Inferred,
            "D" => Evidence::Derived,
            "W" => Evidence::Web,
            _ => return Err(format!("unknown evidence grade '{s}' (use M, O, I, D or W)")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_one_letter_codes() {
        assert_eq!("O".parse::<Evidence>().unwrap(), Evidence::Observed);
        assert_eq!("I".parse::<Evidence>().unwrap(), Evidence::Inferred);
        assert!("X".parse::<Evidence>().is_err());
        assert!("Manual".parse::<Evidence>().is_err());
    }
}
