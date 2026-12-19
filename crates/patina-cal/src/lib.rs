//! Controller images and their calibration maps.
//!
//! [`Registry::decode`] turns a controller's image into standard tables (values and
//! breakpoints in canonical units, see `patina_core::Quantity`); [`Registry::build`] writes
//! standard tables into a copy of a stock image, fixes its checksums and checks the result:
//!
//! - **round trip**: decoding the stock image and encoding the result onto it changes nothing;
//! - **what you see is what flashes**: decoding the new image gives the intended values;
//! - **nothing else moves**: no byte outside the mapped tables, axes and checksums differs
//!   from the stock image;
//! - every checksum is valid, before and after.
//!
//! [`Registry::apply_patch`] applies a patch (`defs/patches/`): byte edits to one software
//! version's image, refused unless the image is that software and every edit finds the bytes it
//! expects; then the patch's checksums are recomputed and nothing else may differ.
//!
//! A family whose layout needs code adds a `Codec` or a `ChecksumAlgorithm` to
//! [`Registry::new`], under the name its definitions use.

mod checksum;
mod codec;
pub mod import;

use std::collections::BTreeMap;

use patina_defs::{CalibrationMap, ControllerDef, Endian, IdFormat, Library, PatchDef, Provenance, StandardTable, TableError, checksum_width};
use patina_session::Table;
use sha2::{Digest, Sha256};

use checksum::{ChecksumAlgorithm, Crc32, Sum, Xor};
use codec::{Codec, Generic, write_axes};

/// The codecs and checksum algorithms this build of Patina knows.
pub struct Registry {
    codecs: BTreeMap<String, Box<dyn Codec>>,
    checksums: BTreeMap<String, Box<dyn ChecksumAlgorithm>>,
}

impl Default for Registry {
    fn default() -> Self {
        Self::new()
    }
}

/// A built image and what was checked.
#[derive(Debug, Clone)]
pub struct Build {
    pub image: Vec<u8>,
    pub sha256: String,
    /// Tables whose values differ from stock, with the number of cells that do.
    pub changed: Vec<(String, usize)>,
    /// Bytes that differ from the stock image (checksums included).
    pub bytes_changed: usize,
}

/// A patched image and what was checked.
#[derive(Debug, Clone)]
pub struct Patched {
    pub image: Vec<u8>,
    pub sha256: String,
    /// The stock image's SHA-256.
    pub stock_sha256: String,
    pub edits: usize,
    /// Bytes that differ from the stock image (checksums included).
    pub bytes_changed: usize,
    /// Each checksum's place, stored value before and after.
    pub checksums: Vec<(u64, u64, u64)>,
}

/// A patch's checksums as a calibration map (no tables), for the checksum routines.
fn patch_map(p: &PatchDef) -> CalibrationMap {
    CalibrationMap {
        codec: None,
        size: p.size,
        endian: p.endian,
        id: None,
        signature: Vec::new(),
        tables: Vec::new(),
        checksums: p.checksums.clone(),
        provenance: Provenance { evidence: p.provenance.evidence, note: String::new() },
    }
}

impl Registry {
    /// The generic codec and checksums (`sum8`…`sum32`, `xor8`…`xor32`, `crc32`).
    pub fn new() -> Self {
        let mut r = Self { codecs: BTreeMap::new(), checksums: BTreeMap::new() };
        r.register_codec("generic", Box::new(Generic));
        for bits in [8, 16, 32] {
            r.register_checksum(&format!("sum{bits}"), Box::new(Sum { bits }));
            r.register_checksum(&format!("xor{bits}"), Box::new(Xor { bits }));
        }
        r.register_checksum("crc32", Box::new(Crc32));
        r
    }

    fn register_codec(&mut self, name: &str, codec: Box<dyn Codec>) {
        self.codecs.insert(name.into(), codec);
    }

    fn register_checksum(&mut self, name: &str, algorithm: Box<dyn ChecksumAlgorithm>) {
        self.checksums.insert(name.into(), algorithm);
    }

