//! An OBD-II client that talks over any [`CanChannel`] — the simulated vehicle (`sim:`) or a
//! real CANable (`slcan:`) alike — or any [`J1850Channel`] (SAE J1850 VPW, J1979 framing: a
//! three-byte header, then the service and its data; `vpw:` to a simulated GM PCM). It knows
//! nothing about where the bus goes; it sends service requests, reassembles ISO-TP (or
//! multi-frame J1850) responses, and decodes PIDs through the catalog in [`pid`].
//!
//! ```no_run
//! # use patina_transport::{CanConfig, loopback::LoopbackBus};
//! # fn demo(ch: Box<dyn patina_transport::CanChannel>) -> patina_obd::Result<()> {
//! let mut obd = patina_obd::Obd::new(ch);
//! let rpm = obd.read_pid(0x0c)?;
//! println!("{} = {:.0} {}", rpm.name, rpm.value, rpm.unit);
//! # Ok(()) }
//! ```

use std::time::Duration;

use patina_transport::{CanChannel, ChannelInfo, J1850Channel};

use addressing::J1850_ANSWER;

pub mod dtc;
pub mod isotp;
pub mod pid;
pub mod readiness;
pub mod vendor;

mod addressing;
mod error;
mod j1850;

pub use addressing::{Addressing, ECU_PHYSICAL, ECU_RESPONSE, J1850_FUNCTIONAL, Module, OBD_FUNCTIONAL, OBD_FUNCTIONAL_29, id_text};
pub use error::{Error, Result};

pub use dtc::Dtc;
pub use pid::{Pid, lookup};
pub use readiness::Readiness;

/// How long to wait for the answer to one request on CAN, until `set_timeout` says otherwise:
/// well past the 50 ms an OBD-II controller has to answer [I].
const CAN_WAIT: Duration = Duration::from_millis(600);
/// The same on J1850, where a controller sends its own frames first, one at a time: the GM P59
/// (emulated) answered up to 0.7 s late behind a round of its broadcasts [O].
const J1850_WAIT: Duration = Duration::from_millis(1500);

/// Service (mode) numbers used here.
pub const SVC_CURRENT_DATA: u8 = 0x01;
/// Freeze-frame data (the snapshot captured when a code set).
pub const SVC_FREEZE_FRAME: u8 = 0x02;
/// Diagnostic session control.
pub const SVC_SESSION: u8 = 0x10;
/// Read data by identifier (manufacturer-enhanced parameters).
pub const SVC_READ_DID: u8 = 0x22;
/// Stored (confirmed) trouble codes.
pub const SVC_STORED_DTCS: u8 = 0x03;
/// Clear trouble codes and stored data.
pub const SVC_CLEAR: u8 = 0x04;
/// Pending trouble codes.
pub const SVC_PENDING_DTCS: u8 = 0x07;
/// Permanent trouble codes.
pub const SVC_PERMANENT_DTCS: u8 = 0x0a;
/// Vehicle-information service.
pub const SVC_VEHICLE_INFO: u8 = 0x09;

/// Identity the ECU reports through mode 09.
#[derive(Debug, Clone, Default)]
pub struct VehicleInfo {
    pub vin: String,
    /// Calibration identifiers (CAL ID).
    pub cal_ids: Vec<String>,
    /// Calibration verification numbers (CVN), as hex.
    pub cvns: Vec<String>,
    pub ecu_name: String,
}

/// The snapshot of PID values the ECU captured when a trouble code set.
#[derive(Debug, Clone, Default)]
pub struct FreezeFrame {
    /// Frame number (0 is the standard one).
    pub frame: u8,
    /// The code that triggered the capture, if any.
    pub dtc: Option<Dtc>,
    /// The frozen PID values.
    pub readings: Vec<Reading>,
}

/// A decoded PID reading.
#[derive(Debug, Clone)]
pub struct Reading {
    pub pid: u8,
    pub name: &'static str,
    /// The decoded value, or `NaN` for a PID not in the catalog.
    pub value: f64,
    pub unit: &'static str,
    /// The raw data bytes the ECU returned (after the echoed PID).
    pub raw: Vec<u8>,
}

/// The channel an [`Obd`] talks over.
pub(crate) enum Link {
    Can(Box<dyn CanChannel>),
    J1850(Box<dyn J1850Channel>),
}

