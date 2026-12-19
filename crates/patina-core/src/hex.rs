//! Bytes as hex text, and back.

/// Bytes for reading, `"01 0D A0"`.
pub fn spaced(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ")
}

/// Bytes for writing down and reading back (definitions, tool arguments), `"010da0"`.
pub fn compact(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Hex text, two digits a byte; white space between them is ignored. Empty text is no bytes.
pub fn parse(text: &str) -> Result<Vec<u8>, String> {
    let digits: Vec<u8> = text.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
    if !digits.len().is_multiple_of(2) {
        return Err(format!("'{text}': an odd number of hex digits"));
    }
    digits
        .chunks(2)
        .map(|d| std::str::from_utf8(d).ok().and_then(|s| u8::from_str_radix(s, 16).ok()).ok_or_else(|| format!("'{text}' is not hex text")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let b = [0x01, 0x0d, 0xa0];
        assert_eq!(spaced(&b), "01 0D A0");
        assert_eq!(compact(&b), "010da0");
        assert_eq!(parse("01 0D a0").unwrap(), b);
        assert_eq!(parse(&compact(&b)).unwrap(), b);
        assert!(parse("010").is_err());
        assert!(parse("0g").is_err());
        assert_eq!(parse("").unwrap(), Vec::<u8>::new());
    }
}
