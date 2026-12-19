//! `nissan-ncs-can`: reading and reprogramming Nissan SH705x ECMs over CAN through their own
//! boot loader (the "NCS" protocol RomRaider and nissutils call it by).
//!
//! What the steps send, and what the controller answers (the 9GC4B, a 2011 Armada VK56DE ECM,
//! decoded from its image and run in Patina's emulator [O]; the same loader AllDogs decoded on
//! the 9CJ3A and flashed on the bench [W], `8hp-d40-ecm-flash`):
//!
//! | step | request | answer |
//! |---|---|---|
//! | read | `10 C0`, `10 FB`, then `23 a3 a2 a1 a0 00 n` (n ≤ 0x3F) | `63` + n bytes |
//! | unlock | `10 85`; `27 81` (the application hands off to the loader at 0x2514, which issues the seed); `27 82 k3 k2 k1 k0` | `50 85`, `67 81 s3 s2 s1 s0`, `67 82` |
//! | erase | `31 81 82 F0 5A` (blocks 8–15), then `31 81 01` until done | `71 81 …`, last byte 01 busy, 02 done |
//! | write | `34 82 a2 a1 a0 80` + 128 bytes coded + `~crc` low byte first | `74 …` last byte 02 |
//! | verify | `31 82 00`, then `31 82 01` | last byte 01 busy, 02 both sums good |
//! | finish | `34 83 00 00 00 30` + a 48-byte record + `~crc`; `10 81` | `74 …` 02 |
//!
//! The payload is coded word by word with [`enc1`] and the scode, the u32 the controller keeps
//! in its boot block (0x5FE0); the loader decodes it with [`dec1`] (0x42B0) and checks each
//! frame with [`crc16`] (0x1490): over the frame and its complemented CRC the residue is
//! 0xF0B8. The loader accepts any key in `27 82` while its key slots are erased (W = 0xFFFF);
//! with a slot programmed it wants a key from a random word Patina cannot know, so the method
//! refuses such an ECM rather than guess.

use std::time::Duration;

use patina_flash::method::{Method, Target};
use patina_obd::isotp;
use patina_transport::CanChannel;

/// The method's name in controller definitions.
pub const METHOD: &str = "nissan-ncs-can";

// ---------------------------------------------------------------- the codec

/// One half of the coding: the loader's own arithmetic (16-bit), as in its decode routine.
pub fn mess1(a: u16, b: u16, x: u16) -> u16 {
    let v2 = u32::from(x.wrapping_add(b));
    let v3 = v2 << 2;
    (((v3 >> 16) + v2 + v3).wrapping_sub(1) as u16) ^ a
}

/// The other half.
pub fn mess2(a: u16, b: u16, x: u16) -> u16 {
    let v0 = u32::from(x.wrapping_add(b));
    let v1 = v0 << 1;
    let v2 = ((v1 >> 16) + v0 + v1).wrapping_sub(1) & 0xffff;
    let v3 = v2 << 4;
    let v4 = v3 + (v3 >> 16);
    (u32::from(a) ^ v4 ^ v2) as u16
}

/// Code one word for the loader with `code` (the scode).
pub fn enc1(data: u32, code: u32) -> u32 {
    let (dh, dl) = ((data >> 16) as u16, data as u16);
    let kl = mess1(dh, dl, (code >> 16) as u16);
    let kh = mess2(dl, kl, code as u16);
    u32::from(kh) << 16 | u32::from(kl)
}

/// Decode one word, as the loader does: `dec1(enc1(w, c), c) == w`.
pub fn dec1(data: u32, code: u32) -> u32 {
    let (dh, dl) = ((data >> 16) as u16, data as u16);
    let kl = mess2(dh, dl, code as u16);
    let kh = mess1(dl, kl, (code >> 16) as u16);
    u32::from(kh) << 16 | u32::from(kl)
}