/// An OBD-II client bound to one channel: CAN (ISO 15765-4) or J1850.
pub struct Obd {
    link: Link,
    /// How broadcast requests are addressed (a targeted module carries its own addressing).
    addressing: Addressing,
    /// The module requests are addressed to; `None` broadcasts.
    target: Option<Module>,
    req_id: u32,
    resp_id: u32,
    fc_id: u32,
    timeout: Duration,
}

impl Obd {
    /// A client that broadcasts requests (0x7DF) and listens to the first ECU (0x7E8), which
    /// is what a generic scan tool does.
    pub fn new(ch: Box<dyn CanChannel>) -> Self {
        Self::on(Link::Can(ch), Addressing::Standard)
    }

    /// A client on a J1850 channel: requests broadcast (`68 6A F1`), the engine controller's
    /// answer (node 0x10) read, until [`Obd::set_target`] picks a node.
    pub fn j1850(ch: Box<dyn J1850Channel>) -> Self {
        Self::on(Link::J1850(ch), Addressing::J1850)
    }

    fn on(link: Link, addressing: Addressing) -> Self {
        let timeout = match link {
            Link::Can(_) => CAN_WAIT,
            Link::J1850(_) => J1850_WAIT,
        };
        let mut o = Obd { link, addressing, target: None, req_id: 0, resp_id: 0, fc_id: 0, timeout };
        o.set_target(None);
        o
    }

    /// Address requests to one module (physical addressing, in the module's own 11- or 29-bit
    /// form), or broadcast them again (`None`, the default: every module hears the request, the
    /// answer from the first module — 7E8, or 18DAF110 — is read). With several modules on the
    /// bus, a broadcast request is answered by each of them; a clear (mode 04) broadcast clears
    /// every module that accepts it.
    pub fn set_target(&mut self, target: Option<Module>) {
        self.target = target;
        let m = target.unwrap_or(self.addressing.first_module());
        self.req_id = if target.is_some() { m.request_id() } else { self.addressing.functional_id() };
        self.resp_id = m.response_id();
        self.fc_id = m.request_id();
    }

    /// The module requests are addressed to; `None` when broadcasting.
    pub fn target(&self) -> Option<Module> {
        self.target
    }

    /// How broadcast requests are addressed: 11-bit (default) or 29-bit.
    pub fn set_addressing(&mut self, addressing: Addressing) {
        // A link's family fixes whether it is CAN's two or J1850.
        if (addressing == Addressing::J1850) != matches!(self.link, Link::J1850(_)) {
            return;
        }
        self.addressing = addressing;
        self.set_target(self.target);
    }

    pub fn addressing(&self) -> Addressing {
        self.addressing
    }

