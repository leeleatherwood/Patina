//! Bit-level signal codec: bit fields, scaled signals, message layouts and message sets.
//!
//! Bit numbering is big-endian ("Motorola forward"): a field starts at `byte`, bit `msb`
//! (7 = most significant), runs toward bit 0, then continues at bit 7 of the next byte.
//! In the notation used in reverse-engineering notes, `B3[3:0]` is `BitField::new(3, 3, 4)`
//! and `B1[3:0]:B2` is `BitField::new(1, 3, 12)`.
//!
//! Layouts are data: they are loaded from definition files at run time.

use crate::{CanFrame, Evidence, Sig, SignalValues};

/// A run of bits inside a frame's payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BitField {
    /// Byte holding the most significant bit.
    pub byte: u8,
    /// Position of the most significant bit within `byte` (7..=0).
    pub msb: u8,
    /// Length in bits (1..=32).
    pub len: u8,
}

impl BitField {
    pub const fn new(byte: u8, msb: u8, len: u8) -> Self {
        Self { byte, msb, len }
    }

    /// Largest raw value the field can hold.
    pub const fn max_raw(&self) -> u32 {
        if self.len >= 32 { u32::MAX } else { (1u32 << self.len) - 1 }
    }

    /// (byte, bit) positions from most to least significant.
    fn positions(&self) -> impl Iterator<Item = (usize, u8)> {
        let (mut b, mut m) = (self.byte as usize, self.msb);
        (0..self.len).map(move |_| {
            let p = (b, m);
            if m == 0 {
                b += 1;
                m = 7;
            } else {
                m -= 1;
            }
            p
        })
    }

    /// Index of the last byte the field touches.
    pub fn last_byte(&self) -> usize {
        self.positions().last().map_or(self.byte as usize, |(b, _)| b)
    }

    /// Read the raw value.
    pub fn extract(&self, data: &[u8]) -> u32 {
        self.positions().fold(0u32, |acc, (b, m)| (acc << 1) | u32::from((data[b] >> m) & 1))
    }

    /// Write the raw value (masked to the field width); other bits are untouched.
    pub fn insert(&self, data: &mut [u8], raw: u32) {
        let raw = raw & self.max_raw();
        for (i, (b, m)) in self.positions().enumerate() {
            let bit = (raw >> (u32::from(self.len) - 1 - i as u32)) & 1;
            if bit == 1 {
                data[b] |= 1 << m;
            } else {
                data[b] &= !(1 << m);
            }
        }
    }
}

/// A scaled signal inside a message: `physical = raw * scale + offset`.
#[derive(Debug, Clone, PartialEq)]
pub struct SignalSpec {
    pub name: String,
    pub sig: Sig,
    pub field: BitField,
    pub scale: f64,
    pub offset: f64,
    /// Raw value meaning "invalid / not available", if the protocol defines one.
    pub invalid_raw: Option<u32>,
    pub evidence: Evidence,
    pub note: String,
}

impl SignalSpec {
    /// An unscaled signal, graded [I] until said otherwise.
    pub fn new(name: impl Into<String>, sig: Sig, field: BitField) -> Self {
        Self { name: name.into(), sig, field, scale: 1.0, offset: 0.0, invalid_raw: None, evidence: Evidence::Inferred, note: String::new() }
    }

    pub fn scaled(mut self, scale: f64, offset: f64) -> Self {
        self.scale = scale;
        self.offset = offset;
        self
    }

    pub fn invalid(mut self, raw: u32) -> Self {
        self.invalid_raw = Some(raw);
        self
    }

    pub fn graded(mut self, evidence: Evidence, note: impl Into<String>) -> Self {
        self.evidence = evidence;
        self.note = note.into();
        self
    }

    /// Raw → physical; `None` for the invalid marker.
    pub fn raw_to_phys(&self, raw: u32) -> Option<f64> {
        if Some(raw) == self.invalid_raw { None } else { Some(f64::from(raw) * self.scale + self.offset) }
    }

    /// Physical → raw, rounded and clamped to the field. Never produces the invalid marker.
    pub fn phys_to_raw(&self, phys: f64) -> u32 {
        let max = self.field.max_raw();
        let r = ((phys - self.offset) / self.scale).round();
        let mut raw = if r.is_nan() || r <= 0.0 {
            0
        } else if r >= f64::from(max) {
            max
        } else {
            r as u32
        };
        if Some(raw) == self.invalid_raw {
            raw = if raw == 0 { 1 } else { raw - 1 };
        }
        raw
    }

