//! Classic CAN frames.

use std::fmt;

/// Largest 11-bit (standard) identifier.
pub const MAX_STANDARD_ID: u32 = 0x7FF;
/// Largest 29-bit (extended) identifier.
pub const MAX_EXTENDED_ID: u32 = 0x1FFF_FFFF;

/// A classic CAN frame (11- or 29-bit ID, up to 8 data bytes).
///
/// `data` is always 8 bytes long; bytes past `len` are zero. Receivers that read past `len`
/// therefore see zeros, which matches how many ECU receive mailboxes behave. For a remote
/// frame (`rtr`), `len` is the requested length and the data bytes are zero.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct CanFrame {
    pub id: u32,
    /// 29-bit identifier (GMLAN, J1939, many diagnostic IDs) rather than 11-bit.
    pub extended: bool,
    /// Remote transmission request.
    pub rtr: bool,
    pub len: u8,
    pub data: [u8; 8],
}

impl CanFrame {
    /// A standard (11-bit) data frame carrying `payload` (at most 8 bytes).
    pub fn new(id: u32, payload: &[u8]) -> Self {
        assert!(id <= MAX_STANDARD_ID, "standard CAN ID is 11 bits, got {id:#X}");
        Self::build(id, false, payload)
    }

    /// An extended (29-bit) data frame.
    pub fn new_extended(id: u32, payload: &[u8]) -> Self {
        assert!(id <= MAX_EXTENDED_ID, "extended CAN ID is 29 bits, got {id:#X}");
        Self::build(id, true, payload)
    }

    /// A remote frame requesting `len` bytes.
    pub fn remote(id: u32, extended: bool, len: u8) -> Self {
        let mut f = Self::zeroed(id, len);
        f.extended = extended;
        f.rtr = true;
        f
    }

    fn build(id: u32, extended: bool, payload: &[u8]) -> Self {
        assert!(payload.len() <= 8, "classic CAN payload is at most 8 bytes");
        let mut data = [0u8; 8];
        data[..payload.len()].copy_from_slice(payload);
        Self { id, extended, rtr: false, len: payload.len() as u8, data }
    }

    /// An all-zero standard data frame of `len` bytes.
    pub fn zeroed(id: u32, len: u8) -> Self {
        assert!(len <= 8, "classic CAN payload is at most 8 bytes");
        Self { id, extended: id > MAX_STANDARD_ID, rtr: false, len, data: [0; 8] }
    }

    /// The bytes actually on the wire (empty for a remote frame).
    pub fn payload(&self) -> &[u8] {
        if self.rtr { &[] } else { &self.data[..self.len as usize] }
    }
}

/// candump-style `ID#DATA`: `174#FFE71C43`, extended IDs as 8 digits, remote frames as
/// `ID#R` (plus the length when non-zero, e.g. `7DF#R8`).
impl fmt::Display for CanFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.extended {
            write!(f, "{:08X}#", self.id)?;
        } else {
            write!(f, "{:03X}#", self.id)?;
        }
        if self.rtr {
            write!(f, "R")?;
            if self.len > 0 {
                write!(f, "{}", self.len)?;
            }
            return Ok(());
        }
        for b in self.payload() {
            write!(f, "{b:02X}")?;
        }
        Ok(())
    }
}

/// Reads the candump style [`Display`](fmt::Display) writes: `174#FFE71C43`, an 8-digit
/// identifier as extended, `ID#R` (with an optional length) as a remote frame.
impl std::str::FromStr for CanFrame {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let (id, data) = s.split_once('#').ok_or_else(|| format!("{s}: not ID#DATA"))?;
        let extended = id.len() > 3;
        let id = u32::from_str_radix(id, 16).map_err(|_| format!("{s}: identifier not hex"))?;
        if id > if extended { MAX_EXTENDED_ID } else { MAX_STANDARD_ID } {
            return Err(format!("{s}: identifier out of range"));
        }
        if let Some(len) = data.strip_prefix('R') {
            let len = if len.is_empty() { 0 } else { len.parse::<u8>().map_err(|_| format!("{s}: remote length"))? };
            if len > 8 {
                return Err(format!("{s}: remote length above 8"));
            }
            return Ok(Self::remote(id, extended, len));
        }
        let bytes = crate::hex::parse(data).map_err(|e| format!("{s}: {e}"))?;
        if bytes.len() > 8 {
            return Err(format!("{s}: more than 8 data bytes"));
        }
        Ok(Self::build(id, extended, &bytes))
    }
}

/// The frames of a candump log (`candump -l`: `(1797645918.199421) can0 1F9#0000000000000080`
/// a line), with each one's time in seconds as the log gives it. Blank lines are skipped; a
/// line that is not a frame is an error naming its number.
pub fn read_candump(text: &str) -> Result<Vec<(f64, CanFrame)>, String> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let mut parts = line.split_whitespace();
        let Some(time) = parts.next() else { continue };
        let what = || format!("line {}: not a candump log line ((time) interface ID#DATA)", n + 1);
        let time: f64 = time.strip_prefix('(').and_then(|t| t.strip_suffix(')')).and_then(|t| t.parse().ok()).ok_or_else(what)?;
        let frame = parts.nth(1).ok_or_else(what)?.parse::<CanFrame>().map_err(|e| format!("line {}: {e}", n + 1))?;
        out.push((time, frame));
    }
    Ok(out)
}

impl fmt::Debug for CanFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CanFrame({self})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_is_candump_style() {
        let f = CanFrame::new(0x174, &[0xFF, 0xE7, 0x1C, 0x43]);
        assert_eq!(f.to_string(), "174#FFE71C43");
        assert_eq!(f.payload().len(), 4);
        assert_eq!(f.data[4..], [0, 0, 0, 0]);
    }

    #[test]
    fn extended_and_remote() {
        let e = CanFrame::new_extended(0x18DA_F110, &[0x02, 0x10, 0x03]);
        assert_eq!(e.to_string(), "18DAF110#021003");
        let r = CanFrame::remote(0x7DF, false, 8);
        assert_eq!(r.to_string(), "7DF#R8");
        assert!(r.payload().is_empty());
    }

    #[test]
    fn parses_what_it_writes() {
        for f in [
            CanFrame::new(0x174, &[0xFF, 0xE7, 0x1C, 0x43]),
            CanFrame::new(0x6E2, &[]),
            CanFrame::new_extended(0x18DA_F110, &[0x02, 0x10, 0x03]),
            CanFrame::remote(0x7DF, false, 8),
        ] {
            assert_eq!(f.to_string().parse::<CanFrame>(), Ok(f));
        }
        assert!("800#00".parse::<CanFrame>().is_err());
        assert!("174#001122334455667788".parse::<CanFrame>().is_err());
    }

    #[test]
    fn reads_a_candump_log() {
        let log = "(1797645918.199421) can0 1F9#0000000000000080\n\n(1797645918.205334) can0 174#FFEFFEAA\n";
        let frames = read_candump(log).unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[1].1, CanFrame::new(0x174, &[0xFF, 0xEF, 0xFE, 0xAA]));
        assert!((frames[1].0 - 1_797_645_918.205_334).abs() < 1e-6);
        assert_eq!(read_candump("hello").unwrap_err(), "line 1: not a candump log line ((time) interface ID#DATA)");
    }

    #[test]
    #[should_panic(expected = "11 bits")]
    fn standard_id_is_checked() {
        CanFrame::new(0x800, &[]);
    }
}
