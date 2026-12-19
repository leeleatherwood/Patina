//! What a vendor crate adds to Patina, behind one trait: the behaviour of its controllers in the
//! simulator, its flash methods and its enhanced diagnostics. A program is built with a list of
//! vendors (`patina_cli::run`, `patina_gui::run`, `patina_bench::run`); the definitions then
//! select what they need from it by name (`behavior = "…"`, `[flash] method = "…"`).

use std::sync::OnceLock;

use patina_flash::method::Methods;
use patina_obd::vendor::VendorDiagnostics;
use patina_sim::Behaviors;

/// One vendor crate's contribution.
pub trait Vendor: Sync {
    /// Register its simulated controller behaviours.
    fn behaviors(&self, behaviors: &mut Behaviors);
    /// Register its flash methods.
    fn flash(&self, methods: &mut Methods);
    /// Its enhanced diagnostics, if it has any.
    fn diagnostics(&self) -> Option<Box<dyn VendorDiagnostics>>;
}

static INSTALLED: OnceLock<&'static [&'static dyn Vendor]> = OnceLock::new();

/// Make `vendors` the program's vendor list, once, for what can only reach it through the
/// process: channels a transport registry opens by URI (`drive:`). The first call wins.
pub fn install(vendors: &'static [&'static dyn Vendor]) {
    let _ = INSTALLED.set(vendors);
}

/// The program's vendor list ([`install`]); empty before it is installed.
pub fn installed() -> &'static [&'static dyn Vendor] {
    INSTALLED.get().copied().unwrap_or_default()
}

/// The behaviours of every vendor in `vendors`.
pub fn behaviors(vendors: &[&dyn Vendor]) -> Behaviors {
    let mut b = Behaviors::new();
    for v in vendors {
        v.behaviors(&mut b);
    }
    b
}

/// The flash methods of every vendor in `vendors`.
pub fn flash_methods(vendors: &[&dyn Vendor]) -> Methods {
    let mut m = Methods::default();
    for v in vendors {
        v.flash(&mut m);
    }
    m
}
