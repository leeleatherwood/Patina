//! TPU time functions by kind, for [`crate::cpu32::mc68336`]: the code knows what kinds of thing a
//! TPU function does (stamp the time, measure periods, capture edges, schedule output
//! edges); which function number on a given mask is which kind, and with which parameter
//! words, is data (the board's definition), learned from how the firmware uses each channel.
//!
//! GM's P01 / P59 run mask-ROM TPU functions that are not public; every mapping for them is
//! [I] until checked against a running engine.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::cpu32::mc68336::{TpuCtx, TpuFunctions};

/// What a TPU function does, as far as the host can see.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Kind {
    /// On host service request `hsr`, TCR1 is written to parameter word `word` (the host reads
    /// the time this way, e.g. for delays).
    StampOnRequest { hsr: u8, word: u8 },
    /// When a host service request is done, `mask` is set in parameter word `word` (the
    /// host waits for it before the next request).
    DoneFlag { word: u8, mask: u16 },
    /// Parameter word `word` holds `value`, as the function leaves it when its input is as
    /// expected (a measurement at its nominal value).
    Holds { word: u8, value: u16 },
    /// Parameter word `word` is a free-running count at `hz` (a timebase the host reads
    /// through the function).
    Counts { word: u8, hz: f64 },
    /// A serial output: on host service `hsr` the bytes in words `data_word`… (high byte
    /// first), as many as bits 8–11 of word `count_word` say, go out on the
    /// channel's pin ([`TpuModel::take_sent`]); `done_mask` in word `done_word` is the
    /// channel's ready flag: cleared while sending, set when the last bit is out — `bits` bit
    /// times a byte, a bit time being word `bit_word` in TCR1 ticks — with the channel's
    /// interrupt raised, and set by any other host service (the channel's set-up).
    SerialOut { hsr: u8, count_word: u8, data_word: u8, done_word: u8, done_mask: u16, bit_word: u8, bits: u8 },
    /// A serial input: a frame arriving on the channel's pin ([`TpuModel::deliver`]) is put
    /// in words `data_word`… (high byte first) and the channel's interrupt is raised. Host
    /// services (arming it) need nothing more.
    SerialIn { data_word: u8 },
}

/// The TPU functions of one mask, by function number.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TpuModel {
    pub functions: BTreeMap<u8, Vec<Kind>>,
    /// Host requests made of functions with no model: (function, hsr) → count.
    #[serde(skip)]
    pub unmodelled: BTreeMap<(u8, u8), u64>,
    /// Frames sent by serial outputs and not yet taken: (channel, bytes).
    #[serde(skip)]
    sent: Vec<(usize, Vec<u8>)>,
    /// Serial outputs still sending: (cycle the last bit is out, channel, done word, mask).
    #[serde(skip)]
    sending: Vec<(u64, usize, u8, u16)>,
    /// Frames on their way to serial inputs: (cycle they are in, channel, bytes).
    #[serde(skip)]
    arriving: Vec<(u64, usize, Vec<u8>)>,
}

impl TpuModel {
    pub fn new(functions: BTreeMap<u8, Vec<Kind>>) -> TpuModel {
        TpuModel { functions, ..TpuModel::default() }
    }

    /// The frames serial outputs on `channel` have sent since last taken.
    pub fn take_sent(&mut self, channel: usize) -> Vec<Vec<u8>> {
        let (mine, rest) = std::mem::take(&mut self.sent).into_iter().partition(|f| f.0 == channel);
        self.sent = rest;
        mine.into_iter().map(|f| f.1).collect()
    }

    /// A frame for the serial input on `channel`, in at `cycle`.
    pub fn deliver(&mut self, channel: usize, cycle: u64, bytes: Vec<u8>) {
        self.arriving.push((cycle, channel, bytes));
    }
}

/// Bytes into parameter words from `first`, high byte first.
fn put_bytes(words: &mut [u16; 8], first: u8, bytes: &[u8]) {
    for (i, pair) in bytes.chunks(2).enumerate() {
        if let Some(w) = words.get_mut(usize::from(first & 7) + i) {
            *w = u16::from(pair[0]) << 8 | u16::from(pair.get(1).copied().unwrap_or(0));
        }
    }
}