    pub fn decode(&self, data: &[u8]) -> Option<f64> {
        self.raw_to_phys(self.field.extract(data))
    }

    /// Encode `phys`, or the invalid marker (0 if none is defined) when `phys` is `None`.
    pub fn encode(&self, data: &mut [u8], phys: Option<f64>) {
        let raw = match phys {
            Some(p) => self.phys_to_raw(p),
            None => self.invalid_raw.unwrap_or(0),
        };
        self.field.insert(data, raw);
    }
}

/// The layout of one CAN message.
#[derive(Debug, Clone, PartialEq)]
pub struct MessageSpec {
    pub id: u32,
    /// 29-bit identifier.
    pub extended: bool,
    pub name: String,
    /// Role of the sending controller ("ecm", "tcu", …), if known.
    pub sender: Option<String>,
    pub dlc: u8,
    pub period_ms: u64,
    pub signals: Vec<SignalSpec>,
    /// Rolling counter field, if any.
    pub counter: Option<BitField>,
    /// The byte holding a CRC-8 (SAE J1850: polynomial 0x1D, initial 0xFF, final xor 0xFF)
    /// over every byte before it, if the message carries one.
    pub crc8: Option<u8>,
    /// Bytes answering bytes of messages its sender hears.
    pub answers: Vec<Answer>,
    /// The bytes it carries outside its signals and counter (zeros where not given): what a
    /// simulated sender puts there.
    pub data: Vec<u8>,
    pub evidence: Evidence,
    pub note: String,
}

/// A byte of a message that answers a byte of another message its sender hears: one
/// controller checking another by challenge and response, or a module reporting back what it
/// was told.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Answer {
    /// The message heard.
    pub id: u32,
    /// Its byte answered.
    pub byte: u8,
    /// This message's byte holding the answer.
    pub at: u8,
    /// The answer is the byte's complement (else the byte itself).
    pub complement: bool,
}

impl Answer {
    /// The answer to `heard`.
    pub fn to(&self, heard: u8) -> u8 {
        if self.complement { !heard } else { heard }
    }
}

/// A decoded message.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Decoded {
    pub values: SignalValues,
    pub counter: Option<u8>,
    /// Whether the CRC byte holds, for a message that has one.
    pub crc_ok: Option<bool>,
}

/// CRC-8 SAE J1850: polynomial 0x1D, initial value 0xFF, no reflection, final xor 0xFF.
pub fn crc8_j1850(bytes: &[u8]) -> u8 {
    let mut crc = 0xFFu8;
    for &b in bytes {
        crc ^= b;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 { (crc << 1) ^ 0x1D } else { crc << 1 };
        }
    }
    crc ^ 0xFF
}

impl MessageSpec {
    pub fn signal(&self, sig: Sig) -> Option<&SignalSpec> {
        self.signals.iter().find(|s| s.sig == sig)
    }

    /// Whether `frame` carries this message.
    pub fn matches(&self, frame: &CanFrame) -> bool {
        frame.id == self.id && frame.extended == self.extended && !frame.rtr
    }

    /// Build a frame. Signals missing from `values` are sent as their invalid marker.
    pub fn encode(&self, values: &SignalValues, counter: u8) -> CanFrame {
        let mut frame = CanFrame::zeroed(self.id, self.dlc);
        frame.extended = self.extended;
        for (d, b) in frame.data.iter_mut().zip(self.data.iter().take(usize::from(self.dlc))) {
            *d = *b;
        }
        for s in &self.signals {
            s.encode(&mut frame.data, values.get(&s.sig).copied());
        }
        if let Some(c) = self.counter {
            c.insert(&mut frame.data, u32::from(counter));
        }
        if let Some(k) = self.crc8 {
            let k = usize::from(k);
            frame.data[k] = crc8_j1850(&frame.data[..k]);
        }
        frame
    }

