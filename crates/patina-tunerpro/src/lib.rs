//! TunerPro as an interface: read a TunerPro image file with a TunerPro definition (XDF), write
//! one back that TunerPro (and the tools that flash its files) can open.
//!
//! An XDF describes one image layout: where each table, constant and flag lives, how its
//! numbers scale, and the checksums. It does not say which images it fits, so reading an
//! image tries every definition in the folder ([`Xdf::describe`]):
//!
//! - the image's size must be the definition's;
//! - every checksum the definition names must hold on the image, which only happens when its
//!   segments are where the definition says. A checksum TunerPro leaves to a plugin is taken
//!   from Patina's own definition of the controller, when Patina has one with a checksum at
//!   the same place (GM's operating-system checksum is one);
//! - when Patina's own definitions identify the image (GM's operating-system number), the
//!   definitions that name that number come first, and the converted copy keeps the number
//!   so it describes only images of that operating system.
//!
//! Tables Patina already has a standard table for are mapped to it (`[[table.import]]` in `defs/tables/`); every other
//! table, constant and flag gets a vendor-scoped standard table, its quantities read from its
//! units. What Patina cannot represent yet (cells at their own addresses, scalings that use
//! other values, interleaved cells) is listed, never guessed.
//!
//! Every converted fact is graded `W`: a web source, not verified. The converted definition
//! travels with the image into the tune project, never into Patina's definitions: community
//! definitions often come without terms that allow sharing them.

mod checksum;
mod convert;
mod interface;
mod table;
mod units;
mod xdf;

pub use convert::{Converted, Misfit};
pub use interface::{Definitions, Fitting, TunerPro};
pub use xdf::Xdf;
