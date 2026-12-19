//! Checksum algorithms, known to [`crate::Registry`] by name.

use patina_defs::Endian;

/// A checksum over a byte range. `params` holds the map entry's own settings.
pub trait ChecksumAlgorithm: Send + Sync {
    /// The value to store, `width` bytes wide (the name's trailing number of bits).
    fn compute(&self, data: &[u8], endian: Endian, params: &toml::Table) -> Result<u64, String>;
    /// The settings a map entry may give it: any other key in the entry is refused, so a
    /// misspelt one is not silently left at its default.
    fn settings(&self) -> &'static [&'static str] {
        &["store"]
    }
}

/// How a sum is stored: as is, bit-inverted, or negated (so the image's words, checksum
/// included, add up to zero).
fn store(params: &toml::Table, sum: u64, bits: u32) -> Result<u64, String> {
    let mask = if bits == 64 { u64::MAX } else { (1u64 << bits) - 1 };
    let how = params.get("store").and_then(|v| v.as_str()).unwrap_or("value");
    Ok(match how {
        "value" => sum & mask,
        "complement" => !sum & mask,
        "negate" => sum.wrapping_neg() & mask,
        other => return Err(format!("store '{other}': use value, complement or negate")),
    })
}

/// The sum of the range's `bits`-wide words.
pub struct Sum {
    pub bits: u32,
}

impl ChecksumAlgorithm for Sum {
    fn compute(&self, data: &[u8], endian: Endian, params: &toml::Table) -> Result<u64, String> {
        let n = (self.bits / 8) as usize;
        if !data.len().is_multiple_of(n) {
            return Err(format!("sum{}: the range is not a whole number of words", self.bits));
        }
        let mut sum = 0u64;
        for w in data.chunks(n) {
            let mut v = 0u64;
            for i in 0..n {
                let b = match endian {
                    Endian::Big => w[i],
                    Endian::Little => w[n - 1 - i],
                };
                v = (v << 8) | b as u64;
            }
            sum = sum.wrapping_add(v);
        }
        store(params, sum, self.bits)
    }
}

/// The exclusive-or of the range's `bits`-wide words.
pub struct Xor {
    pub bits: u32,
}

impl ChecksumAlgorithm for Xor {
    fn compute(&self, data: &[u8], endian: Endian, params: &toml::Table) -> Result<u64, String> {
        let n = (self.bits / 8) as usize;
        if !data.len().is_multiple_of(n) {
            return Err(format!("xor{}: the range is not a whole number of words", self.bits));
        }
        let mut x = 0u64;
        for w in data.chunks(n) {
            let v = (0..n).fold(0u64, |v, i| {
                let b = match endian {
                    Endian::Big => w[i],
                    Endian::Little => w[n - 1 - i],
                };
                (v << 8) | b as u64
            });
            x ^= v;
        }
        store(params, x, self.bits)
    }
}

/// CRC-32 (IEEE 802.3, as in zip and PNG).
pub struct Crc32;

impl ChecksumAlgorithm for Crc32 {
    fn compute(&self, data: &[u8], _: Endian, params: &toml::Table) -> Result<u64, String> {
        let mut crc = 0xFFFF_FFFFu32;
        for b in data {
            crc ^= *b as u32;
            for _ in 0..8 {
                crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
            }
        }
        store(params, (!crc) as u64, 32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_values() {
        let none = toml::Table::new();
        assert_eq!(Crc32.compute(b"123456789", Endian::Big, &none).unwrap(), 0xCBF4_3926);
        let data = [0x12, 0x34, 0xFF, 0xFF];
        assert_eq!(Sum { bits: 16 }.compute(&data, Endian::Big, &none).unwrap(), 0x1233);
        assert_eq!(Sum { bits: 16 }.compute(&data, Endian::Little, &none).unwrap(), 0x3411);
        let neg: toml::Table = toml::from_str("store = \"negate\"").unwrap();
        let c = Sum { bits: 16 }.compute(&data, Endian::Big, &neg).unwrap();
        assert_eq!((0x1233 + c) & 0xFFFF, 0);
        assert!(Sum { bits: 16 }.compute(&data[..3], Endian::Big, &none).is_err());
        assert_eq!(Xor { bits: 16 }.compute(&data, Endian::Big, &none).unwrap(), 0x1234 ^ 0xFFFF);
    }
}
