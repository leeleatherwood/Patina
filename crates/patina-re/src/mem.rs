//! The memory both emulators share: RAM as written, with the area the chip keeps its on-chip
//! RAM and registers in held flat for speed, and the holds ([`Memory::pin`]) that keep bytes
//! at a value for a run.

use std::collections::{BTreeSet, HashMap};

/// What a machine's code has written outside its image.
#[derive(Debug, Clone)]
pub(crate) struct Memory {
    /// Where the flat area starts; it runs to the top of the address space it is given.
    flat_base: u32,
    flat: Vec<u8>,
    /// Which bytes of the flat area are set, a bit each.
    flat_set: Vec<u64>,
    /// Everything below the flat area.
    ram: HashMap<u32, u8>,
    /// Bytes held to a value: (address, mask, value). Any write keeps the masked bits at
    /// `value`, so a read always sees them.
    pins: Vec<(u32, u8, u8)>,
    /// Stores made by these instructions pass the holds.
    unpinned: BTreeSet<u32>,
}

impl Memory {
    /// Memory whose flat area is the `len` bytes from `flat_base`.
    pub(crate) fn new(flat_base: u32, len: usize) -> Memory {
        Memory { flat_base, flat: vec![0; len], flat_set: vec![0; len.div_ceil(64)], ram: HashMap::new(), pins: Vec::new(), unpinned: BTreeSet::new() }
    }

    /// Where `a` is in the flat area, if it is.
    pub(crate) fn flat_index(&self, a: u32) -> Option<usize> {
        a.checked_sub(self.flat_base).map(|k| k as usize).filter(|&k| k < self.flat.len())
    }

    /// The byte at `a`; `None` where nothing set it.
    pub(crate) fn byte(&self, a: u32) -> Option<u8> {
        match self.flat_index(a) {
            Some(k) => (self.flat_set[k / 64] >> (k % 64) & 1 == 1).then(|| self.flat[k]),
            None => self.ram.get(&a).copied(),
        }
    }

    /// The bytes of the flat area from `a` (`size` of them, `a` aligned to it) as one value,
    /// when every one is set; `None` otherwise (read them one by one with [`Memory::byte`]).
    pub(crate) fn flat_value(&self, a: u32, size: u8) -> Option<u32> {
        let k = self.flat_index(a)?;
        let n = usize::from(size);
        let bits = ((1u64 << n) - 1) << (k % 64);
        let b = self.flat.get(k..k + n)?;
        if self.flat_set[k / 64] & bits != bits {
            return None;
        }
        Some(match *b {
            [x] => u32::from(x),
            [x, y] => u32::from(u16::from_be_bytes([x, y])),
            [w, x, y, z] => u32::from_be_bytes([w, x, y, z]),
            _ => return None,
        })
    }

    /// The flat area's length.
    pub(crate) fn flat_len(&self) -> usize {
        self.flat.len()
    }

    /// Store a byte, the holds on it kept.
    pub(crate) fn set(&mut self, a: u32, b: u8) {
        let b = if self.pins.is_empty() { b } else { self.pins.iter().fold(b, |b, &(pa, m, v)| if pa == a { (b & !m) | (v & m) } else { b }) };
        self.set_raw(a, b);
    }

    /// Store a byte as it is (no holds).
    pub(crate) fn set_raw(&mut self, a: u32, b: u8) {
        match self.flat_index(a) {
            Some(k) => {
                self.flat[k] = b;
                self.flat_set[k / 64] |= 1 << (k % 64);
            }
            None => {
                self.ram.insert(a, b);
            }
        }
    }

    /// A store by the instruction at `pc`: the holds kept unless it is let past them
    /// ([`Memory::unpin_at`]).
    pub(crate) fn store(&mut self, pc: u32, a: u32, b: u8) {
        if self.pins.is_empty() || !self.unpinned.contains(&pc) { self.set(a, b) } else { self.set_raw(a, b) }
    }

    /// Hold `mask`'s bits of the byte at `addr` at `value`, from now on.
    pub(crate) fn pin(&mut self, addr: u32, mask: u8, value: u8) {
        self.pins.retain(|&(a, m, _)| (a, m) != (addr, mask));
        self.pins.push((addr, mask, value & mask));
        let b = self.byte(addr).unwrap_or(0);
        self.set(addr, b);
    }

    /// Let go of the holds on the byte at `addr`.
    pub(crate) fn unpin(&mut self, addr: u32) {
        self.pins.retain(|&(a, _, _)| a != addr);
    }

    /// Let the stores of the instruction at `pc` pass the holds.
    pub(crate) fn unpin_at(&mut self, pc: u32) {
        self.unpinned.insert(pc);
    }

    /// Every byte unset and every hold gone.
    pub(crate) fn clear(&mut self) {
        self.ram.clear();
        self.pins.clear();
        self.flat_set.iter_mut().for_each(|w| *w = 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holds_keep_their_bits_unless_the_store_is_let_past() {
        let mut m = Memory::new(0xffff_0000, 0x1_0000);
        m.set(0x1000, 0x12);
        assert_eq!((m.byte(0x1000), m.byte(0x1001)), (Some(0x12), None));
        m.set(0xffff_0010, 0x12);
        m.set(0xffff_0011, 0x34);
        assert_eq!((m.flat_value(0xffff_0010, 2), m.flat_value(0xffff_0010, 4)), (Some(0x1234), None));
        m.pin(0xffff_8000, 0x0f, 0x05);
        m.store(0x100, 0xffff_8000, 0xa0);
        assert_eq!(m.byte(0xffff_8000), Some(0xa5));
        m.unpin_at(0x200);
        m.store(0x200, 0xffff_8000, 0xa0);
        assert_eq!(m.byte(0xffff_8000), Some(0xa0));
        m.clear();
        assert_eq!(m.byte(0xffff_8000), None);
    }
}