    fn codec(&self, map: &CalibrationMap) -> Result<&dyn Codec, String> {
        let name = map.codec.as_deref().unwrap_or("generic");
        self.codecs.get(name).map(|c| c.as_ref()).ok_or_else(|| format!("codec '{name}' is not part of this build of Patina"))
    }

    /// Every mapped table in `image`, as standard tables.
    pub fn decode(&self, standard: &BTreeMap<String, StandardTable>, map: &CalibrationMap, image: &[u8]) -> Result<Vec<Table>, String> {
        check_size(map, image)?;
        self.codec(map)?.decode(standard, map, image)
    }

    fn checksum(&self, name: &str) -> Result<&dyn ChecksumAlgorithm, String> {
        self.checksums.get(name).map(|c| c.as_ref()).ok_or_else(|| format!("checksum '{name}' is not part of this build of Patina"))
    }

    /// Everything in `map` this build of Patina cannot act on: a codec or checksum algorithm
    /// it does not have, a setting the algorithm does not take, a setting's value it refuses.
    /// Nothing is read from an image: these are the map's own mistakes.
    pub fn check_map(&self, map: &CalibrationMap) -> Vec<String> {
        let mut p = Vec::new();
        if let Err(e) = self.codec(map) {
            p.push(e);
        }
        p.extend(self.check_checksums(&map.checksums, map.endian));
        p
    }

    /// [`Registry::check_map`] for a patch's checksums.
    pub fn check_patch(&self, patch: &PatchDef) -> Vec<String> {
        self.check_checksums(&patch.checksums, patch.endian)
    }

    fn check_checksums(&self, checksums: &[patina_defs::Checksum], endian: patina_defs::Endian) -> Vec<String> {
        let mut p = Vec::new();
        for c in checksums {
            let place = format!("checksum at {:#x}", c.at);
            let algorithm = match self.checksum(&c.algorithm) {
                Ok(a) => a,
                Err(e) => {
                    p.push(format!("{place}: {e}"));
                    continue;
                }
            };
            let known = algorithm.settings();
            for k in c.params.keys() {
                if !known.contains(&k.as_str()) {
                    p.push(format!(
                        "{place}: '{}' takes no setting '{k}' (it takes: {})",
                        c.algorithm,
                        if known.is_empty() { "none".to_string() } else { known.join(", ") }
                    ));
                }
            }
            // The settings' values, by computing over a few zero bytes.
            if let Err(e) = algorithm.compute(&[0; 8], endian, &c.params) {
                p.push(format!("{place}: {e}"));
            }
        }
        p
    }

    /// Whether checksum `c` holds on `image` (its range and place inside the image).
    pub fn checksum_holds(&self, c: &patina_defs::Checksum, endian: Endian, image: &[u8]) -> bool {
        let width = checksum_width(&c.algorithm);
        if c.range.0 > c.range.1 || c.range.1 > image.len() as u64 || c.at + width > image.len() as u64 {
            return false;
        }
        let Ok(want) = self.computed(c, endian, image) else { return false };
        let have = image[c.at as usize..(c.at + width) as usize].iter().enumerate().fold(0u64, |v, (i, b)| match endian {
            Endian::Big => v << 8 | u64::from(*b),
            Endian::Little => v | u64::from(*b) << (8 * i),
        });
        want == have
    }

    fn checksum_value(&self, map: &CalibrationMap, c: &patina_defs::Checksum, image: &[u8]) -> Result<u64, String> {
        self.computed(c, map.endian, image)
    }

    fn computed(&self, c: &patina_defs::Checksum, endian: Endian, image: &[u8]) -> Result<u64, String> {
        let left_out = c.left_out();
        let data: Vec<u8> = if left_out.is_empty() {
            image[c.range.0 as usize..c.range.1 as usize].to_vec()
        } else {
            // The range without the parts left out, as if they were not there.
            let mut v = Vec::with_capacity((c.range.1 - c.range.0) as usize);
            let mut from = c.range.0;
            for (s, e) in left_out.into_iter().chain([(c.range.1, c.range.1)]) {
                v.extend_from_slice(&image[from as usize..s as usize]);
                from = e;
            }
            v
        };
        self.checksum(&c.algorithm)?.compute(&data, endian, &c.params)
    }