    /// The modules that answer OBD-II with the current addressing: broadcast "supported PIDs"
    /// (mode 01 PID 00) and collect every module id that replies within the timeout,
    /// positively or not.
    pub fn discover_modules(&mut self) -> Result<Vec<Module>> {
        self.drain();
        let a = self.addressing;
        let ch = match &mut self.link {
            Link::Can(c) => c,
            Link::J1850(j) => {
                // Every node that answers the broadcast, by the source byte of its answer.
                let mut f = J1850_FUNCTIONAL.to_vec();
                f.extend_from_slice(&[SVC_CURRENT_DATA, 0x00]);
                j.send(&f)?;
                let deadline = std::time::Instant::now() + self.timeout;
                let mut found = std::collections::BTreeSet::new();
                while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()).filter(|d| !d.is_zero()) {
                    let Some(f) = j.recv(left)? else { break };
                    if f.len() >= 4 && f[..2] == J1850_ANSWER && (f[3] == SVC_CURRENT_DATA + 0x40 || f[3] == 0x7f) {
                        found.extend(Module::j1850(f[2]));
                    }
                }
                return Ok(found.into_iter().collect());
            }
        };
        isotp::send(&mut **ch, a.functional_id(), &[SVC_CURRENT_DATA, 0x00])?;
        let deadline = std::time::Instant::now() + self.timeout;
        let mut found = std::collections::BTreeSet::new();
        loop {
            let now = std::time::Instant::now();
            if now >= deadline {
                break;
            }
            let Some(r) = ch.recv(deadline - now)? else { break };
            if r.frame.extended != (a == Addressing::Extended) {
                continue;
            }
            if let Some(m) = a.answer_from(r.frame.id) {
                found.insert(m);
            }
        }
        Ok(found.into_iter().collect())
    }

    /// Find the addressing the vehicle answers OBD-II in: the current one first, then the
    /// other (as a scan tool's protocol search does). The first that any module answers is
    /// kept and its modules returned; if neither answers, the addressing is left as it was.
    pub fn detect_modules(&mut self) -> Result<Vec<Module>> {
        if matches!(self.link, Link::J1850(_)) {
            return self.discover_modules();
        }
        let start = self.addressing;
        for a in [start, start.other()] {
            self.set_addressing(a);
            let found = self.discover_modules()?;
            if !found.is_empty() {
                return Ok(found);
            }
        }
        self.set_addressing(start);
        Ok(Vec::new())
    }

    /// The module's name (mode 09 item 0A), e.g. "ECM-EngineControl".
    pub fn ecu_name(&mut self) -> Result<String> {
        self.info_bytes(0x0a).map(|b| printable(&b))
    }

    /// How long to wait for a complete response. Default 1 s.
    pub fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }

    /// The channel's description (adapter, port, network).
    pub fn info(&self) -> &ChannelInfo {
        match &self.link {
            Link::Can(c) => c.info(),
            Link::J1850(j) => j.info(),
        }
    }

    /// The CAN channel itself, for exchanges that are not OBD-II (a vendor's reprogramming
    /// protocol through a flash method); `None` on J1850. What is sent through it bypasses
    /// this client's addressing.
    pub fn can_channel(&mut self) -> Option<&mut dyn CanChannel> {
        match &mut self.link {
            Link::Can(c) => Some(c.as_mut()),
            Link::J1850(_) => None,
        }
    }

    /// Take the adapter off the bus.
    pub fn close(&mut self) -> Result<()> {
        match &mut self.link {
            Link::Can(c) => c.close()?,
            Link::J1850(j) => j.close()?,
        }
        Ok(())
    }

    /// Send a service request and return the response payload after the echoed service byte.
    /// `0x01, [pid]` → the bytes after `0x41 pid`.
    ///
    /// Answers left over from earlier requests (a broadcast is answered by every module, and
    /// only one answer is read) are dropped before sending, and an answer that does not echo
    /// this request (its service, and its PID / identifier where the service echoes one) is
    /// skipped, so a late answer is never taken for this one.
    pub fn request(&mut self, service: u8, data: &[u8]) -> Result<Vec<u8>> {
        self.drain();
        let mut payload = Vec::with_capacity(1 + data.len());
        payload.push(service);
        payload.extend_from_slice(data);
        let ch = match &mut self.link {
            Link::Can(c) => c,
            Link::J1850(_) => return self.request_j1850(service, data),
        };
        isotp::send(&mut **ch, self.req_id, &payload)?;
        let deadline = std::time::Instant::now() + self.timeout;
        let echo = &data[..echo_len(service).min(data.len())];
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return Err(Error::Timeout);
            }
            let resp = isotp::recv_answering(&mut **ch, self.resp_id, self.fc_id, left, &leftover_fc)?;
            match resp.first() {
                Some(0x7f) if resp.get(1) == Some(&service) => {
                    return Err(Error::Negative { service, code: resp.get(2).copied().unwrap_or(0) });
                }
                Some(&s) if s == service + 0x40 && resp.get(1..1 + echo.len()) == Some(echo) => {
                    return Ok(resp[1..].to_vec());
                }
                // Someone else's answer, or a late one: keep waiting for ours.
                Some(_) => continue,
                None => return Err(Error::Protocol("empty response".into())),
            }
        }
    }

    /// Drop frames already waiting (answers nobody read), granting flow control to any module
    /// still starting a multi-frame answer. Bounded, for a busy bus.
    fn drain(&mut self) {
        let ch = match &mut self.link {
            Link::Can(c) => c,
            Link::J1850(j) => {
                for _ in 0..256 {
                    if !matches!(j.recv(Duration::ZERO), Ok(Some(_))) {
                        break;
                    }
                }
                return;
            }
        };
        for _ in 0..256 {
            match ch.recv(Duration::ZERO) {
                Ok(Some(r)) => {
                    let first = r.frame.payload().first().is_some_and(|b| b >> 4 == 1);
                    if let Some(fc) = leftover_fc(&r.frame).filter(|_| first) {
                        let _ = ch.send(&isotp::frame(fc, &[0x30, 0, 0, 0x55, 0x55, 0x55, 0x55, 0x55]));
                    }
                }
                _ => break,
            }
        }
    }

    /// Read a mode-01 PID and decode it. Unknown PIDs come back with `NaN` and their raw bytes.
    pub fn read_pid(&mut self, id: u8) -> Result<Reading> {
        let payload = self.request(SVC_CURRENT_DATA, &[id])?;
        // payload is [pid, data...]; the ECU echoes the PID it answered.
        match payload.split_first() {
            Some((&echoed, data)) if echoed == id => Ok(decode(id, data)),
            _ => Err(Error::Protocol(format!("response did not echo PID {id:#04x}"))),
        }
    }

    /// Read one freeze-frame PID: service 02, the PID, and the frame number; returns the value
    /// bytes after the echoed PID and frame.
    fn freeze_bytes(&mut self, pid: u8, frame: u8) -> Result<Vec<u8>> {
        let payload = self.request(SVC_FREEZE_FRAME, &[pid, frame])?;
        // payload is [pid, frame, data...]; drop the two echoes.
        Ok(payload.get(2..).unwrap_or(&[]).to_vec())
    }

    /// Read the freeze frame: the trouble code that triggered it and the PID values captured at
    /// that moment. Frame 0 is the standard one.
    pub fn freeze_frame(&mut self, frame: u8) -> Result<FreezeFrame> {
        // PID 02 holds the DTC that caused the freeze frame.
        let dtc = self.freeze_bytes(0x02, frame).ok().and_then(|d| (d.len() >= 2 && (d[0] != 0 || d[1] != 0)).then(|| Dtc::from_bytes(d[0], d[1])));
        // The support bitmaps (queried in mode 02) say which PIDs were frozen.
        let mut pids = Vec::new();
        let mut base = 0x00u8;
        loop {
            let data = match self.freeze_bytes(base, frame) {
                Ok(d) if d.len() >= 4 => d,
                _ => break,
            };
            let bits = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
            for i in 0..32 {
                let pid = base + 1 + i as u8;
                if bits & (1 << (31 - i)) != 0 && pid % 0x20 != 0 && pid != 0x02 {
                    pids.push(pid);
                }
            }
            if bits & 1 == 0 || base >= 0xc0 {
                break;
            }
            base += 0x20;
        }
        let readings = pids
            .into_iter()
            .filter_map(|pid| {
                let d = self.freeze_bytes(pid, frame).ok()?;
                // data is [pid-echo already dropped]; freeze_bytes returns value bytes.
                Some(decode(pid, &d))
            })
            .collect();
        Ok(FreezeFrame { frame, dtc, readings })
    }

    /// Read trouble codes from a DTC service (stored 0x03, pending 0x07, permanent 0x0A). On
    /// CAN the response is a count byte then that many two-byte codes.
    pub fn read_dtcs(&mut self, service: u8) -> Result<Vec<Dtc>> {
        let data = self.request(service, &[])?;
        let count = usize::from(data.first().copied().unwrap_or(0));
        Ok(data
            .get(1..)
            .unwrap_or(&[])
            .chunks(2)
            .take(count)
            .filter(|c| c.len() == 2 && (c[0] != 0 || c[1] != 0))
            .map(|c| Dtc::from_bytes(c[0], c[1]))
            .collect())
    }

    /// Clear stored trouble codes, freeze frames, and readiness (mode 04). The engine should
    /// be off and the key on; some ECUs refuse while running.
    pub fn clear_dtcs(&mut self) -> Result<()> {
        self.request(SVC_CLEAR, &[])?;
        Ok(())
    }

    /// Read a mode-09 vehicle-information item, returning the data bytes after the PID echo and
    /// item count.
    pub fn info_bytes(&mut self, pid: u8) -> Result<Vec<u8>> {
        let payload = self.request(SVC_VEHICLE_INFO, &[pid])?;
        // payload is [pid, count, data...]; drop the pid echo and the item count.
        Ok(payload.get(2..).unwrap_or(&[]).to_vec())
    }

    /// The mode 09 items the ECU says it has (09 00): bit 31 PID 01 … bit 0 PID 20. The bitmap
    /// is the answer's last four bytes (J1850 puts a message count before them, CAN not).
    pub fn vehicle_info_supported(&mut self) -> Result<u32> {
        let p = self.request(SVC_VEHICLE_INFO, &[0x00])?;
        match p.len() {
            n if n >= 5 => Ok(u32::from_be_bytes([p[n - 4], p[n - 3], p[n - 2], p[n - 1]])),
            _ => Err(Error::Protocol(format!("mode 09 PID 00 answered {p:02X?}"))),
        }
    }

    /// Read the ECU's identity (mode 09): VIN, calibration IDs, CVNs, ECU name — those it says
    /// it has (09 00), all of them if it does not say. Missing items come back empty.
    pub fn vehicle_info(&mut self) -> VehicleInfo {
        self.identity(true)
    }

    /// [`Obd::vehicle_info`], asking for the VIN only with `vin`: without it the vehicle's
    /// number never crosses the bus or reaches a log. A module that refuses mode 09 as a service
    /// it does not have (7F 09 11) is asked for nothing more.
    pub fn identity(&mut self, vin: bool) -> VehicleInfo {
        let supported = match self.vehicle_info_supported() {
            Ok(bits) => Some(bits),
            Err(Error::Negative { code: 0x11, .. }) => return VehicleInfo::default(),
            Err(_) => None,
        };
        let has = |pid: u8| (vin || pid != 0x02) && supported.is_none_or(|bits| bits & (1 << (32 - u32::from(pid))) != 0);
        let item = |o: &mut Self, pid: u8| if has(pid) { o.info_bytes(pid) } else { Err(Error::Timeout) };
        let (vin, cal, cvn, name) = (item(self, 0x02), item(self, 0x04), item(self, 0x06), item(self, 0x0a));
        let text = printable;
        // CAL IDs and CVNs come in fixed-width blocks (16 and 4 bytes).
        let blocks = |b: &[u8], w: usize, f: &dyn Fn(&[u8]) -> String| -> Vec<String> { b.chunks(w).map(f).filter(|s| !s.is_empty()).collect() };
        VehicleInfo {
            vin: vin.map(|b| text(&b)).unwrap_or_default(),
            cal_ids: cal.map(|b| blocks(&b, 16, &text)).unwrap_or_default(),
            cvns: cvn.map(|b| blocks(&b, 4, &|c| c.iter().map(|x| format!("{x:02X}")).collect())).unwrap_or_default(),
            ecu_name: name.map(|b| text(&b)).unwrap_or_default(),
        }
    }

    /// The engine speed the first module reports (mode 01 PID 0C), rpm; `None` if it does not
    /// answer. For what may only be done with the engine stopped.
    pub fn engine_rpm(&mut self) -> Option<f64> {
        self.read_pid(0x0c).ok().map(|r| r.value).filter(|v| v.is_finite())
    }

    /// Enter a diagnostic session (service 0x10). The manufacturer-enhanced parameters need
    /// [`NISSAN_ENHANCED_SESSION`]; the session then stays open for a few seconds, refreshed by
    /// activity. This is a session switch, not security access.
    pub fn enter_session(&mut self, sub: u8) -> Result<()> {
        self.request(SVC_SESSION, &[sub])?;
        Ok(())
    }

    /// Read an enhanced data identifier (service 0x22). Returns the data bytes after the echoed
    /// DID. Requires the vendor's enhanced session to be open (see [`Obd::enter_session`]).
    pub fn read_did(&mut self, did: u16) -> Result<Vec<u8>> {
        let payload = self.request(SVC_READ_DID, &[(did >> 8) as u8, did as u8])?;
        // payload is [did-hi, did-lo, data...].
        Ok(payload.get(2..).unwrap_or(&[]).to_vec())
    }

    /// Read the I/M readiness monitors (mode 01 PID 01).
    pub fn readiness(&mut self) -> Result<Readiness> {
        let payload = self.request(SVC_CURRENT_DATA, &[0x01])?;
        // payload is [pid, A, B, C, D].
        Ok(readiness::decode(payload.get(1..).unwrap_or(&[])))
    }

    /// The set of mode-01 PIDs the ECU reports as supported, by querying the support bitmaps
    /// (PID 0x00, 0x20, 0x40, …). Returns the supported PID numbers, ascending.
    pub fn supported_pids(&mut self) -> Result<Vec<u8>> {
        let mut found = Vec::new();
        let mut base = 0x00u8;
        loop {
            let data = match self.read_pid(base) {
                Ok(r) => r.raw,
                Err(Error::Negative { .. }) | Err(Error::Timeout) => break,
                Err(e) => return Err(e),
            };
            if data.len() < 4 {
                break;
            }
            let bits = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
            for i in 0..32 {
                let pid = base + 1 + i as u8;
                // Bit set means supported; but the 0x20/0x40/… positions are the "next bitmap"
                // markers, not data PIDs, so leave them out of the data list.
                if bits & (1 << (31 - i)) != 0 && pid % 0x20 != 0 {
                    found.push(pid);
                }
            }
            // The lowest bit of each bitmap marks "the next bitmap PID is supported".
            if bits & 1 == 0 || base >= 0xc0 {
                break;
            }
            base += 0x20;
        }
        Ok(found)
    }
}

