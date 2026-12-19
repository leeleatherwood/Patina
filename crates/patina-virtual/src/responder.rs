//! OBD-II answers for a node that runs no firmware (a behaviour TCU): the services a scan tool
//! uses to find a module and read its codes, over ISO-TP on 11-bit identifiers. Which
//! identifiers and which name are the vehicle definition's (`obd` on a node).
//!
//! Answered: mode 01 PIDs 00 (supported) and 01 (code count), modes 03 / 07 (the node's
//! faults, as stored and pending), 0A (permanent: none), 09 PIDs 00 and 0A (its name). Other
//! PIDs (negative response 0x12), mode 04 and other services (0x11) are refused when asked
//! physically and ignored when broadcast, as ISO 15765-4 asks of a module that does not
//! support a request.

use patina_defs::ObdAddress;

use crate::vehicle::Frame;

/// The broadcast request identifier every OBD-II module on 11-bit CAN listens to.
pub const FUNCTIONAL: u16 = patina_obd::OBD_FUNCTIONAL as u16;

/// An OBD-II responder: requests in, answers out, multi-frame answers sent after the tester's
/// flow control.
#[derive(Debug, Clone)]
pub struct ObdResponder {
    pub address: ObdAddress,
    /// The consecutive frames still to send once flow control arrives, and the next sequence.
    held: Option<(Vec<u8>, u8)>,
    pub requests: u64,
}

impl ObdResponder {
    pub fn new(address: ObdAddress) -> Self {
        ObdResponder { address, held: None, requests: 0 }
    }

    /// The frames heard this millisecond; `codes` are the node's trouble codes now ("P0700",
    /// "U0100"…). Answers go into `out`.
    pub fn tick(&mut self, heard: &[Frame], codes: &[String], out: &mut Vec<Frame>) {
        for (id, data) in heard {
            let physical = *id == self.address.request;
            if !physical && *id != FUNCTIONAL {
                continue;
            }
            let Some(&pci) = data.first() else { continue };
            match pci >> 4 {
                // Flow control for the answer being sent: send the rest at once (block size
                // and separation time are not kept: the bus has no timing finer than 1 ms).
                3 if physical && pci & 0x0F == 0 => {
                    if let Some((rest, mut seq)) = self.held.take() {
                        for chunk in rest.chunks(7) {
                            let mut f = vec![0x20 | (seq & 0x0F)];
                            f.extend_from_slice(chunk);
                            f.resize(8, 0x00);
                            out.push((self.address.response, f));
                            seq = seq.wrapping_add(1);
                        }
                    }
                }
                // A single-frame request.
                0 => {
                    let len = usize::from(pci & 0x0F);
                    let Some(req) = data.get(1..1 + len).filter(|r| !r.is_empty()) else { continue };
                    self.requests += 1;
                    self.held = None;
                    match self.answer(req, codes) {
                        Some(a) => self.send(a, out),
                        // A PID or info type it lacks (0x12), or a service it lacks (0x11).
                        None if physical => self.send(vec![0x7F, req[0], if matches!(req[0], 0x01 | 0x09) { 0x12 } else { 0x11 }], out),
                        None => {}
                    }
                }
                _ => {}
            }
        }
    }

    fn answer(&self, req: &[u8], codes: &[String]) -> Option<Vec<u8>> {
        let encoded: Vec<[u8; 2]> = codes.iter().filter_map(|c| patina_core::dtc::word(c)).map(u16::to_be_bytes).collect();
        let list = |service: u8, codes: &[[u8; 2]]| {
            let mut a = vec![service + 0x40, codes.len().min(255) as u8];
            for c in codes {
                a.extend_from_slice(c);
            }
            a
        };
        match (req[0], req.get(1).copied()) {
            // Supported PIDs 01–20: PID 01 only.
            (0x01, Some(0x00)) => Some(vec![0x41, 0x00, 0x80, 0x00, 0x00, 0x00]),
            // Monitor status: no MIL of its own, the code count, no readiness monitors.
            (0x01, Some(0x01)) => Some(vec![0x41, 0x01, encoded.len().min(0x7F) as u8, 0x00, 0x00, 0x00]),
            (0x03, _) | (0x07, _) => Some(list(req[0], &encoded)),
            (0x0A, _) => Some(list(0x0A, &[])),
            // Supported info types 01–20: 0A (its name) only.
            (0x09, Some(0x00)) => Some(vec![0x49, 0x00, 0x00, 0x40, 0x00, 0x00]),
            (0x09, Some(0x0A)) => {
                let mut a = vec![0x49, 0x0A, 0x01];
                let mut name = self.address.name.as_bytes().to_vec();
                name.resize(20, 0);
                a.extend_from_slice(&name);
                Some(a)
            }
            _ => None,
        }
    }