    /// Recompute every checksum, in the order the map lists them.
    pub fn fix_checksums(&self, map: &CalibrationMap, image: &mut [u8]) -> Result<(), String> {
        for c in &map.checksums {
            let v = self.checksum_value(map, c, image)?;
            write_uint(image, c.at, checksum_width(&c.algorithm), map, v);
        }
        Ok(())
    }

    /// The checksums that do not match, described.
    pub fn bad_checksums(&self, map: &CalibrationMap, image: &[u8]) -> Result<Vec<String>, String> {
        let mut bad = Vec::new();
        for c in &map.checksums {
            let want = self.checksum_value(map, c, image)?;
            let have = read_uint(image, c.at, checksum_width(&c.algorithm), map);
            if want != have {
                bad.push(format!("{} at {:#x}: stored {have:#x}, computed {want:#x}", c.algorithm, c.at));
            }
        }
        Ok(bad)
    }

    /// Everything a stock image must pass before Patina relies on it: its size and
    /// calibration ID match the map, its checksums are valid, it decodes, and decoding then
    /// encoding it changes nothing. A failure names the table at fault when it is one table's
    /// ([`TableError::table`]).
    pub fn check_stock(&self, standard: &BTreeMap<String, StandardTable>, map: &CalibrationMap, stock: &[u8]) -> Result<Vec<Table>, TableError> {
        check_size(map, stock)?;
        if let Some(id) = &map.id {
            let have = read_id(map, stock).unwrap_or_default();
            if !id.known.is_empty() && !id.known.contains(&have) {
                return Err(format!("calibration ID '{have}' is not one this definition describes").into());
            }
        }
        let bad = self.bad_checksums(map, stock)?;
        if !bad.is_empty() {
            return Err(format!("checksums do not match: {}", bad.join("; ")).into());
        }
        let codec = self.codec(map)?;
        let tables = codec.decode(standard, map, stock).map_err(|message| {
            // The table at fault: the first that does not decode on its own.
            let mut one = map.clone();
            let table = map
                .tables
                .iter()
                .find(|t| {
                    one.tables = vec![(*t).clone()];
                    codec.decode(standard, &one, stock).is_err()
                })
                .map(|t| t.table.clone());
            TableError { table, message }
        })?;
        let mut again = stock.to_vec();
        for t in &tables {
            codec.encode(map, &mut again, std::slice::from_ref(t)).map_err(|message| TableError { table: Some(t.id.clone()), message })?;
        }
        self.fix_checksums(map, &mut again)?;
        if let Some(i) = first_difference(stock, &again) {
            return Err(format!(
                "decoding and encoding the stock image changes byte {i:#x}: the definition does not \
                 describe this image exactly"
            )
            .into());
        }
        Ok(tables)
    }