/// Where flow control goes for an answer frame from a module the client is not reading: a
/// broadcast is answered by every module, and one that answers in several frames waits for
/// flow control (serving nothing else meanwhile) until it is granted, as ISO 15765-4 has the
/// tester do for each. `None` for frames that are no module's answer.
fn leftover_fc(f: &patina_core::CanFrame) -> Option<u32> {
    Module::from_id(f.id).filter(|m| m.response_id() == f.id && f.extended == (m.addressing() == Addressing::Extended)).map(Module::request_id)
}

/// How many request bytes after the service a positive answer echoes: the PID (modes 01, 02,
/// 09), the session (0x10), the local id (0x21), the two-byte identifier (0x22).
pub(crate) fn echo_len(service: u8) -> usize {
    match service {
        SVC_CURRENT_DATA | SVC_FREEZE_FRAME | SVC_VEHICLE_INFO | SVC_SESSION | 0x21 => 1,
        SVC_READ_DID => 2,
        _ => 0,
    }
}

/// The printable ASCII in `b`, trimmed.
fn printable(b: &[u8]) -> String {
    b.iter().filter(|&&c| (0x20..=0x7e).contains(&c)).map(|&c| c as char).collect::<String>().trim().to_string()
}

/// Decode raw PID bytes through the catalog.
fn decode(id: u8, data: &[u8]) -> Reading {
    match lookup(id) {
        Some(p) => Reading { pid: id, name: p.name, value: (p.decode)(data), unit: p.unit, raw: data.to_vec() },
        None => Reading { pid: id, name: "unknown", value: f64::NAN, unit: "", raw: data.to_vec() },
    }
}

