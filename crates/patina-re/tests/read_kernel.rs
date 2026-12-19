//! The SH705x flash-read kernel (`patina_re::sh::read_kernel`), run on the emulated SH7058
//! against a real image: it must reconstruct the flash byte for byte and carry a matching sum.
//! Skipped when the image is not in a project's `images/`.
//!
//! On hardware the kernel is delivered into on-chip RAM and executed there. The emulator fetches
//! instructions only from the image, so the test appends the kernel just past the flash (at the
//! image's end) and runs it there; the flash it reads (0 upward) and the RAM sink it writes
//! (on-chip RAM) are untouched by that placement.

use patina_re::sh::emu::{Machine, Stop};
use patina_re::sh::read_kernel::READ_KERNEL;
use patina_re::Image;

/// On-chip RAM sink for the streamed bytes (clear of everything the kernel reads).
const SINK_AT: u32 = 0xfffe_8000;
/// Longwords streamed per call — a realistic chunk a channel would carry.
const CHUNK_LONGS: u32 = 0x400;

fn flash(software: &str) -> Option<Vec<u8>> {
    std::fs::read(patina_re::rig::find_image(&patina_defs::Library::load_default().ok()?, software)?).ok()
}

/// An image of `flash` with the kernel appended; returns it and the address the kernel sits at.
fn with_kernel(flash: &[u8]) -> (Image, u32) {
    let at = flash.len() as u32; // flash length is a multiple of 4, so this is instruction-aligned
    let mut rom = flash.to_vec();
    rom.extend_from_slice(&READ_KERNEL);
    (Image::new(rom), at)
}

/// Dump `[off, off+longs*4)` of flash through the kernel at `kaddr`; return the bytes it streamed
/// and the 32-bit sum it reported in `r2`.
fn dump(m: &mut Machine, kaddr: u32, off: u32, longs: u32) -> (Vec<u8>, u32) {
    m.call(kaddr);
    m.r[4] = off;
    m.r[5] = SINK_AT;
    m.r[6] = longs;
    let stop = m.run(100_000);
    assert!(matches!(stop, Stop::Returned), "kernel did not return: {stop:?}");
    let bytes = (0..longs * 4).map(|i| m.peek(SINK_AT + i, 1).unwrap() as u8).collect();
    (bytes, m.r[2])
}

/// The kernel reads a chunk of the 5EAT's flash, byte-for-byte, with an integrity sum.
#[test]
fn the_read_kernel_dumps_a_5eat_flash_chunk_with_its_sum() {
    let Some(flash) = flash("08FB2WA0") else {
        eprintln!("no image of software 08FB2WA0 in a project's images/: skipped");
        return;
    };
    let (image, kaddr) = with_kernel(&flash);
    let mut m = Machine::new(&image);

    let (got, sum) = dump(&mut m, kaddr, 0, CHUNK_LONGS);
    assert_eq!(got, flash[..(CHUNK_LONGS * 4) as usize], "the dumped chunk is not the flash");
    let want: u32 = (0..CHUNK_LONGS).map(|i| image.u32(u64::from(i * 4)).unwrap()).fold(0, u32::wrapping_add);
    assert_eq!(sum, want, "the kernel's integrity sum does not match the flash");
}

/// Streaming the whole flash in chunks (as a real read does) reconstructs it exactly, and the
/// chunk sums add up to the sum over the entire flash.
#[test]
fn the_read_kernel_streams_the_whole_5eat_flash() {
    let Some(flash) = flash("08FB2WA0") else {
        eprintln!("no image of software 08FB2WA0 in a project's images/: skipped");
        return;
    };
    assert_eq!(flash.len() % 4, 0, "the flash is a whole number of longwords");
    let (image, kaddr) = with_kernel(&flash);
    let mut m = Machine::new(&image);

    let mut whole = Vec::with_capacity(flash.len());
    let mut sum: u32 = 0;
    let longs = flash.len() as u32 / 4;
    let mut done = 0;
    while done < longs {
        let n = CHUNK_LONGS.min(longs - done);
        let (got, s) = dump(&mut m, kaddr, done * 4, n);
        whole.extend_from_slice(&got);
        sum = sum.wrapping_add(s);
        done += n;
    }
    assert_eq!(whole, flash, "the streamed dump is not the flash, byte for byte");
    let want: u32 = (0..longs).map(|i| image.u32(u64::from(i * 4)).unwrap()).fold(0, u32::wrapping_add);
    assert_eq!(sum, want, "the chunk sums do not add up to the whole-flash sum");
}
