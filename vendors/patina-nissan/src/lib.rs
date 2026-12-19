//! Nissan vendor crate.
//!
//! What lives here is what cannot be data: the *behaviour* of Nissan controller families on
//! the bus. Message layouts, gear codings, timeouts and DTCs come from the definition files;
//! this crate supplies the logic that uses them.
//!
//! - `nissan-legacy-ecm`: the VQ40DE / VK56DE-generation ECM ([`ecm::LegacyEcm`])
//! - `nissan-legacy-tcu`: a TCU speaking that ECM's protocol ([`tcu::LegacyTcu`])
//!
//! - `nissan-ncs-can`: reading and reprogramming SH705x ECMs through their CAN boot loader
//!   ([`ncs::Ncs`]), steps the core's flash engine (`patina_flash::method`) drives

pub mod codes;
pub mod consult;
pub mod ecm;
pub mod ncs;
pub mod tcu;

use patina_flash::method::Methods;
use patina_obd::vendor::VendorDiagnostics;
use patina_sim::Behaviors;

/// Behaviour names, as used by `behavior = "…"` in controller definitions.
pub const LEGACY_ECM: &str = "nissan-legacy-ecm";
pub const LEGACY_TCU: &str = "nissan-legacy-tcu";

/// This crate, as a program's list of vendors takes it.
pub struct Nissan;

impl patina_vendor::Vendor for Nissan {
    fn behaviors(&self, behaviors: &mut Behaviors) {
        behaviors.register_ecm(LEGACY_ECM, ecm::LegacyEcm::make);
        behaviors.register_tcu(LEGACY_TCU, tcu::LegacyTcu::make);
    }

    fn flash(&self, methods: &mut Methods) {
        methods.register(Box::new(ncs::Ncs));
    }

    fn diagnostics(&self) -> Option<Box<dyn VendorDiagnostics>> {
        Some(consult::diagnostics())
    }
}
