//! What the 9GC4B scripts in `src/bin/` share: loading the image and the rig it runs on,
//! reading numbers and bytes from the command line, printing bytes, and the on-chip RAM.

use patina_re::{
    Image,
    rig::Rig,
    sh::sh7058::{
        board::Sim,
        chip::{IO_BASE, RAM_BASE},
    },
};

/// The image at `path` (panics if it cannot be read).
pub fn image(path: &str) -> Image {
    Image::new(std::fs::read(path).expect("image"))
}

/// The rig the image runs on: the one whose software signature it holds (`defs/`).
pub fn rig(image: &Image) -> Rig {
    let lib = patina_defs::Library::load_default().expect("definitions");
    patina_re::rig::for_image(&lib, &image.bytes).expect("rig")
}

/// A hexadecimal number, with or without `0x`.
pub fn num(s: &str) -> u64 {
    let s = s.trim_start_matches("0x");
    u64::from_str_radix(s, 16).expect("hex number")
}

/// Bytes written as hexadecimal digits, two to a byte: `0210c0` → `[02, 10, c0]`.
pub fn bytes(hex: &str) -> Vec<u8> {
    (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex bytes")).collect()
}

/// Bytes as upper-case hexadecimal, space-separated: `02 10 C0`.
pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(" ")
}

/// A voltage (0–5 V) as the board's 10-bit A/D converter reads it.
pub fn adc(volts: f64) -> u16 {
    (volts / 5.0 * 1023.0).round() as u16
}

/// The on-chip RAM (0xFFFF0000–0xFFFFBFFF), byte by byte.
pub fn ram(sim: &Sim) -> Vec<u8> {
    (RAM_BASE..IO_BASE).map(|a| sim.machine.peek(a, 1).unwrap_or(0) as u8).collect()
}
