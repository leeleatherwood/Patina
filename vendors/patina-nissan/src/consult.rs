//! Nissan enhanced diagnostics — the "Consult"-level data behind the mode-22 identifiers.
//!
//! This is the Nissan implementation of [`patina_obd::vendor::VendorDiagnostics`]. On these
//! ECUs the enhanced data is exposed by a plain diagnostic-session switch (`10 C0`) — not
//! security access — after which `ReadDataByIdentifier` (service 0x22) answers across a dense
//! block of DIDs. Reading that data is owner-side diagnostics, the same a Consult tool does
//! over the OBD port; it is not a security bypass.
//!
//! ## Parameter names
//!
//! Each DID runs its own firmware handler that reads a RAM source and applies a scale, so a
//! name and formula come from reverse-engineering that handler — there is no single table to
//! lift, and none are taken from vehicle-definition files. `NAMED` holds the ones identified
//! so far; every other responding DID is still shown, raw, so nothing is hidden. Add entries
//! here as they are worked out.

use patina_obd::{
    Obd,
    vendor::{EnhancedReading, VendorDiagnostics},
};

/// The session that exposes the enhanced identifiers (`10 C0`). A session switch, not security.
const ENHANCED_SESSION: u8 = 0xc0;
/// The dense block of responding enhanced DIDs on this ECM generation. Read raw when not named.
const BLOCK: std::ops::RangeInclusive<u16> = 0x1100..=0x1140;

/// A reverse-engineered enhanced parameter: its DID, name, unit and how to decode the bytes.
struct Param {
    did: u16,
    name: &'static str,
    unit: &'static str,
    /// Decode the raw data bytes to a physical value, or `None` if they are too short.
    decode: fn(&[u8]) -> Option<f64>,
}

/// Enhanced parameters identified so far. (The long tail is shown raw until worked out.)
static NAMED: &[Param] = &[
    // DID 1209 returns the same scaled mass-air-flow value as standard PID 10 at idle, and its
    // handler reads the MAF RAM word (0xFFFF3F3C); 0.01 g/s per count.
    Param { did: 0x1209, name: "Mass air flow", unit: "g/s", decode: |b| (b.len() >= 2).then(|| u16::from_be_bytes([b[0], b[1]]) as f64 * 0.01) },
];

/// Nissan enhanced-diagnostics provider. Register it with a
/// [`patina_obd::vendor::VendorRegistry`] via [`diagnostics`].
pub struct Consult;

/// The Nissan enhanced-diagnostics provider, boxed for a registry.
pub fn diagnostics() -> Box<dyn VendorDiagnostics> {
    Box::new(Consult)
}

impl VendorDiagnostics for Consult {
    fn vendor(&self) -> &'static str {
        "Nissan (Consult)"
    }

    fn open_session(&self, obd: &mut Obd) -> patina_obd::Result<()> {
        obd.enter_session(ENHANCED_SESSION)
    }

    fn detect(&self, obd: &mut Obd) -> bool {
        // With the enhanced session open, a known enhanced DID answers.
        obd.read_did(0x1101).map(|v| !v.is_empty()).unwrap_or(false)
    }

    fn session_blocks_standard(&self) -> bool {
        // Holding 10 C0 suppresses standard mode-01 PIDs on this ECM, so the caller reads
        // enhanced data only while it is shown and lets the session lapse otherwise.
        true
    }

    fn read(&self, obd: &mut Obd) -> Vec<EnhancedReading> {
        // Refresh the session the caller opened, so it does not lapse during the block read.
        let _ = obd.enter_session(ENHANCED_SESSION);
        let mut out = Vec::new();
        // Named parameters first, decoded.
        for p in NAMED {
            if let Ok(raw) = obd.read_did(p.did) {
                out.push(EnhancedReading { id: format!("DID {:04X}", p.did), name: Some(p.name), unit: p.unit, value: (p.decode)(&raw), raw });
            }
        }
        // The rest of the enhanced block, shown raw (skip the ones already named above).
        for did in BLOCK {
            if NAMED.iter().any(|p| p.did == did) {
                continue;
            }
            if let Ok(raw) = obd.read_did(did) {
                if !raw.is_empty() {
                    out.push(EnhancedReading { id: format!("DID {did:04X}"), name: None, unit: "", value: None, raw });
                }
            }
        }
        out
    }
}
