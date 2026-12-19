//! Vendor-agnostic hook for manufacturer-enhanced diagnostics.
//!
//! Standard OBD-II (the modes in [`crate`]) is the same on every car. The *enhanced* data a
//! scan tool shows beyond that — Nissan's Consult parameters, Ford's PIDs, GM's, and so on —
//! is manufacturer-specific: a different unlock, different identifiers, different scaling. The
//! core stays agnostic by talking to a [`VendorDiagnostics`] provider through this trait; each
//! marque supplies one from its own crate (e.g. `patina-nissan`). A [`VendorRegistry`] holds
//! the providers that are compiled in and picks the one that recognizes the connected ECU, so
//! a Ford or Honda controller shows its own enhanced data with no change to the core or the UI.

use crate::Obd;

/// One enhanced parameter as read from the ECU: always the raw bytes, plus a name, unit and
/// decoded value when the provider has reverse-engineered them (otherwise shown raw).
#[derive(Debug, Clone)]
pub struct EnhancedReading {
    /// How it was addressed, for display, e.g. `"DID 1209"` or `"LocalID 01"`.
    pub id: String,
    /// The parameter name, once identified.
    pub name: Option<&'static str>,
    /// The unit of [`value`](Self::value), e.g. `"g/s"`; empty when unknown.
    pub unit: &'static str,
    /// The decoded value, when the provider knows the scaling.
    pub value: Option<f64>,
    /// The raw response bytes (after the echoed identifier).
    pub raw: Vec<u8>,
}

/// A manufacturer's enhanced-diagnostics support: how to unlock the enhanced data, how to
/// recognize its ECU, and what that data is. Implemented in the vendor crate, never in the core.
///
/// Opening the enhanced session is kept apart from reading on purpose: it moves the controller
/// out of its default diagnostic session (and on some ECUs suppresses the standard PIDs while it
/// is held), so a front end opens it only when asked to, and reads only once it is open.
pub trait VendorDiagnostics: Send + Sync {
    /// A short label for the UI, e.g. `"Nissan (Consult)"`.
    fn vendor(&self) -> &'static str;

    /// Open the enhanced session, if this vendor needs one (Nissan: `10 C0`). Also used to keep
    /// an open session alive. Default: nothing to open.
    fn open_session(&self, obd: &mut Obd) -> crate::Result<()> {
        let _ = obd;
        Ok(())
    }

    /// Whether this provider recognizes the connected ECU, asked right after
    /// [`open_session`](Self::open_session) succeeded (it may read a known identifier).
    fn detect(&self, obd: &mut Obd) -> bool;

    /// Whether holding the enhanced session suppresses standard mode-01 PIDs on this ECU, so the
    /// caller knows to read enhanced data only while it is being shown, and let the session lapse
    /// otherwise. Default: enhanced and standard data coexist.
    fn session_blocks_standard(&self) -> bool {
        false
    }

    /// Read every parameter this provider exposes — named and decoded where known, raw
    /// otherwise. Called only with the session open; the provider may refresh it (the same
    /// request as [`open_session`](Self::open_session)) so it does not lapse mid-read.
    fn read(&self, obd: &mut Obd) -> Vec<EnhancedReading>;
}

/// The vendor providers compiled into the application. Build one, register each marque's
/// provider, and let [`open`](Self::open) pick the one for the connected ECU.
#[derive(Default)]
pub struct VendorRegistry {
    providers: Vec<Box<dyn VendorDiagnostics>>,
}

impl VendorRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, provider: Box<dyn VendorDiagnostics>) {
        self.providers.push(provider);
    }

    /// The registered providers, in registration order.
    pub fn providers(&self) -> impl Iterator<Item = &dyn VendorDiagnostics> {
        self.providers.iter().map(|b| b.as_ref())
    }

    pub fn is_empty(&self) -> bool {
        self.providers.is_empty()
    }

    /// Open each provider's enhanced session in turn and return the index of the first that
    /// recognizes the connected ECU (its session is then open). `None` if none does.
    pub fn open(&self, obd: &mut Obd) -> Option<usize> {
        self.providers.iter().position(|p| p.open_session(obd).is_ok() && p.detect(obd))
    }

    pub fn get(&self, index: usize) -> Option<&dyn VendorDiagnostics> {
        self.providers.get(index).map(|b| b.as_ref())
    }
}
