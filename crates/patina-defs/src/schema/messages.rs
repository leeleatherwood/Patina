//! Message sets: the CAN message and signal layouts a controller sends and reads.

use patina_core::{Answer, BitField, MessageSet, MessageSpec, Sig, SignalSpec};
use serde::Deserialize;

use super::{RawField, evidence, parse};

/// Hex text, spaces allowed, to bytes.
fn hex_bytes(text: &str) -> Result<Vec<u8>, String> {
    let digits: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if !digits.len().is_multiple_of(2) {
        return Err(format!("odd number of hex digits in '{text}'"));
    }
    (0..digits.len()).step_by(2).map(|i| u8::from_str_radix(&digits[i..i + 2], 16).map_err(|_| format!("not hex: '{text}'"))).collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMessageSet {
    name: String,
    bitrate: u32,
    #[serde(default)]
    note: String,
    #[serde(default)]
    sources: Vec<String>,
    #[serde(rename = "message", default)]
    messages: Vec<RawMessage>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMessage {
    name: String,
    id: u32,
    #[serde(default)]
    extended: bool,
    sender: Option<String>,
    dlc: u8,
    period_ms: u64,
    evidence: String,
    #[serde(default)]
    note: String,
    counter: Option<RawField>,
    /// The byte holding a CRC-8 SAE J1850 over the bytes before it.
    crc8: Option<u8>,
    /// Bytes answering bytes of messages the sender hears.
    #[serde(default)]
    answers: Vec<RawAnswer>,
    /// Bytes outside the signals, as hex text ("00 80 00 ..."), for a simulated sender.
    data: Option<String>,
    #[serde(rename = "signal", default)]
    signals: Vec<RawSignal>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAnswer {
    id: u32,
    byte: u8,
    at: u8,
    complement: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSignal {
    name: String,
    sig: String,
    byte: u8,
    msb: u8,
    len: u8,
    #[serde(default = "one")]
    scale: f64,
    #[serde(default)]
    offset: f64,
    invalid: Option<u32>,
    evidence: String,
    #[serde(default)]
    note: String,
}

fn one() -> f64 {
    1.0
}

pub(crate) fn parse_message_set(id: &str, text: &str) -> Result<MessageSet, String> {
    let raw: RawMessageSet = parse(text)?;
    let mut messages = Vec::new();
    for m in raw.messages {
        let mut signals = Vec::new();
        for s in m.signals {
            let sig: Sig = s.sig.parse().map_err(|e| format!("{}.{}: {e}", m.name, s.name))?;
            let mut spec = SignalSpec::new(&s.name, sig, BitField::new(s.byte, s.msb, s.len))
                .scaled(s.scale, s.offset)
                .graded(evidence(&s.evidence).map_err(|e| format!("{}.{}: {e}", m.name, s.name))?, s.note);
            if let Some(i) = s.invalid {
                spec = spec.invalid(i);
            }
            if spec.scale == 0.0 {
                return Err(format!("{}.{}: scale must not be 0", m.name, s.name));
            }
            signals.push(spec);
        }
        let data = match &m.data {
            Some(d) => hex_bytes(d).map_err(|e| format!("{}: data: {e}", m.name))?,
            None => Vec::new(),
        };
        messages.push(MessageSpec {
            id: m.id,
            extended: m.extended,
            evidence: evidence(&m.evidence).map_err(|e| format!("{}: {e}", m.name))?,
            name: m.name,
            sender: m.sender,
            dlc: m.dlc,
            period_ms: m.period_ms,
            signals,
            counter: m.counter.as_ref().map(RawField::field),
            crc8: m.crc8,
            answers: m.answers.iter().map(|a| Answer { id: a.id, byte: a.byte, at: a.at, complement: a.complement }).collect(),
            data,
            note: m.note,
        });
    }
    let mut note = raw.note;
    if !raw.sources.is_empty() {
        if !note.is_empty() {
            note.push_str("\n\n");
        }
        note.push_str("Sources: ");
        note.push_str(&raw.sources.join("; "));
    }
    let set = MessageSet { id: id.to_string(), name: raw.name, bitrate: raw.bitrate, messages, note };
    set.validate()?;
    Ok(set)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn message_set_parses_and_rejects_bad_input() {
        let ok = r#"
            name = "test"
            bitrate = 500_000
            [[message]]
            name = "GEAR"
            id = 0x174
            dlc = 8
            period_ms = 10
            evidence = "O"
            counter = { byte = 4, msb = 3, len = 4 }
            [[message.signal]]
            name = "target"
            sig = "gear_target_code"
            byte = 3
            msb = 7
            len = 4
            evidence = "O"
        "#;
        let set = parse_message_set("t", ok).unwrap();
        assert_eq!(set.messages[0].id, 0x174);
        assert_eq!(set.messages[0].signals[0].sig, Sig::GearTargetCode);

        let typo = ok.replace("period_ms", "period");
        assert!(parse_message_set("t", &typo).unwrap_err().contains("period"));
        let bad_sig = ok.replace("gear_target_code", "gear");
        assert!(parse_message_set("t", &bad_sig).unwrap_err().contains("unknown canonical"));
        let bad_grade = ok.replace("evidence = \"O\"\n            counter", "evidence = \"X\"\n            counter");
        assert!(parse_message_set("t", &bad_grade).unwrap_err().contains("evidence grade"));
        let overlap = ok.replace("msb = 7\n            len = 4", "msb = 3\n            len = 4").replace("counter = { byte = 4", "counter = { byte = 3");
        assert!(parse_message_set("t", &overlap).unwrap_err().contains("overlaps"));
    }
}
