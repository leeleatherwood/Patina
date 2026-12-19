//! Actuators a controller commands over a serial link on its board: a throttle module that
//! takes a position command on one TPU serial channel and answers on another with where its
//! plate is and where the accelerator pedal is. The frame layout, scalings and timing are data
//! (the board's definition); this code knows only fields in frames.

use serde::{Deserialize, Serialize};

use crate::cpu32::tpu::TpuModel;

/// A field in a frame: the low `bits` of the big-endian 16-bit word at `byte`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub byte: usize,
    pub bits: u8,
}

impl Field {
    fn mask(self) -> u16 {
        if self.bits >= 16 { 0xffff } else { (1u16 << self.bits) - 1 }
    }

    /// The field's value in `frame` (0 if the frame is too short).
    pub fn get(self, frame: &[u8]) -> u16 {
        match frame.get(self.byte..self.byte + 2) {
            Some(w) => u16::from_be_bytes([w[0], w[1]]) & self.mask(),
            None => 0,
        }
    }

    /// Put `value` in the field, leaving the word's other bits.
    pub fn put(self, frame: &mut [u8], value: u16) {
        if let Some(w) = frame.get_mut(self.byte..self.byte + 2) {
            let old = u16::from_be_bytes([w[0], w[1]]);
            let new = (old & !self.mask()) | (value & self.mask());
            w.copy_from_slice(&new.to_be_bytes());
        }
    }
}

/// A frame's check byte.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Checksum {
    /// At `byte`: 0x100 less the sum of the bytes before it (so all of them sum to zero).
    NegatedSum { byte: usize },
}

impl Checksum {
    fn apply(self, frame: &mut [u8]) {
        match self {
            Checksum::NegatedSum { byte } => {
                let sum = frame.iter().take(byte).fold(0u8, |a, &b| a.wrapping_add(b));
                if let Some(c) = frame.get_mut(byte) {
                    *c = sum.wrapping_neg();
                }
            }
        }
    }
}

/// The pedal as the module reports it: raw values at rest and fully down (linear).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PedalField {
    pub field: Field,
    pub raw: [f64; 2],
}

/// A throttle module on a serial link: the controller sends it a rotation to go to, it moves
/// the plate there with a lag and answers each command with the plate's rotation and the
/// pedal.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SerialThrottle {
    pub name: String,
    /// The TPU channel the controller sends its commands on (a [`crate::cpu32::tpu::Kind::SerialOut`]).
    command_channel: usize,
    /// The TPU channel it hears the answers on (a [`crate::cpu32::tpu::Kind::SerialIn`]).
    reply_channel: usize,
    /// The answer is in this long after the command is out, ms.
    reply_ms: f64,
    /// The rotation commanded, in the controller's frame.
    pub command: Field,
    /// Raw values at rotation 0 and rotation 1 (linear), for the command and the position
    /// reported alike.
    rotation_raw: [f64; 2],
    /// The engine's plate opening (0–1) against rotation (0–1), points in rising rotation.
    pub opening: Vec<[f64; 2]>,
    /// The plate follows the command with this time constant, ms.
    pub lag_ms: f64,
    /// The answer's length, bytes.
    reply_len: usize,
    /// Bits always set in the answer: (byte, bits).
    #[serde(default)]
    pub set: Vec<[u8; 2]>,
    /// Bits copied from the command into the answer: (byte, mask).
    #[serde(default)]
    pub echo: Vec<[u8; 2]>,
    /// Where the answer reports the plate's rotation.
    pub position: Field,
    /// Where the answer reports the pedal, if it does.
    #[serde(default)]
    pub pedal: Option<PedalField>,
    #[serde(default)]
    pub checksum: Option<Checksum>,
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub note: String,
}

/// A [`SerialThrottle`] running: its plate and what it has heard.
#[derive(Debug, Clone)]
pub struct ThrottleLink {
    pub spec: SerialThrottle,
    /// The plate's rotation now, and the one commanded (0–1).
    pub rotation: f64,
    pub target: f64,
    /// Commands heard and answers given.
    pub commands: u64,
    pub answers: u64,
    /// The last command frame heard.
    pub last_command: Vec<u8>,
    at: u64,
}

impl ThrottleLink {
    pub fn new(spec: SerialThrottle) -> ThrottleLink {
        ThrottleLink { spec, rotation: 0.0, target: 0.0, commands: 0, answers: 0, last_command: Vec::new(), at: 0 }
    }

    fn rotation_of(&self, raw: u16) -> f64 {
        let [r0, r1] = self.spec.rotation_raw;
        ((f64::from(raw) - r0) / (r1 - r0)).clamp(0.0, 1.0)
    }

    fn raw_of(&self, rotation: f64) -> u16 {
        let [r0, r1] = self.spec.rotation_raw;
        (r0 + rotation * (r1 - r0)).round().clamp(0.0, 65535.0) as u16
    }

    /// The engine's plate opening for the rotation now.
    pub fn opening(&self) -> f64 {
        interpolate(&self.spec.opening, self.rotation)
    }

