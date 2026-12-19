//! ISO 15765-2 (ISO-TP) over a [`CanChannel`]: how OBD-II requests and responses that do not
//! fit in one CAN frame are carried. A request is almost always a single frame; a response
//! can span many (a VIN, supported-PID lists, mode 06 results), so the reassembly here sends
//! the flow-control frame the ECU waits for and stitches the consecutive frames back together.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use patina_core::CanFrame;
use patina_transport::CanChannel;

use crate::{Error, Result};

/// Padding byte for short frames (unused bytes). The ECU ignores it; 0x55 is conventional.
const PAD: u8 = 0x55;

/// Whether `id` is a 29-bit identifier. The OBD ids (ISO 15765-4) need no flag of their own:
/// the 11-bit ones are 0x7DF–0x7EF, the 29-bit ones 0x18DAxxxx / 0x18DB33F1.
pub fn is_extended(id: u32) -> bool {
    id > patina_core::can::MAX_STANDARD_ID
}

/// A data frame on `id`, extended when the id needs 29 bits.
pub fn frame(id: u32, data: &[u8]) -> CanFrame {
    if is_extended(id) { CanFrame::new_extended(id, data) } else { CanFrame::new(id, data) }
}

/// Whether a received frame is on `id` (the same id, in the same id format).
pub fn is_on(f: &CanFrame, id: u32) -> bool {
    f.id == id && f.extended == is_extended(id)
}

/// Send `payload` as an ISO-TP message to `id`. OBD requests are short, so this is a single
/// frame; longer messages would need first/consecutive frames (not needed for requests here).
pub fn send(ch: &mut dyn CanChannel, id: u32, payload: &[u8]) -> Result<()> {
    if payload.len() > 7 {
        return Err(Error::Protocol("multi-frame requests are not supported".into()));
    }
    let mut data = Vec::with_capacity(8);
    data.push(payload.len() as u8); // single-frame PCI: high nibble 0, low nibble = length
    data.extend_from_slice(payload);
    data.resize(8, PAD);
    ch.send(&frame(id, &data))?;
    Ok(())
}

/// Send `payload` to `id` in as many frames as it needs: a single frame up to 7 bytes, else a
/// first frame, then consecutive frames as the receiver's flow control (on `fc_id`) allows —
/// its block size (frames before the next flow control, 0 = all), its minimum separation time
/// (STmin: 0–127 ms, 0xF1–0xF9 = 100–900 µs) and its wait / overflow answers. `timeout` is how
/// long to wait for each flow control. Up to 4095 bytes.
pub fn send_with_flow(ch: &mut dyn CanChannel, id: u32, fc_id: u32, payload: &[u8], timeout: Duration) -> Result<()> {
    if payload.len() <= 7 {
        return send(ch, id, payload);
    }
    if payload.len() > 0xfff {
        return Err(Error::Protocol(format!("{} bytes is more than one ISO-TP message carries", payload.len())));
    }
    let mut first = vec![0x10 | (payload.len() >> 8) as u8, payload.len() as u8];
    first.extend_from_slice(&payload[..6]);
    ch.send(&frame(id, &first))?;
    let mut rest = payload[6..].chunks(7);
    let mut seq: u8 = 1;
    loop {
        // Flow control: FS 0 continue, 1 wait (another one follows), 2 overflow.
        let fc = loop {
            let deadline = ch.now() + timeout;
            let f = next_frame(ch, fc_id, deadline, &|_| None)?;
            match f[0] {
                0x30 => break f,
                0x31 => continue,
                0x32 => return Err(Error::Protocol("the receiver's buffer overflowed (flow control 32)".into())),
                _ => {}
            }
        };
        let block = usize::from(fc[1]);
        let st = match fc[2] {
            0..=0x7f => Duration::from_millis(u64::from(fc[2])),
            0xf1..=0xf9 => Duration::from_micros(100 * u64::from(fc[2] - 0xf0)),
            _ => Duration::from_millis(127),
        };
        let mut sent = 0;
        while block == 0 || sent < block {
            let Some(chunk) = rest.next() else { return Ok(()) };
            let mut data = Vec::with_capacity(8);
            data.push(0x20 | seq);
            data.extend_from_slice(chunk);
            data.resize(8, PAD);
            if !st.is_zero() {
                std::thread::sleep(st);
            }
            ch.send(&frame(id, &data))?;
            seq = (seq + 1) & 0x0f;
            sent += 1;
        }
        if rest.len() == 0 {
            return Ok(());
        }
    }
}

/// Flow control: clear to send, no block limit, no separation time.
const CLEAR_TO_SEND: [u8; 8] = [0x30, 0x00, 0x00, PAD, PAD, PAD, PAD, PAD];

/// Receive one ISO-TP message addressed to `resp_id`, sending flow control to `fc_id` if the
/// ECU answers in several frames. Frames on other ids (broadcast traffic) are ignored.
pub fn recv(ch: &mut dyn CanChannel, resp_id: u32, fc_id: u32, timeout: Duration) -> Result<Vec<u8>> {
    recv_answering(ch, resp_id, fc_id, timeout, &|_| None)
}

