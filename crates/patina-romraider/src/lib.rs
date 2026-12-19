//! RomRaider as an interface: read a RomRaider image file with RomRaider's definitions, write
//! one back that RomRaider (and the tools that flash its files) can open.
//!
//! RomRaider describes a controller's image in XML: per ROM, its identification and checksums
//! and where each table lives; per template (a ROM other ROMs name as their `base`), each
//! table's shape, storage, scaling and axes. Community projects keep such definitions for
//! many controllers; for Nissan, the NissanDefinitions project covers SH7055/SH7058 ECMs.
//!
//! Reading an image finds the ROM definition that identifies it ([`Definitions::describe`]) and
//! turns it into a Patina controller definition with a calibration map, plus the standard
//! tables that map uses ([`Definitions::convert`] does every ROM, to see what a set covers):
//!
//! - tables Patina already has a standard table for are mapped to it (`[[table.import]]` in `defs/tables/`), turned
//!   to Patina's axis order where needed;
//! - every other table gets a vendor-scoped standard table (`nissan.target_afr_map_8x8`), its
//!   quantities read from the definition's units;
//! - checksums become generic ones (Nissan's "std" and "alt" are a 32-bit sum and
//!   exclusive-or pair, "alt2" adds two 16-bit sums);
//! - what Patina cannot represent yet (switches, non-linear scalings, flipped tables) is
//!   listed, never guessed.
//!
//! Every converted fact is graded `W`: a web source, not verified. The converted definition
//! travels with the image into the tune project, never into Patina's definitions: community
//! definitions often come without terms that allow sharing them.

mod checksum;
mod convert;
mod interface;
mod table;
mod xml;

pub use convert::{Controller, Definitions, Described, Import};
pub use interface::RomRaider;