/// A few negative-response codes in words.
pub(crate) fn nrc(code: u8) -> &'static str {
    match code {
        0x11 => "service not supported",
        0x12 => "sub-function not supported",
        0x14 => "response too long",
        0x22 => "conditions not correct",
        0x31 => "request out of range",
        0x33 => "security access denied",
        0x78 => "response pending",
        _ => "see ISO 14229",
    }
}

#[cfg(test)]
mod tests {
    use super::{Addressing, Module};

    #[test]
    fn modules_are_named_by_either_id() {
        let tcu = Module::parse("7E9").unwrap();
        assert_eq!(Module::parse("0x7e1"), Some(tcu));
        assert_eq!((tcu.request_id(), tcu.response_id(), tcu.to_string()), (0x7e1, 0x7e9, "7E9".to_string()));
        assert_eq!(tcu.addressing(), Addressing::Standard);
        assert_eq!(Module::from_id(0x7df), None);
        assert_eq!(Module::parse("7F0"), None);
        assert_eq!(Module::new(8), None);
    }

    #[test]
    fn modules_with_29_bit_ids() {
        let tcu = Module::parse("18DAF118").unwrap();
        assert_eq!(Module::parse("0x18da18f1"), Some(tcu));
        assert_eq!(Module::extended(0x18), Some(tcu));
        assert_eq!((tcu.request_id(), tcu.response_id(), tcu.to_string()), (0x18da_18f1, 0x18da_f118, "18DAF118".to_string()));
        assert_eq!((tcu.addressing(), tcu.address()), (Addressing::Extended, 0x18));
        // The broadcast id and the tester's own address are not modules.
        assert_eq!(Module::parse("18DB33F1"), None);
        assert_eq!(Module::parse("18DAF1F1"), None);
        assert_eq!(Module::extended(0xf1), None);
        assert_eq!(Addressing::Extended.first_module().to_string(), "18DAF110");
        // An 11-bit module sorts before a 29-bit one.
        assert!(Module::new(7).unwrap() < Module::extended(0).unwrap());
    }
}