    /// Decode a frame. Shorter frames decode as if zero-padded.
    pub fn decode(&self, frame: &CanFrame) -> Decoded {
        let mut values = SignalValues::new();
        for s in &self.signals {
            if let Some(v) = s.decode(&frame.data) {
                values.insert(s.sig, v);
            }
        }
        Decoded {
            values,
            counter: self.counter.map(|c| c.extract(&frame.data) as u8),
            crc_ok: self.crc8.map(|k| {
                let k = usize::from(k);
                frame.data.len() > k && frame.data[k] == crc8_j1850(&frame.data[..k])
            }),
        }
    }

    /// Check the identifier range, that every field fits the DLC and that none overlap.
    pub fn validate(&self) -> Result<(), String> {
        if self.dlc > 8 {
            return Err(format!("{}: DLC {} > 8", self.name, self.dlc));
        }
        let max_id = if self.extended { crate::can::MAX_EXTENDED_ID } else { crate::can::MAX_STANDARD_ID };
        if self.id > max_id {
            return Err(format!("{}: ID {:#X} out of range", self.name, self.id));
        }
        if self.data.len() > usize::from(self.dlc) {
            return Err(format!("{}: {} data bytes for DLC {}", self.name, self.data.len(), self.dlc));
        }
        let fields = self
            .signals
            .iter()
            .map(|s| (s.name.as_str(), s.field))
            .chain(self.counter.map(|c| ("counter", c)))
            .chain(self.crc8.map(|k| ("crc8", BitField::new(k, 7, 8))))
            .chain(self.answers.iter().map(|a| ("answer", BitField::new(a.at, 7, 8))));
        if let Some(a) = self.answers.iter().find(|a| a.byte > 7) {
            return Err(format!("{}: answer: byte {} of a CAN message", self.name, a.byte));
        }
        let mut used = 0u64;
        for (name, f) in fields {
            if f.len == 0 || f.len > 32 || f.msb > 7 {
                return Err(format!("{}: field {name} is malformed: {f:?}", self.name));
            }
            if f.last_byte() >= self.dlc as usize {
                return Err(format!("{}: field {name} runs past DLC {}", self.name, self.dlc));
            }
            for (b, m) in f.positions() {
                let bit = 1u64 << (b * 8 + m as usize);
                if used & bit != 0 {
                    return Err(format!("{}: field {name} overlaps another at byte {b} bit {m}", self.name));
                }
                used |= bit;
            }
        }
        Ok(())
    }
}

/// The messages a group of controllers exchange on one bus (one protocol family).
#[derive(Debug, Clone, PartialEq)]
pub struct MessageSet {
    pub id: String,
    pub name: String,
    pub bitrate: u32,
    pub messages: Vec<MessageSpec>,
    pub note: String,
}

impl MessageSet {
    pub fn by_name(&self, name: &str) -> Option<&MessageSpec> {
        self.messages.iter().find(|m| m.name == name)
    }

    /// The message a frame carries, if this set defines it.
    pub fn for_frame(&self, frame: &CanFrame) -> Option<&MessageSpec> {
        self.messages.iter().find(|m| m.matches(frame))
    }