    /// `stock` with `patch` applied, its checksums recomputed. Refused, with the reason, unless
    /// the image has the patch's size and software (its `match` bytes, its SHA-256 when the
    /// patch gives one), its checksums hold, and every edit finds the bytes it expects; checked
    /// after: the checksums hold, and no byte outside the edits and the checksums moved.
    pub fn apply_patch(&self, patch: &PatchDef, stock: &[u8]) -> Result<Patched, String> {
        let map = patch_map(patch);
        check_size(&map, stock)?;
        for (at, bytes) in &patch.matches {
            if &stock[*at as usize..*at as usize + bytes.len()] != bytes.as_slice() {
                return Err(format!(
                    "not the software this patch is for: {:#x} does not hold {}",
                    at,
                    String::from_utf8(bytes.clone()).unwrap_or_else(|_| format!("{bytes:02x?}"))
                ));
            }
        }
        let stock_sha256 = sha256_hex(stock);
        if let Some(want) = &patch.stock_sha256 {
            if *want != stock_sha256 {
                return Err(format!("the image's SHA-256 is {stock_sha256}; this patch was made on {want}"));
            }
        }
        let bad = self.bad_checksums(&map, stock)?;
        if !bad.is_empty() {
            return Err(format!("the stock image's checksums do not hold: {}", bad.join("; ")));
        }
        let mut image = stock.to_vec();
        for e in &patch.edits {
            let at = e.at as usize;
            let have = &stock[at..at + e.old.len()];
            if have != e.old.as_slice() {
                return Err(format!("edit {} at {:#x}: expected {:02x?}, found {:02x?}", e.site, e.at, e.old, have));
            }
            image[at..at + e.new.len()].copy_from_slice(&e.new);
        }
        self.fix_checksums(&map, &mut image)?;
        let bad = self.bad_checksums(&map, &image)?;
        if !bad.is_empty() {
            return Err(format!("the patched image's checksums do not hold: {}", bad.join("; ")));
        }
        let touched = patch.touched();
        let changed: Vec<usize> = (0..image.len()).filter(|&i| image[i] != stock[i]).collect();
        if let Some(i) = changed.iter().find(|&&i| !touched.iter().any(|t| t.0 <= i as u64 && (i as u64) < t.1)) {
            return Err(format!("byte {i:#x} changed outside the patch's edits and checksums"));
        }
        let checksums = map
            .checksums
            .iter()
            .map(|c| {
                let w = checksum_width(&c.algorithm);
                (c.at, read_uint(stock, c.at, w, &map), read_uint(&image, c.at, w, &map))
            })
            .collect();
        Ok(Patched { sha256: sha256_hex(&image), stock_sha256, image, edits: patch.edits.len(), bytes_changed: changed.len(), checksums })
    }

    /// A new image holding `tables`: `fill` everywhere else, calibration ID `id`, valid
    /// checksums. For tests and demonstrations, never for a real controller's stock image.
    pub fn compose(&self, map: &CalibrationMap, fill: u8, id: &str, tables: &[Table]) -> Result<Vec<u8>, String> {
        let mut image = blank(map, fill, id);
        write_axes(map, &mut image, tables)?;
        self.codec(map)?.encode(map, &mut image, tables)?;
        self.fix_checksums(map, &mut image)?;
        Ok(image)
    }

    /// Write `tables` into a copy of `stock`, fix checksums, and check the result (see the
    /// crate docs). Tables left out keep their stock values.
    pub fn build(&self, standard: &BTreeMap<String, StandardTable>, map: &CalibrationMap, stock: &[u8], tables: &[Table]) -> Result<Build, String> {
        let original = self.check_stock(standard, map, stock)?;
        let mut image = stock.to_vec();
        self.codec(map)?.encode(map, &mut image, tables)?;
        self.fix_checksums(map, &mut image)?;

        // What you see is what flashes.
        let decoded = self.decode(standard, map, &image)?;
        for want in tables {
            let got = decoded.iter().find(|t| t.id == want.id).ok_or_else(|| format!("{}: missing after build", want.id))?;
            for (i, (w, g)) in want.values.iter().zip(&got.values).enumerate() {
                let step = got.grid.map_or(0.0, |grid| grid.step_near(*w));
                if (w - g).abs() > step * 1e-6 + 1e-9 * w.abs().max(1.0) {
                    return Err(format!("{}: cell {i} would be flashed as {g}, not {w}; the controller cannot store {w}", want.id));
                }
            }
        }
        // Nothing else moves, down to the bits of bytes shared with something unmapped.
        let writable = map.writable();
        let mut bytes_changed = 0;
        for (i, (a, b)) in stock.iter().zip(&image).enumerate() {
            if a != b {
                bytes_changed += 1;
                let allowed = writable.get(&(i as u64)).copied().unwrap_or(0);
                if (a ^ b) & !allowed != 0 {
                    return Err(format!("byte {i:#x} changed, outside every mapped table and checksum"));
                }
            }
        }
        let bad = self.bad_checksums(map, &image)?;
        if !bad.is_empty() {
            return Err(format!("checksums do not match after the build: {}", bad.join("; ")));
        }
        let changed = decoded
            .iter()
            .filter_map(|t| {
                let o = original.iter().find(|o| o.id == t.id)?;
                let n = t.values.iter().zip(&o.values).filter(|(a, b)| a != b).count();
                (n > 0).then(|| (t.id.clone(), n))
            })
            .collect();
        Ok(Build { sha256: sha256_hex(&image), image, changed, bytes_changed })
    }
}

