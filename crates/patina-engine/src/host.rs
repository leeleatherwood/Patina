//! What every program hosting the engine offers, in one place, so the command line, the
//! desktop app and the bench give an AI and a person the same channels and interfaces.

use patina_flash::Interfaces;
use patina_transport::{AdapterKind, Registry};

/// The adapters Patina adds to the transport's own: the virtual vehicle (`sim:`, an
/// emulated controller image), an image in lockstep (`lockstep:`, read and reprogrammed on
/// the bench) and a simulated drive (`drive:`).
pub fn adapters() -> Vec<AdapterKind> {
    vec![patina_virtual::adapter_kind(), patina_virtual::lockstep::adapter_kind(), crate::drive::kind()]
}

/// The transport's adapters and [`adapters`].
pub fn registry() -> Registry {
    let mut r = Registry::with_builtin();
    for k in adapters() {
        r.register(k);
    }
    r
}

/// What Read and Write Vehicle offer: an image in lockstep as hardware, and the image-file
/// tools of RomRaider and TunerPro.
pub fn interfaces() -> Interfaces {
    let mut i = Interfaces::new();
    i.register(Box::new(patina_romraider::RomRaider::default()));
    i.register(Box::new(patina_tunerpro::TunerPro::default()));
    i.register(patina_flash::hardware(patina_virtual::lockstep::adapter_kind()));
    i
}