impl TpuFunctions for TpuModel {
    fn host_request(&mut self, ctx: &TpuCtx, channel: usize, hsr: u8, params: &mut [[u16; 8]; 16]) -> bool {
        let f = ctx.functions[channel];
        let mut handled = false;
        for k in self.functions.get(&f).into_iter().flatten() {
            match *k {
                Kind::StampOnRequest { hsr: h, word } if h == hsr => {
                    params[channel][usize::from(word & 7)] = ctx.tcr1;
                    handled = true;
                }
                Kind::DoneFlag { word, mask } => {
                    params[channel][usize::from(word & 7)] |= mask;
                    handled = true;
                }
                Kind::SerialOut { hsr: h, count_word, data_word, done_word, done_mask, bit_word, bits } if h == hsr => {
                    let p = &params[channel];
                    let n = usize::from(p[usize::from(count_word & 7)] >> 8 & 0xf);
                    let bytes: Vec<u8> = (0..n)
                        .map(|i| {
                            let w = p.get(usize::from(data_word & 7) + i / 2).copied().unwrap_or(0);
                            if i % 2 == 0 { (w >> 8) as u8 } else { w as u8 }
                        })
                        .collect();
                    let bit_ticks = f64::from(p[usize::from(bit_word & 7)]);
                    let out = ctx.cycle + (n as f64 * f64::from(bits) * bit_ticks * ctx.cycles_per_tcr1) as u64;
                    params[channel][usize::from(done_word & 7)] &= !done_mask;
                    self.sent.push((channel, bytes));
                    self.sending.push((out.max(ctx.cycle + 1), channel, done_word, done_mask));
                    handled = true;
                }
                Kind::SerialOut { done_word, done_mask, .. } => {
                    params[channel][usize::from(done_word & 7)] |= done_mask;
                    handled = true;
                }
                Kind::SerialIn { .. } => handled = true,
                _ => {}
            }
        }
        if !handled {
            *self.unmodelled.entry((f, hsr)).or_default() += 1;
        }
        false
    }

    fn run(&mut self, ctx: &TpuCtx, params: &mut [[u16; 8]; 16]) -> u16 {
        let mut raised = 0u16;
        self.sending.retain(|&(at, ch, word, mask)| {
            if at > ctx.cycle {
                return true;
            }
            params[ch][usize::from(word & 7)] |= mask;
            raised |= 1 << ch;
            false
        });
        let functions = &self.functions;
        self.arriving.retain(|(at, ch, bytes)| {
            if *at > ctx.cycle {
                return true;
            }
            for k in functions.get(&ctx.functions[*ch]).into_iter().flatten() {
                if let Kind::SerialIn { data_word } = *k {
                    put_bytes(&mut params[*ch], data_word, bytes);
                    raised |= 1 << ch;
                }
            }
            false
        });
        for (ch, p) in params.iter_mut().enumerate() {
            for k in self.functions.get(&ctx.functions[ch]).into_iter().flatten() {
                match *k {
                    Kind::Holds { word, value } => p[usize::from(word & 7)] = value,
                    Kind::Counts { word, hz } => p[usize::from(word & 7)] = (ctx.secs * hz) as u64 as u16,
                    _ => {}
                }
            }
        }
        raised
    }

    fn next_event(&self, _cycle: u64) -> Option<u64> {
        self.sending.iter().map(|s| s.0).chain(self.arriving.iter().map(|a| a.0)).min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(cycle: u64, functions: [u8; 16]) -> TpuCtx {
        TpuCtx { cycle, tcr1: 0, tcr2: 0, cycles_per_tcr1: 0.5, secs: 0.0, functions, hsq: [0; 16] }
    }

    #[test]
    fn a_serial_output_sends_its_bytes_then_says_so_and_an_input_takes_a_frame() {
        let mut f = [0u8; 16];
        (f[14], f[15]) = (10, 11);
        let mut m = TpuModel::new(BTreeMap::from([
            (10, vec![Kind::SerialOut { hsr: 2, count_word: 0, data_word: 4, done_word: 1, done_mask: 1, bit_word: 2, bits: 10 }]),
            (11, vec![Kind::SerialIn { data_word: 4 }]),
        ]));
        let mut p = [[0u16; 8]; 16];
        p[14][0] = 0x0483;
        p[14][2] = 200;
        // Set up (another service): ready.
        m.host_request(&ctx(0, f), 14, 1, &mut p);
        assert_eq!(p[14][1], 1);
        (p[14][4], p[14][5]) = (0x046c, 0x0090);
        assert!(!m.host_request(&ctx(1000, f), 14, 2, &mut p));
        assert_eq!(m.take_sent(14), [vec![0x04, 0x6c, 0x00, 0x90]]);
        assert_eq!(p[14][1], 0, "busy while it sends");
        // Four bytes of ten bits at 200 ticks of 0.5 cycles: out 4000 cycles later.
        assert_eq!(m.next_event(1000), Some(5000));
        assert_eq!(m.run(&ctx(4999, f), &mut p), 0);
        assert_eq!(m.run(&ctx(5000, f), &mut p), 1 << 14);
        assert_eq!(p[14][1], 1);
        m.deliver(15, 6000, vec![0x84, 0x4f, 0, 0, 0x00, 0x50, 0x2d]);
        assert_eq!(m.run(&ctx(6000, f), &mut p), 1 << 15);
        assert_eq!(p[15][4..], [0x844f, 0x0000, 0x0050, 0x2d00]);
        assert_eq!(m.next_event(6000), None);
    }
}
