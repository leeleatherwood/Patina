//! Trouble codes in their two-byte form (SAE J2012): the top two bits the system (P, C, B,
//! U), then the first digit (0-3) and three hex digits.

const SYSTEMS: [char; 4] = ['P', 'C', 'B', 'U'];

/// A two-byte code as text: 0x0455 → "P0455", 0xC100 → "U0100".
pub fn text(word: u16) -> String {
    format!("{}{:01X}{:03X}", SYSTEMS[usize::from(word >> 14)], (word >> 12) & 3, word & 0xfff)
}

/// A code's two bytes: "P0700" → 0x0700, "U0100" → 0xC100; `None` if it is not one.
pub fn word(code: &str) -> Option<u16> {
    let c = code.trim();
    let system = c.chars().next().and_then(|s| SYSTEMS.iter().position(|x| x.eq_ignore_ascii_case(&s)))?;
    let digits = c.get(1..).filter(|d| d.len() == 4)?;
    let n = u16::from_str_radix(digits, 16).ok().filter(|&n| n <= 0x3fff)?;
    Some((system as u16) << 14 | n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip() {
        for (w, t) in [(0x0455, "P0455"), (0xC100, "U0100"), (0x5234, "C1234"), (0x0700, "P0700")] {
            assert_eq!(text(w), t);
            assert_eq!(word(t), Some(w));
        }
        assert_eq!(word("lost"), None);
        assert_eq!(word("P4000"), None);
    }
}
