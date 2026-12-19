//! Diagnostic trouble codes: decoding the two-byte packed form the ECU returns into the
//! familiar `P0603` string. What a code means is data: `patina_defs::Library::describe_dtc`.

/// A decoded trouble code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dtc {
    /// The code, e.g. "P0603".
    pub code: String,
    /// The raw two bytes packed big-endian.
    pub raw: u16,
}

impl Dtc {
    /// Decode the two-byte packed DTC (as returned by modes 03 / 07 / 0A).
    pub fn from_bytes(hi: u8, lo: u8) -> Dtc {
        let raw = u16::from_be_bytes([hi, lo]);
        Dtc { code: patina_core::dtc::text(raw), raw }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_packed_codes() {
        assert_eq!(Dtc::from_bytes(0x06, 0x03).code, "P0603");
        assert_eq!(Dtc::from_bytes(0x06, 0x05).code, "P0605");
        assert_eq!(Dtc::from_bytes(0x01, 0x01).code, "P0101");
        // Category bits: 01 -> C, 10 -> B, 11 -> U.
        assert_eq!(Dtc::from_bytes(0x43, 0x21).code, "C0321");
        assert_eq!(Dtc::from_bytes(0xC1, 0x55).code, "U0155");
    }
}