    /// The answer to `command`, with the plate where it is and the pedal at `pedal` (0–1).
    pub fn answer(&self, command: &[u8], pedal: f64) -> Vec<u8> {
        let mut a = vec![0u8; self.spec.reply_len];
        for &[byte, bits] in &self.spec.set {
            if let Some(b) = a.get_mut(usize::from(byte)) {
                *b |= bits;
            }
        }
        for &[byte, mask] in &self.spec.echo {
            if let (Some(b), Some(c)) = (a.get_mut(usize::from(byte)), command.get(usize::from(byte))) {
                *b = (*b & !mask) | (c & mask);
            }
        }
        self.spec.position.put(&mut a, self.raw_of(self.rotation));
        if let Some(p) = self.spec.pedal {
            let [rest, full] = p.raw;
            p.field.put(&mut a, (rest + pedal.clamp(0.0, 1.0) * (full - rest)).round() as u16);
        }
        if let Some(c) = self.spec.checksum {
            c.apply(&mut a);
        }
        a
    }

    /// Up to `cycle` (`ips` cycles a second): the plate moves towards the command; each
    /// command sent since is taken in and answered, the pedal at `pedal`.
    pub fn tick(&mut self, tpu: &mut TpuModel, cycle: u64, ips: f64, pedal: f64) {
        let dt_ms = cycle.saturating_sub(self.at) as f64 * 1000.0 / ips;
        self.at = cycle;
        let k = if self.spec.lag_ms > 0.0 { 1.0 - (-dt_ms / self.spec.lag_ms).exp() } else { 1.0 };
        self.rotation += (self.target - self.rotation) * k;
        for f in tpu.take_sent(self.spec.command_channel) {
            self.commands += 1;
            self.target = self.rotation_of(self.spec.command.get(&f));
            let a = self.answer(&f, pedal);
            tpu.deliver(self.spec.reply_channel, cycle + (self.spec.reply_ms * ips / 1000.0) as u64, a);
            self.answers += 1;
            self.last_command = f;
        }
    }
}

/// Piecewise-linear `y(x)` through `points` (held flat beyond the ends).
fn interpolate(points: &[[f64; 2]], x: f64) -> f64 {
    match points {
        [] => x,
        [p] => p[1],
        _ => {
            if x <= points[0][0] {
                return points[0][1];
            }
            for w in points.windows(2) {
                let ([x0, y0], [x1, y1]) = (w[0], w[1]);
                if x <= x1 {
                    return if x1 > x0 { y0 + (y1 - y0) * (x - x0) / (x1 - x0) } else { y1 };
                }
            }
            points[points.len() - 1][1]
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::cpu32::tpu::Kind;

    fn spec() -> SerialThrottle {
        SerialThrottle {
            name: "throttle".into(),
            command_channel: 14,
            reply_channel: 15,
            reply_ms: 1.0,
            command: Field { byte: 0, bits: 10 },
            rotation_raw: [10.0, 700.0],
            opening: vec![[0.0, 0.0], [0.1, 0.04], [1.0, 1.0]],
            lag_ms: 0.0,
            reply_len: 7,
            set: vec![[0, 0x80]],
            echo: vec![[0, 0x78]],
            position: Field { byte: 4, bits: 10 },
            pedal: Some(PedalField { field: Field { byte: 0, bits: 10 }, raw: [100.0, 400.0] }),
            checksum: Some(Checksum::NegatedSum { byte: 6 }),
            evidence: String::new(),
            note: String::new(),
        }
    }

    #[test]
    fn a_command_moves_the_plate_and_is_answered_with_its_number_position_and_pedal() {
        let mut tpu = TpuModel::new(BTreeMap::from([(11, vec![Kind::SerialIn { data_word: 4 }])]));
        let mut link = ThrottleLink::new(spec());
        // Command 79 with message number 1 (bits 3–6 of byte 0).
        let mut cmd = vec![0x08, 0x00, 0xa0, 0x00];
        Field { byte: 0, bits: 10 }.put(&mut cmd, 79);
        let sent = link.answer(&cmd, 0.0);
        assert_eq!(sent[0] & 0xf8, 0x88, "valid, message 1 echoed");
        assert_eq!(Field { byte: 0, bits: 10 }.get(&sent), 100, "the pedal at rest");
        assert_eq!(Field { byte: 4, bits: 10 }.get(&sent), 10, "the plate closed");
        assert_eq!(sent.iter().fold(0u8, |a, &b| a.wrapping_add(b)), 0, "the bytes sum to zero");
        // The command taken from the controller's channel, answered a millisecond later.
        link.target = link.rotation_of(Field { byte: 0, bits: 10 }.get(&cmd));
        link.tick(&mut tpu, 1000, 1_000_000.0, 0.5);
        assert!((link.rotation - 0.1).abs() < 1e-9);
        assert!((link.opening() - 0.04).abs() < 1e-9);
        let a = link.answer(&cmd, 0.5);
        assert_eq!(Field { byte: 4, bits: 10 }.get(&a), 79);
        assert_eq!(Field { byte: 0, bits: 10 }.get(&a), 250);
    }
}
