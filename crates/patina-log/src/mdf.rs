//! MDF 4.1 blocks, as the writer needs them: each block's header, links and data, laid out at
//! 8-byte-aligned addresses after the 64-byte identification block.
//!
//! A block is `##XX`, 4 reserved bytes, its length (header included) and its link count, then
//! the links (file addresses, 0 for none) and its data. Blocks are built with links to other
//! blocks by index; [`layout`] assigns the addresses and resolves them.

/// The identification block's size; the first block starts after it.
pub const ID_SIZE: u64 = 64;
/// A block header: id, reserved, length, link count.
pub const HEADER: u64 = 24;

/// What a link points at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Link {
    None,
    /// Another block, by its index in the list being laid out.
    Block(usize),
    /// A block already in the file, by its address.
    At(u64),
}

/// One block before it has an address.
#[derive(Clone, Debug)]
pub struct Block {
    pub id: [u8; 4],
    pub links: Vec<Link>,
    pub data: Vec<u8>,
}

impl Block {
    pub fn new(id: &[u8; 4], links: Vec<Link>, data: Vec<u8>) -> Self {
        Self { id: *id, links, data }
    }

    /// The block's length in the file: header, links, data padded to 8 bytes.
    pub fn len(&self) -> u64 {
        HEADER + 8 * self.links.len() as u64 + pad8(self.data.len() as u64)
    }
}

pub fn pad8(n: u64) -> u64 {
    n.div_ceil(8) * 8
}

/// A text block (`##TX`): the text, zero-terminated and padded.
pub fn text(s: &str) -> Block {
    let mut data = s.as_bytes().to_vec();
    data.push(0);
    Block::new(b"##TX", Vec::new(), data)
}

/// A metadata block (`##MD`): XML, zero-terminated and padded.
pub fn xml(s: &str) -> Block {
    let mut b = text(s);
    b.id = *b"##MD";
    b
}

/// `s` with XML's special characters escaped.
pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The identification block of an MDF 4.10 file.
pub fn identification() -> [u8; ID_SIZE as usize] {
    let mut id = [0u8; ID_SIZE as usize];
    id[0..8].copy_from_slice(b"MDF     ");
    id[8..16].copy_from_slice(b"4.10    ");
    id[16..24].copy_from_slice(b"Patina  ");
    id[28..30].copy_from_slice(&410u16.to_le_bytes());
    id
}

/// Lay out `blocks` one after another from address `base`: their addresses, and the bytes to
/// write there (links resolved).
pub fn layout(blocks: &[Block], base: u64) -> (Vec<u64>, Vec<u8>) {
    let mut addr = Vec::with_capacity(blocks.len());
    let mut at = base;
    for b in blocks {
        addr.push(at);
        at += b.len();
    }
    let mut out = Vec::with_capacity((at - base) as usize);
    for b in blocks {
        out.extend_from_slice(&b.id);
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&b.len().to_le_bytes());
        out.extend_from_slice(&(b.links.len() as u64).to_le_bytes());
        for l in &b.links {
            let a = match l {
                Link::None => 0,
                Link::Block(i) => addr[*i],
                Link::At(a) => *a,
            };
            out.extend_from_slice(&a.to_le_bytes());
        }
        out.extend_from_slice(&b.data);
        out.resize(out.len() + (pad8(b.data.len() as u64) - b.data.len() as u64) as usize, 0);
    }
    (addr, out)
}

/// Little-endian field writer for a block's data section.
#[derive(Default)]
pub struct Fields(pub Vec<u8>);

impl Fields {
    pub fn u8(mut self, v: u8) -> Self {
        self.0.push(v);
        self
    }
    pub fn u16(mut self, v: u16) -> Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn u32(mut self, v: u32) -> Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn u64(mut self, v: u64) -> Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn f64(mut self, v: f64) -> Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn zeros(mut self, n: usize) -> Self {
        self.0.resize(self.0.len() + n, 0);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_are_aligned_and_linked() {
        let blocks = vec![Block::new(b"##HD", vec![Link::Block(1)], vec![1, 2, 3]), text("rpm")];
        let (addr, bytes) = layout(&blocks, ID_SIZE);
        assert_eq!(addr, [64, 64 + 24 + 8 + 8]);
        assert_eq!(bytes.len() % 8, 0);
        // The first block's link is the second block's address.
        assert_eq!(u64::from_le_bytes(bytes[24..32].try_into().unwrap()), addr[1]);
        // Its length counts the padding.
        assert_eq!(u64::from_le_bytes(bytes[8..16].try_into().unwrap()), 40);
        assert_eq!(&identification()[0..8], b"MDF     ");
        assert_eq!(escape("a<b & \"c\""), "a&lt;b &amp; &quot;c&quot;");
    }
}