    fn send(&mut self, a: Vec<u8>, out: &mut Vec<Frame>) {
        if a.len() <= 7 {
            let mut f = vec![a.len() as u8];
            f.extend_from_slice(&a);
            f.resize(8, 0x00);
            out.push((self.address.response, f));
        } else {
            let mut f = vec![0x10 | ((a.len() >> 8) as u8 & 0x0F), a.len() as u8];
            f.extend_from_slice(&a[..6]);
            out.push((self.address.response, f));
            self.held = Some((a[6..].to_vec(), 1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tcu() -> ObdResponder {
        ObdResponder::new(ObdAddress { request: 0x7E1, response: 0x7E9, name: "TCM-TransmisCtrl".into() })
    }

    fn ask(r: &mut ObdResponder, id: u16, req: &[u8], codes: &[String]) -> Vec<Frame> {
        let mut f = vec![req.len() as u8];
        f.extend_from_slice(req);
        f.resize(8, 0x55);
        let mut out = Vec::new();
        r.tick(&[(id, f)], codes, &mut out);
        out
    }

    #[test]
    fn it_answers_the_broadcast_and_its_own_id_and_reports_its_codes() {
        let mut r = tcu();
        let codes = vec!["U0100".to_string(), "P0705".to_string()];
        assert_eq!(ask(&mut r, FUNCTIONAL, &[0x01, 0x00], &codes), vec![(0x7E9, vec![0x06, 0x41, 0x00, 0x80, 0, 0, 0, 0])]);
        assert_eq!(ask(&mut r, 0x7E1, &[0x03], &codes), vec![(0x7E9, vec![0x06, 0x43, 0x02, 0xC1, 0x00, 0x07, 0x05, 0])]);
        assert_eq!(ask(&mut r, 0x7E1, &[0x0A], &codes), vec![(0x7E9, vec![0x02, 0x4A, 0x00, 0, 0, 0, 0, 0])]);
        // Another module's request, or one it does not support asked by broadcast: silence.
        assert!(ask(&mut r, 0x7E0, &[0x03], &codes).is_empty());
        assert!(ask(&mut r, FUNCTIONAL, &[0x04], &codes).is_empty());
        // Asked physically: refused.
        assert_eq!(ask(&mut r, 0x7E1, &[0x04], &codes), vec![(0x7E9, vec![0x03, 0x7F, 0x04, 0x11, 0, 0, 0, 0])]);
        assert_eq!(ask(&mut r, 0x7E1, &[0x01, 0x0C], &codes), vec![(0x7E9, vec![0x03, 0x7F, 0x01, 0x12, 0, 0, 0, 0])]);
        assert!(ask(&mut r, FUNCTIONAL, &[0x01, 0x0C], &codes).is_empty());
    }

    #[test]
    fn its_name_goes_in_several_frames_after_flow_control() {
        let mut r = tcu();
        let first = ask(&mut r, FUNCTIONAL, &[0x09, 0x0A], &[]);
        assert_eq!(first, vec![(0x7E9, vec![0x10, 23, 0x49, 0x0A, 0x01, b'T', b'C', b'M'])]);
        let mut out = Vec::new();
        r.tick(&[(0x7E1, vec![0x30, 0, 0, 0x55, 0x55, 0x55, 0x55, 0x55])], &[], &mut out);
        assert_eq!(out.len(), 3);
        assert_eq!(out[0], (0x7E9, vec![0x21, b'-', b'T', b'r', b'a', b'n', b's', b'm']));
        assert_eq!(out[2].1[0], 0x23);
        let name: Vec<u8> = std::iter::once(&first[0].1[5..8]).chain(out.iter().map(|f| &f.1[1..])).flatten().copied().collect();
        assert!(name.starts_with(b"TCM-TransmisCtrl\0"));
    }
}
