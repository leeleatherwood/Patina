//! The NCS codec against the ECM's own code: the 9GC4B's boot loader routines, run in
//! Patina's emulator on the real image (a 9GC4B image in a project; skipped without it), must agree
//! with `patina_nissan::ncs` on every input tried.
//!
//! - 0x1490 `crc(r4 = buffer, r5 = length)` → r0: the CRC the loader checks each frame with;
//! - 0x42B0 `decode(r4 = source, r5 = destination, r6 = length, r7 = scode)`: how it decodes
//!   the payload of each write.

use patina_nissan::ncs::{RESIDUE, block_frame, crc16, enc1};
use patina_re::{
    Image,
    sh::emu::{Machine, Stop},
};

fn image() -> Option<Vec<u8>> {
    std::fs::read(patina_re::rig::find_image(&patina_defs::Library::load_default().ok()?, "9GC4B")?).ok()
}

/// A small deterministic generator (xorshift), so a failure is repeatable.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as u32
    }
}

fn call(img: &Image, at: u32, args: &[u32], memory: &[(u32, &[u8])]) -> Machine {
    let mut m = Machine::new(img);
    m.r[15] = 0xffff_7ff0;
    for (k, &a) in args.iter().enumerate() {
        m.r[4 + k] = a;
    }
    for (addr, bytes) in memory {
        m.set_memory(*addr, bytes);
    }
    m.call(at);
    match m.run(1_000_000) {
        Stop::Returned => m,
        s => panic!("{at:#x} did not return: {s:?}"),
    }
}

#[test]
fn the_loaders_crc_and_decode_are_patinas() {
    let Some(bytes) = image() else {
        eprintln!("no image of software 9GC4B in a project's images/: skipped");
        return;
    };
    let scode = u32::from_be_bytes(bytes[0x5fe0..0x5fe4].try_into().unwrap());
    assert_eq!(scode, 0x8a89_4a07, "the 9GC4B's scode");
    let img = Image::new(bytes);
    let mut rng = Rng(0x9c4b);
    for round in 0..60 {
        // CRC over a random buffer of random length.
        let len = 1 + rng.next() as usize % 140;
        let buf: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
        let m = call(&img, 0x1490, &[0xffff_6000, len as u32], &[(0xffff_6000, &buf)]);
        assert_eq!(m.r[0] & 0xffff, u32::from(crc16(&buf)), "crc, round {round}, {len} bytes");

        // Decode: what Patina codes, the loader decodes back to the plain words.
        let plain: Vec<u32> = (0..32).map(|_| rng.next()).collect();
        let coded: Vec<u8> = plain.iter().flat_map(|&w| enc1(w, scode).to_be_bytes()).collect();
        let m = call(&img, 0x42b0, &[0xffff_6100, 0xffff_6200, coded.len() as u32, scode], &[(0xffff_6100, &coded)]);
        let out: Vec<u32> = (0..32).map(|k| m.peek(0xffff_6200 + 4 * k, 4).unwrap()).collect();
        assert_eq!(out, plain, "decode, round {round}");
    }
    // A whole write frame passes the loader's CRC check.
    let f = block_frame(0x8200, &[0xa5; 128], scode);
    let m = call(&img, 0x1490, &[0xffff_6000, f.len() as u32], &[(0xffff_6000, &f)]);
    assert_eq!(m.r[0] & 0xffff, u32::from(RESIDUE));
}