/// CRC-16 as the loader computes it: reflected polynomial 0x8408, from 0xFFFF, no final xor.
pub fn crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xffff;
    for &b in data {
        let mut byte = b;
        for _ in 0..8 {
            crc = if (crc ^ u16::from(byte)) & 1 != 0 { (crc >> 1) ^ 0x8408 } else { crc >> 1 };
            byte >>= 1;
        }
    }
    crc
}

/// The residue [`crc16`] gives over a frame followed by its complemented CRC.
pub const RESIDUE: u16 = 0xf0b8;

/// `frame` with its complemented CRC appended, low byte first.
pub fn with_crc(mut frame: Vec<u8>) -> Vec<u8> {
    let c = !crc16(&frame);
    frame.extend_from_slice(&c.to_le_bytes());
    frame
}

/// The write request for one block: its 24-bit address, the data coded word by word.
pub fn block_frame(addr: u32, data: &[u8], scode: u32) -> Vec<u8> {
    let mut f = vec![0x34, 0x82, (addr >> 16) as u8, (addr >> 8) as u8, addr as u8, data.len() as u8];
    for w in data.chunks(4) {
        let v = u32::from_be_bytes([w[0], w[1], w[2], w[3]]);
        f.extend_from_slice(&enc1(v, scode).to_be_bytes());
    }
    with_crc(f)
}

/// The finishing request: the record the loader logs, not coded.
pub fn record_frame(record: &[u8]) -> Vec<u8> {
    let mut f = vec![0x34, 0x83, 0, 0, 0, record.len() as u8];
    f.extend_from_slice(record);
    with_crc(f)
}

// ---------------------------------------------------------------- the method's parameters

/// `[flash.params]` of a definition naming this method.
#[derive(Debug, Clone)]
pub struct Params {
    pub request: u32,
    pub response: u32,
    /// Where the controller keeps its scode (in the boot block, which is never written).
    pub scode_at: u64,
    /// The loader's key slots: the first word not 0xFFFF is the key word W.
    pub key_slots: Vec<u64>,
    /// Bytes after `31 81` that start the erase.
    pub erase: Vec<u8>,
    /// Where the record the finish logs is copied from (the controller's own last one), and
    /// its length.
    pub record_at: u64,
    pub record_len: usize,
    /// Largest read (`23`) the application answers.
    pub read_max: usize,
    pub block: usize,
    /// Bytes the image must hold for the boot code to start it afterwards (the start magic).
    pub start: Vec<(u64, Vec<u8>)>,
}

fn int(t: &toml::Table, k: &str) -> Result<u64, String> {
    t.get(k).and_then(toml::Value::as_integer).and_then(|v| u64::try_from(v).ok()).ok_or_else(|| format!("[flash.params] {k}: a non-negative integer"))
}

fn hex(s: &str, what: &str) -> Result<Vec<u8>, String> {
    let h: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    (0..h.len())
        .step_by(2)
        .map(|i| h.get(i..i + 2).and_then(|x| u8::from_str_radix(x, 16).ok()))
        .collect::<Option<Vec<u8>>>()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| format!("[flash.params] {what}: hex bytes"))
}

