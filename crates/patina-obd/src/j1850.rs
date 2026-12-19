//! OBD-II over SAE J1850 (J1979 framing): requests and multi-frame answers.

use std::time::Duration;

use crate::{
    Error, Link, Obd, Result, SVC_CLEAR, SVC_CURRENT_DATA, SVC_PENDING_DTCS, SVC_PERMANENT_DTCS, SVC_STORED_DTCS, SVC_VEHICLE_INFO,
    addressing::{J1850_ANSWER, J1850_FUNCTIONAL, J1850_PHYSICAL, TESTER},
    echo_len,
};

/// A multi-frame J1850 answer (mode 03, mode 09) whose content does not say it is complete
/// ends when the bus is quiet this long after its last frame…
const J1850_GAP: Duration = Duration::from_millis(150);
/// …or when no frame of it comes for this long though the bus is busy: a controller sends its
/// own frames between an answer's (the GM P59, emulated, puts up to a round of broadcasts,
/// about 20 frames one each 18 ms, before the next) [O].
const J1850_PART_GAP: Duration = Duration::from_millis(1000);
/// Frames of a J1850 VIN answer (mode 09 PID 02): 17 characters, four a frame after three
/// padding bytes (J1979 for its older links) [W].
const J1850_VIN_FRAMES: usize = 5;

/// Whether the parts of a J1850 multi-frame answer so far (each its body after the service
/// byte) say it is complete: a trouble-code frame padded with 0000 is the last (three codes a
/// frame, J1979) [W]; a VIN has its five numbered frames.
fn j1850_complete(service: u8, data: &[u8], parts: &[Vec<u8>]) -> bool {
    match service {
        SVC_STORED_DTCS | SVC_PENDING_DTCS | SVC_PERMANENT_DTCS => parts.last().is_some_and(|p| p.chunks(2).any(|c| c.len() < 2 || c == [0, 0])),
        SVC_VEHICLE_INFO if data.first() == Some(&0x02) => (1..=J1850_VIN_FRAMES as u8).all(|n| parts.iter().any(|p| p.get(1) == Some(&n))),
        _ => false,
    }
}

impl Obd {
    /// [`Obd::request`] on J1850 (SAE J1979): one frame out — a header, the service, its
    /// data — and the answer from the node addressed (with none, the first that answers).
    /// J1979's reads (services 01–0A) go out functionally (`68 6A F1`) even to one node, as
    /// nodes take them (a GM P59 refuses mode 01 sent physically [O, emulated]): the node is
    /// picked by its answer's source byte. Everything else to a node, the clear (04)
    /// included, goes physically (`6C xx F1`), so a clear is never heard by every node.
    /// The answer is a negative one (`7F`, the service, …, the code
    /// last) or a positive one echoing the request. Mode 03 / 07 / 0A answers (three codes a
    /// frame) and mode 09 ones (an item in numbered frames) come in several frames, gathered
    /// until none follows for a moment and returned in CAN's form: a count then the codes, or
    /// the PID, the frame count, then the data.
    pub(crate) fn request_j1850(&mut self, service: u8, data: &[u8]) -> Result<Vec<u8>> {
        let Link::J1850(ch) = &mut self.link else { unreachable!("a J1850 link") };
        let physical = self.target.filter(|_| service == SVC_CLEAR || service > SVC_PERMANENT_DTCS);
        let mut frame = match physical {
            Some(m) => vec![J1850_PHYSICAL, m.addr, TESTER],
            None => J1850_FUNCTIONAL.to_vec(),
        };
        frame.push(service);
        frame.extend_from_slice(data);
        ch.send(&frame)?;
        let echo = &data[..echo_len(service).min(data.len())];
        let target = self.target.map(|m| m.addr);
        let from_target = |f: &[u8], node: Option<u8>| {
            let header = if physical.is_some() { f[..2] == [J1850_PHYSICAL, TESTER] } else { f[..2] == J1850_ANSWER };
            header && target.or(node).is_none_or(|n| n == f[2])
        };
        let multi = matches!(service, SVC_STORED_DTCS | SVC_PENDING_DTCS | SVC_PERMANENT_DTCS | SVC_VEHICLE_INFO);
        // The timeout is for the first frame; the rest of an answer comes while it keeps coming.
        let deadline = std::time::Instant::now() + self.timeout;
        let mut node = None;
        let mut parts: Vec<Vec<u8>> = Vec::new();
        let mut last_part = deadline;
        loop {
            let now = std::time::Instant::now();
            let wait = if parts.is_empty() {
                deadline.saturating_duration_since(now)
            } else {
                J1850_GAP.min((last_part + J1850_PART_GAP).saturating_duration_since(now))
            };
            if wait.is_zero() {
                break;
            }
            let Some(f) = ch.recv(wait)? else { break };
            if f.len() < 4 || !from_target(&f, node) {
                continue;
            }
            let body = &f[3..];
            if body[0] == 0x7f && body.get(1) == Some(&service) {
                return Err(Error::Negative { service, code: *body.last().unwrap_or(&0) });
            }
            if body[0] != service + 0x40 || body.get(1..1 + echo.len()) != Some(echo) {
                continue; // someone else's answer, or a late one
            }
            node = Some(f[2]);
            parts.push(body[1..].to_vec());
            last_part = std::time::Instant::now();
            if !multi || j1850_complete(service, data, &parts) {
                break;
            }
        }
        if parts.is_empty() {
            // A node with no codes may stay silent on J1850 (J1979 for its older links) [W]; the
            // GM P59 does, emulated [O]. It has none if it answers otherwise.
            let dtcs = matches!(service, SVC_STORED_DTCS | SVC_PENDING_DTCS | SVC_PERMANENT_DTCS);
            if dtcs && self.request_j1850(SVC_CURRENT_DATA, &[0x00]).is_ok() {
                return Ok(vec![0]);
            }
            return Err(Error::Timeout);
        }
        Ok(match service {
            SVC_STORED_DTCS | SVC_PENDING_DTCS | SVC_PERMANENT_DTCS => {
                let codes: Vec<u8> = parts.iter().flat_map(|p| p.chunks(2)).filter(|c| c.len() == 2 && (c[0] != 0 || c[1] != 0)).flatten().copied().collect();
                let mut out = vec![(codes.len() / 2) as u8];
                out.extend(codes);
                out
            }
            SVC_VEHICLE_INFO => {
                // Each frame: the PID, its number in the item, four data bytes.
                parts.sort_by_key(|p| p.get(1).copied().unwrap_or(0));
                let mut out = vec![data.first().copied().unwrap_or(0), parts.len() as u8];
                for p in &parts {
                    out.extend_from_slice(p.get(2..).unwrap_or(&[]));
                }
                out
            }
            _ => parts.swap_remove(0),
        })
    }
}