    /// Validate every message, and that names and identifiers are unique.
    pub fn validate(&self) -> Result<(), String> {
        for (i, m) in self.messages.iter().enumerate() {
            m.validate().map_err(|e| format!("{}: {e}", self.id))?;
            for other in &self.messages[..i] {
                if other.name == m.name {
                    return Err(format!("{}: message name {} used twice", self.id, m.name));
                }
                if other.id == m.id && other.extended == m.extended {
                    return Err(format!("{}: {} and {} share ID {:#X}", self.id, other.name, m.name, m.id));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nibbles() {
        let data = [0, 0, 0, 0x43, 0, 0, 0, 0];
        assert_eq!(BitField::new(3, 7, 4).extract(&data), 4);
        assert_eq!(BitField::new(3, 3, 4).extract(&data), 3);
    }

    #[test]
    fn twelve_bit_fields_across_bytes() {
        let data = [0xAB, 0xCD, 0xEF, 0, 0, 0, 0, 0];
        assert_eq!(BitField::new(0, 7, 12).extract(&data), 0xABC);
        assert_eq!(BitField::new(1, 3, 12).extract(&data), 0xDEF);
    }

    #[test]
    fn ten_bit_field() {
        let data = [0, 0, 0, 0, 0, 0xFF, 0xC0, 0];
        assert_eq!(BitField::new(5, 7, 10).extract(&data), 1023);
    }

    #[test]
    fn insert_round_trips_and_preserves_neighbours() {
        let f = BitField::new(1, 3, 12);
        let mut data = [0xFF; 8];
        for raw in [0u32, 1, 0x555, 0xAAA, 0xFFF] {
            f.insert(&mut data, raw);
            assert_eq!(f.extract(&data), raw);
            assert_eq!(data[1] >> 4, 0xF, "high nibble of byte 1 untouched");
            assert_eq!(data[0], 0xFF);
            assert_eq!(data[3], 0xFF);
        }
    }

    fn tq() -> SignalSpec {
        SignalSpec::new("torque", Sig::EngineTorqueActual, BitField::new(2, 7, 12)).scaled(0.5, -400.0).invalid(0xFFF).graded(Evidence::Observed, "")
    }

    fn message(signals: Vec<SignalSpec>, dlc: u8) -> MessageSpec {
        MessageSpec {
            id: 1,
            extended: false,
            name: "T".into(),
            sender: None,
            dlc,
            period_ms: 10,
            signals,
            counter: None,
            crc8: None,
            answers: Vec::new(),
            data: Vec::new(),
            evidence: Evidence::Inferred,
            note: String::new(),
        }
    }

    #[test]
    fn fixed_bytes_fill_what_signals_leave() {
        let mut m = message(vec![], 4);
        m.data = vec![0x11, 0x22, 0x33, 0x44];
        m.counter = Some(BitField::new(3, 3, 4));
        let f = m.encode(&SignalValues::new(), 5);
        assert_eq!(&f.data[..4], &[0x11, 0x22, 0x33, 0x45]);
        m.data = vec![0; 5];
        assert!(m.validate().is_err());
    }

    #[test]
    fn crc8_j1850_matches_the_standard_check_value() {
        // SAE J1850 CRC-8's check value over "123456789".
        assert_eq!(crc8_j1850(b"123456789"), 0x4B);
        let mut m = message(vec![], 8);
        m.counter = Some(BitField::new(6, 7, 4));
        m.crc8 = Some(7);
        let f = m.encode(&SignalValues::new(), 9);
        assert_eq!(f.data[7], crc8_j1850(&f.data[..7]));
        assert_eq!(m.decode(&f).crc_ok, Some(true));
        let mut bad = f;
        bad.data[0] ^= 1;
        assert_eq!(m.decode(&bad).crc_ok, Some(false));
        m.crc8 = Some(6);
        assert!(m.validate().is_err(), "the CRC byte overlaps the counter");
    }

    #[test]
    fn scaled_signal() {
        let tq = tq();
        let mut data = [0u8; 8];
        tq.encode(&mut data, Some(283.5));
        assert_eq!(tq.field.extract(&data), 1367);
        assert_eq!(tq.decode(&data), Some(283.5));
        tq.encode(&mut data, None);
        assert_eq!(tq.decode(&data), None, "invalid marker decodes to None");
        assert_eq!(tq.phys_to_raw(10_000.0), 0xFFE, "clamps below the invalid marker");
    }

    #[test]
    fn validate_catches_overlap_and_dlc() {
        let x = SignalSpec::new("x", Sig::EngineSpeed, BitField::new(3, 5, 4));
        let err = message(vec![tq(), x], 8).validate().unwrap_err();
        assert!(err.contains("overlaps"), "{err}");
        assert!(message(vec![tq()], 8).validate().is_ok());
        let err = message(vec![tq()], 3).validate().unwrap_err();
        assert!(err.contains("past DLC"), "{err}");
    }

    #[test]
    fn message_set_rejects_duplicates_and_matches_frames() {
        let mut set =
            MessageSet { id: "s".into(), name: "s".into(), bitrate: 500_000, messages: vec![message(vec![], 8), message(vec![], 8)], note: String::new() };
        assert!(set.validate().unwrap_err().contains("twice"));
        set.messages[1].name = "U".into();
        assert!(set.validate().unwrap_err().contains("share ID"));
        set.messages[1].id = 2;
        assert!(set.validate().is_ok());
        let f = CanFrame::new(2, &[]);
        assert_eq!(set.for_frame(&f).map(|m| m.name.as_str()), Some("U"));
        let ext = CanFrame::new_extended(2, &[]);
        assert!(set.for_frame(&ext).is_none(), "29-bit 0x2 is a different message");
    }
}