impl Params {
    /// The keys `[flash.params]` may hold.
    pub const KEYS: [&'static str; 10] = ["request", "response", "scode_at", "key_slots", "erase", "record_at", "record_len", "read_max", "block", "start"];

    /// The parameters, refusing a key this method does not read and a block size the
    /// loader cannot take.
    pub fn checked(t: &toml::Table) -> Result<Params, String> {
        if let Some(k) = t.keys().find(|k| !Self::KEYS.contains(&k.as_str())) {
            return Err(format!("[flash.params] {k}: not a setting of {METHOD} (it takes: {})", Self::KEYS.join(", ")));
        }
        let p = Self::from(t)?;
        if p.block == 0 || p.block > 0xff || p.block % 4 != 0 {
            return Err(format!("[flash.params] block {}: a multiple of 4 up to 252", p.block));
        }
        Ok(p)
    }

    pub fn from(t: &toml::Table) -> Result<Params, String> {
        let list = |k: &str| -> Result<Vec<u64>, String> {
            t.get(k)
                .and_then(toml::Value::as_array)
                .ok_or_else(|| format!("[flash.params] {k}: a list"))?
                .iter()
                .map(|v| v.as_integer().and_then(|v| u64::try_from(v).ok()).ok_or_else(|| format!("[flash.params] {k}: integers")))
                .collect()
        };
        let start = t
            .get("start")
            .and_then(toml::Value::as_array)
            .ok_or("[flash.params] start: a list of { at, bytes }")?
            .iter()
            .map(|v| {
                let at = v.get("at").and_then(toml::Value::as_integer).and_then(|v| u64::try_from(v).ok()).ok_or("[flash.params] start: at")?;
                let b = hex(v.get("bytes").and_then(toml::Value::as_str).ok_or("[flash.params] start: bytes")?, "start bytes")?;
                Ok((at, b))
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(Params {
            request: int(t, "request")? as u32,
            response: int(t, "response")? as u32,
            scode_at: int(t, "scode_at")?,
            key_slots: list("key_slots")?,
            erase: hex(t.get("erase").and_then(toml::Value::as_str).ok_or("[flash.params] erase: hex bytes")?, "erase")?,
            record_at: int(t, "record_at")?,
            record_len: int(t, "record_len")? as usize,
            read_max: int(t, "read_max")? as usize,
            block: int(t, "block")? as usize,
            start,
        })
    }

    /// The scode in an image of the controller's.
    pub fn scode(&self, image: &[u8]) -> Option<u32> {
        let a = self.scode_at as usize;
        Some(u32::from_be_bytes(image.get(a..a + 4)?.try_into().ok()?))
    }

    /// The loader's key word: the first programmed key slot, 0xFFFF when none is.
    pub fn key_word(&self, image: &[u8]) -> Option<u16> {
        let mut w = 0xffff;
        for &a in &self.key_slots {
            let v = u16::from_be_bytes(image.get(a as usize..a as usize + 2)?.try_into().ok()?);
            if v != 0xffff {
                w = v;
                break;
            }
        }
        Some(w)
    }
}

// ---------------------------------------------------------------- talking to it

/// One request and its answer, waiting through "response pending" (7F xx 78). A negative
/// answer is an error naming the service and code. Waits are on the channel's clock.
fn ask(ch: &mut dyn CanChannel, p: &Params, req: &[u8], timeout: Duration) -> Result<Vec<u8>, String> {
    isotp::send_with_flow(ch, p.request, p.response, req, Duration::from_secs(1)).map_err(|e| format!("sending {:02X}: {e}", req[0]))?;
    let deadline = ch.now() + timeout;
    loop {
        let left = deadline.saturating_duration_since(ch.now());
        if left.is_zero() {
            return Err(format!("no answer to {}", head(req)));
        }
        let r = isotp::recv(ch, p.response, p.request, left).map_err(|e| format!("{} → {e}", head(req)))?;
        match r.as_slice() {
            [0x7f, _, 0x78, ..] => continue,
            [0x7f, s, c, ..] => return Err(format!("{} refused: service {s:02X}, code {c:02X}", head(req))),
            _ if r.first() == Some(&(req[0] | 0x40)) => return Ok(r),
            _ => return Err(format!("{} answered {}", head(req), head(&r))),
        }
    }
}

fn head(b: &[u8]) -> String {
    let mut s: Vec<String> = b.iter().take(8).map(|x| format!("{x:02X}")).collect();
    if b.len() > 8 {
        s.push("…".into());
    }
    s.join(" ")
}

/// Poll a routine (`31 81 01` erase, `31 82 01` verify) until it stops answering busy (01).
fn poll(ch: &mut dyn CanChannel, p: &Params, req: &[u8], limit: Duration) -> Result<u8, String> {
    let start = ch.now();
    loop {
        let r = ask(ch, p, req, Duration::from_secs(5))?;
        let last = *r.last().unwrap_or(&0);
        if last != 0x01 {
            return Ok(last);
        }
        if ch.now().saturating_duration_since(start) > limit {
            return Err(format!("{} still busy after {} s", head(req), limit.as_secs()));
        }
        patina_flash::method::listen(ch, Duration::from_millis(100));
    }
}

/// The Nissan NCS method.
pub struct Ncs;

impl Ncs {
    fn params(t: &Target) -> Result<Params, String> {
        Params::from(&t.flash.params)
    }
}

impl Method for Ncs {
    fn id(&self) -> &'static str {
        METHOD
    }

    fn check_params(&self, params: &toml::Table) -> Result<(), String> {
        Params::checked(params).map(|_| ())
    }

    fn read(&self, ch: &mut dyn CanChannel, t: &Target, addr: u64, len: u64, progress: &mut dyn FnMut(u64)) -> Result<Vec<u8>, String> {
        let p = Self::params(t)?;
        let short = Duration::from_millis(1500);
        ask(ch, &p, &[0x10, 0xc0], short)?;
        ask(ch, &p, &[0x10, 0xfb], short)?;
        let mut out = Vec::with_capacity(len as usize);
        let mut a = addr;
        while (out.len() as u64) < len {
            let n = (p.read_max as u64).min(len - out.len() as u64);
            let req = [0x23, (a >> 24) as u8, (a >> 16) as u8, (a >> 8) as u8, a as u8, 0, n as u8];
            // A lost frame is not a failed read: ask once more.
            let r = ask(ch, &p, &req, short).or_else(|_| ask(ch, &p, &req, short))?;
            if r.len() != 1 + n as usize {
                return Err(format!("reading {a:#x}: {} bytes came back, not {n}", r.len().saturating_sub(1)));
            }
            out.extend_from_slice(&r[1..]);
            a += n;
            if out.len() % 0x4000 < n as usize || out.len() as u64 == len {
                progress(out.len() as u64);
            }
        }
        Ok(out)
    }

    fn check(&self, t: &Target, backup: &[u8], image: &[u8]) -> Result<(), String> {
        let p = Self::params(t)?;
        if p.block == 0 || p.block > 0xff || p.block % 4 != 0 {
            return Err(format!("[flash.params] block {}: a multiple of 4 up to 252", p.block));
        }
        match p.key_word(backup) {
            Some(0xffff) => {}
            Some(w) => {
                return Err(format!(
                    "the ECM's loader has a key programmed (W = {w:04X}): its key depends on a random word Patina cannot know, so it refuses rather than guess"
                ));
            }
            None => return Err("the key slots are outside the image".into()),
        }
        p.scode(backup).ok_or("the scode is outside the image")?;
        for (at, b) in &p.start {
            if image.get(*at as usize..*at as usize + b.len()) != Some(b.as_slice()) {
                return Err(format!("the image lacks the start magic at {at:#x}: its boot code would not start it, the ECM would stay in its loader"));
            }
        }
        if backup.get(p.record_at as usize..p.record_at as usize + p.record_len).is_none() {
            return Err("the record is outside the image".into());
        }
        Ok(())
    }

    fn unlock(&self, ch: &mut dyn CanChannel, t: &Target, _backup: &[u8]) -> Result<(), String> {
        let p = Self::params(t)?;
        ask(ch, &p, &[0x10, 0x85], Duration::from_secs(2))?;
        // The application hands off to the loader, which answers with the seed.
        let seed = ask(ch, &p, &[0x27, 0x81], Duration::from_secs(5))?;
        if seed.len() != 6 {
            return Err(format!("27 81 answered {}, not a seed", head(&seed)));
        }
        // Key slots erased: any key is taken (check() made sure).
        ask(ch, &p, &[0x27, 0x82, 0, 0, 0, 0], Duration::from_secs(2))?;
        Ok(())
    }

    fn erase(&self, ch: &mut dyn CanChannel, t: &Target) -> Result<(), String> {
        let p = Self::params(t)?;
        let mut req = vec![0x31, 0x81];
        req.extend_from_slice(&p.erase);
        ask(ch, &p, &req, Duration::from_secs(5))?;
        match poll(ch, &p, &[0x31, 0x81, 0x01], Duration::from_secs(120))? {
            0x02 => Ok(()),
            s => Err(format!("the erase ended with status {s:02X}")),
        }
    }

    fn write(&self, ch: &mut dyn CanChannel, t: &Target, addr: u64, data: &[u8]) -> Result<(), String> {
        let p = Self::params(t)?;
        let scode = p.scode(t.backup.ok_or("no backup")?).ok_or("no scode")?;
        let r = ask(ch, &p, &block_frame(addr as u32, data, scode), Duration::from_secs(3))?;
        match r.last() {
            Some(0x02) => Ok(()),
            _ => Err(format!("answered {}", head(&r))),
        }
    }

    fn block(&self, t: &Target) -> usize {
        Self::params(t).map_or(0, |p| p.block)
    }

    fn verify(&self, ch: &mut dyn CanChannel, t: &Target) -> Result<(), String> {
        let p = Self::params(t)?;
        ask(ch, &p, &[0x31, 0x82, 0x00], Duration::from_secs(5))?;
        match poll(ch, &p, &[0x31, 0x82, 0x01], Duration::from_secs(60))? {
            0x02 => Ok(()),
            s => Err(format!("the loader's own check failed (status {s:02X}: 4 its calibration sum, 8 its program sum)")),
        }
    }

    fn finish(&self, ch: &mut dyn CanChannel, t: &Target, backup: &[u8]) -> Result<(), String> {
        let p = Self::params(t)?;
        let at = p.record_at as usize;
        let r = ask(ch, &p, &record_frame(&backup[at..at + p.record_len]), Duration::from_secs(5))?;
        if r.last() != Some(&0x02) {
            return Err(format!("finishing answered {}", head(&r)));
        }
        // The reset: the loader may restart before it answers.
        let _ = ask(ch, &p, &[0x10, 0x81], Duration::from_millis(500));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coding_round_trips_and_frames_leave_the_residue() {
        for (i, w) in [0u32, 1, 0xdead_beef, 0xffff_ffff, 0x1234_5678].into_iter().enumerate() {
            let code = 0x8a89_4a07u32.rotate_left(i as u32 * 7);
            assert_eq!(dec1(enc1(w, code), code), w);
        }
        let f = block_frame(0x8200, &[0x5a; 128], 0x8a89_4a07);
        assert_eq!(f.len(), 136);
        assert_eq!(crc16(&f), RESIDUE);
        assert_eq!(crc16(&record_frame(&[0; 0x30])), RESIDUE);
    }

    #[test]
    fn the_definitions_params_are_checked_key_by_key() {
        let lib = patina_defs::Library::load(concat!(env!("CARGO_MANIFEST_DIR"), "/../../defs")).unwrap();
        let flashed: Vec<_> = lib.controllers().values().filter_map(|c| c.flash.as_ref()).filter(|f| f.method == METHOD).collect();
        assert!(!flashed.is_empty());
        for f in &flashed {
            Ncs.check_params(&f.params).unwrap();
        }
        let mut t = flashed[0].params.clone();
        t.insert("blok".into(), toml::Value::Integer(128));
        assert!(Ncs.check_params(&t).unwrap_err().contains("blok: not a setting"));
        t.remove("blok");
        t.insert("block".into(), toml::Value::Integer(130));
        assert!(Ncs.check_params(&t).unwrap_err().contains("a multiple of 4"));
    }
}