/// [`recv`], granting flow control to other modules' answers too: when another module starts
/// a multi-frame answer (a first frame `others` maps to that module's flow-control id), it is
/// sent flow control, as ISO 15765-4 has the tester do for every module answering a broadcast.
/// Otherwise that module waits for it and serves nothing else meanwhile. Its answer is not
/// read here; its frames are dropped with the rest of the other ids'.
pub fn recv_answering(ch: &mut dyn CanChannel, resp_id: u32, fc_id: u32, timeout: Duration, others: &dyn Fn(&CanFrame) -> Option<u32>) -> Result<Vec<u8>> {
    let deadline = ch.now() + timeout;
    let next = |ch: &mut dyn CanChannel| next_frame(ch, resp_id, deadline, others);
    // A consecutive or flow-control frame before any first frame belongs to an exchange that
    // is over (a multi-frame answer to a broadcast, finishing late): ignored, as ISO 15765-2
    // has a receiver do with a consecutive frame it is not expecting.
    let first = loop {
        let f = next(ch)?;
        if !matches!(f[0] >> 4, 2 | 3) {
            break f;
        }
    };
    let pci = first[0] >> 4;
    match pci {
        0 => {
            // Single frame: low nibble is the length.
            let len = usize::from(first[0] & 0x0f);
            Ok(first.get(1..1 + len).ok_or_else(|| Error::Protocol("short single frame".into()))?.to_vec())
        }
        1 => {
            // First frame: 12-bit total length, then six data bytes; the rest come as
            // consecutive frames once we grant flow control.
            let total = (usize::from(first[0] & 0x0f) << 8) | usize::from(first[1]);
            let mut buf = first[2..8].to_vec();
            ch.send(&frame(fc_id, &CLEAR_TO_SEND))?;
            let mut expect: u8 = 1;
            while buf.len() < total {
                let f = next(ch)?;
                if f[0] >> 4 != 2 {
                    return Err(Error::Protocol("expected a consecutive frame".into()));
                }
                let seq = f[0] & 0x0f;
                if seq != expect {
                    return Err(Error::Protocol(format!("consecutive frame out of order: got {seq}, expected {expect}")));
                }
                buf.extend_from_slice(&f[1..8]);
                expect = (expect + 1) & 0x0f;
            }
            buf.truncate(total);
            Ok(buf)
        }
        _ => Err(Error::Protocol(format!("unexpected ISO-TP frame type {pci}"))),
    }
}

/// Read frames until one arrives on `id`, or the deadline (on the channel's clock) passes; grant flow control to
/// another module's first frame where `others` says where it goes.
fn next_frame(ch: &mut dyn CanChannel, id: u32, deadline: Instant, others: &dyn Fn(&CanFrame) -> Option<u32>) -> Result<[u8; 8]> {
    loop {
        let now = ch.now();
        if now >= deadline {
            return Err(Error::Timeout);
        }
        if let Some(r) = ch.recv(deadline - now)? {
            if is_on(&r.frame, id) {
                let mut d = [0u8; 8];
                let p = r.frame.payload();
                d[..p.len().min(8)].copy_from_slice(&p[..p.len().min(8)]);
                return Ok(d);
            }
            if r.frame.payload().first().is_some_and(|b| b >> 4 == 1) {
                if let Some(fc) = others(&r.frame) {
                    ch.send(&frame(fc, &CLEAR_TO_SEND))?;
                }
            }
        }
    }
}
/// Answers to OBD requests (11-bit, 7E8–7EF) gathered from frames seen on a bus, as a
/// bystander does: the flow control each responder needs is for the caller to send.
#[derive(Debug, Clone, Default)]
pub struct Listener {
    /// Complete answers: (responder id, payload).
    pub done: Vec<(u16, Vec<u8>)>,
    /// Multi-frame answers being gathered: responder id → (length, bytes so far).
    partial: BTreeMap<u16, (usize, Vec<u8>)>,
}

impl Listener {
    /// Whether a multi-frame answer is still being gathered.
    pub fn waiting(&self) -> bool {
        !self.partial.is_empty()
    }

    /// A frame from `id`; Some(id to send flow control to) for a first frame.
    pub fn take(&mut self, id: u16, data: &[u8]) -> Option<u16> {
        if !(0x7e8..=0x7ef).contains(&id) || data.is_empty() {
            return None;
        }
        match data[0] >> 4 {
            0 => {
                let n = usize::from(data[0] & 0xf).min(data.len() - 1);
                self.done.push((id, data[1..=n].to_vec()));
                None
            }
            1 if data.len() >= 2 => {
                let len = usize::from(data[0] & 0xf) << 8 | usize::from(data[1]);
                self.partial.insert(id, (len, data[2..].to_vec()));
                Some(id - 8)
            }
            2 => {
                if let Some((len, got)) = self.partial.get_mut(&id) {
                    got.extend_from_slice(&data[1..]);
                    if got.len() >= *len {
                        let (len, mut got) = self.partial.remove(&id).unwrap_or_default();
                        got.truncate(len);
                        self.done.push((id, got));
                    }
                }
                None
            }
            _ => None,
        }
    }
}