fn check_size(map: &CalibrationMap, image: &[u8]) -> Result<(), String> {
    if image.len() as u64 != map.size {
        return Err(format!("the image is {} bytes; this definition describes {} bytes", image.len(), map.size));
    }
    Ok(())
}

fn first_difference(a: &[u8], b: &[u8]) -> Option<usize> {
    a.iter().zip(b).position(|(x, y)| x != y)
}

fn read_uint(image: &[u8], at: u64, width: u64, map: &CalibrationMap) -> u64 {
    let b = &image[at as usize..(at + width) as usize];
    let mut v = 0u64;
    for i in 0..width as usize {
        let byte = match map.endian {
            patina_defs::Endian::Big => b[i],
            patina_defs::Endian::Little => b[width as usize - 1 - i],
        };
        v = (v << 8) | byte as u64;
    }
    v
}

fn write_uint(image: &mut [u8], at: u64, width: u64, map: &CalibrationMap, v: u64) {
    let n = width as usize;
    for i in 0..n {
        let byte = ((v >> (8 * (n - 1 - i))) & 0xFF) as u8;
        let at = at as usize;
        match map.endian {
            patina_defs::Endian::Big => image[at + i] = byte,
            patina_defs::Endian::Little => image[at + n - 1 - i] = byte,
        }
    }
}

/// The image's calibration ID, if the map says where it is: ASCII with trailing NUL, 0xFF and
/// spaces dropped, or a number in decimal.
pub fn read_id(map: &CalibrationMap, image: &[u8]) -> Option<String> {
    let id = map.id.as_ref()?;
    let b = image.get(id.at as usize..(id.at + id.len) as usize)?;
    match id.format {
        IdFormat::Ascii => {
            let end = b.iter().rposition(|c| !matches!(c, 0 | 0xFF | b' ')).map_or(0, |p| p + 1);
            Some(String::from_utf8_lossy(&b[..end]).into_owned())
        }
        IdFormat::Number => {
            let n = match map.endian {
                Endian::Big => b.iter().fold(0u64, |n, x| n << 8 | u64::from(*x)),
                Endian::Little => b.iter().rev().fold(0u64, |n, x| n << 8 | u64::from(*x)),
            };
            Some(n.to_string())
        }
    }
}

/// The controllers whose calibration map fits `image`: same size, its signature bytes and,
/// where the map knows its calibration IDs, one of them.
pub fn identify<'a>(lib: &'a Library, image: &[u8]) -> Vec<&'a ControllerDef> {
    lib.controllers()
        .values()
        .filter(|c| {
            c.calibration.as_ref().is_some_and(|m| {
                m.size == image.len() as u64
                    && m.signature.iter().all(|(at, b)| image.get(*at as usize..*at as usize + b.len()) == Some(b))
                    && m.id.as_ref().is_none_or(|i| i.known.is_empty() || read_id(m, image).is_some_and(|have| i.known.contains(&have)))
            })
        })
        .collect()
}

/// An empty image for `map`, filled with `fill`, with calibration ID `id` written in.
pub fn blank(map: &CalibrationMap, fill: u8, id: &str) -> Vec<u8> {
    let mut image = vec![fill; map.size as usize];
    if let Some(i) = &map.id {
        let b: Vec<u8> = match i.format {
            IdFormat::Ascii => id.as_bytes().to_vec(),
            IdFormat::Number => {
                let n = id.parse::<u64>().unwrap_or(0).to_be_bytes();
                let mut b = n[8 - i.len as usize..].to_vec();
                if map.endian == Endian::Little {
                    b.reverse();
                }
                b
            }
        };
        for k in 0..i.len as usize {
            image[i.at as usize + k] = b.get(k).copied().unwrap_or(0);
        }
    }
    image
}

/// Lowercase hex SHA-256.
pub fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}
