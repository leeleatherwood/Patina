//! Patches applied to a made-up image: what they refuse, and that nothing but their edits and
//! checksums moves.

use patina_cal::{Registry, sha256_hex};
use patina_defs::{Kind, Library, PatchDef};

const PATCH: &str = r#"
name = "test patch"
controller = "demo-ecm"
size = 0x400
endian = "big"
match = [{ at = 0x10, text = "SW01" }]
evidence = "I"

[[edit]]
site = "A"
at = 0x100
old = "e208"
new = "e209"

[[edit]]
site = "B"
at = 0x200
old = "ffffffff"
new = "01020305"

# A 16-bit sum over everything after it, then a 32-bit sum over the whole image (the first
# checksum's place included), stored as the image's last word.
[[checksum]]
algorithm = "sum16"
range = [0x0, 0x3fc]
at = 0x0

[[checksum]]
algorithm = "sum32"
range = [0x0, 0x400]
at = 0x3fc
"#;

fn patch(text: &str) -> PatchDef {
    let mut lib = Library::default();
    lib.add(Kind::Patch, "t", text).unwrap();
    lib.patches()["t"].clone()
}

/// A stock image with valid checksums.
fn stock() -> Vec<u8> {
    let mut img: Vec<u8> = (0..0x400u32).map(|i| (i * 7 % 251) as u8).collect();
    img[0x10..0x14].copy_from_slice(b"SW01");
    img[0x100..0x102].copy_from_slice(&[0xe2, 0x08]);
    img[0x200..0x204].fill(0xff);
    let sum16 = img[2..0x3fc].chunks(2).fold(0u16, |a, w| a.wrapping_add(u16::from_be_bytes([w[0], w[1]])));
    img[0..2].copy_from_slice(&sum16.to_be_bytes());
    let sum32 = img[..0x3fc].chunks(4).fold(0u32, |a, w| a.wrapping_add(u32::from_be_bytes([w[0], w[1], w[2], w[3]])));
    img[0x3fc..].copy_from_slice(&sum32.to_be_bytes());
    img
}

#[test]
fn a_patch_changes_its_edits_and_checksums_and_nothing_else() {
    let reg = Registry::new();
    let stock = stock();
    let out = reg.apply_patch(&patch(PATCH), &stock).unwrap();
    assert_eq!(out.edits, 2);
    assert_eq!(&out.image[0x100..0x102], [0xe2, 0x09]);
    assert_eq!(&out.image[0x200..0x204], [1, 2, 3, 5]);
    for (i, (a, b)) in stock.iter().zip(&out.image).enumerate() {
        if a != b {
            assert!(matches!(i, 0..2 | 0x100..0x102 | 0x200..0x204 | 0x3fc..0x400), "byte {i:#x} moved");
        }
    }
    assert_eq!(out.checksums.len(), 2);
    assert_eq!(out.stock_sha256, sha256_hex(&stock));
    // Applying the patch to its own result is refused: the edits' bytes are no longer there.
    let again = reg.apply_patch(&patch(PATCH), &out.image).unwrap_err();
    assert!(again.contains("edit A at 0x100"), "{again}");
}

#[test]
fn a_patch_refuses_another_image() {
    let reg = Registry::new();
    let stock = stock();
    let mut other = stock.clone();
    other[0x13] = b'2';
    assert!(reg.apply_patch(&patch(PATCH), &other).unwrap_err().contains("not the software"));
    assert!(reg.apply_patch(&patch(PATCH), &stock[..0x200]).is_err());
    let mut bad_sum = stock.clone();
    bad_sum[0x300] ^= 1;
    assert!(reg.apply_patch(&patch(PATCH), &bad_sum).unwrap_err().contains("checksums do not hold"));
    let pinned = PATCH.replace("evidence = \"I\"", &format!("evidence = \"I\"\nstock_sha256 = \"{}\"", "0".repeat(64)));
    assert!(reg.apply_patch(&patch(&pinned), &stock).unwrap_err().contains("SHA-256"));
    let pinned = PATCH.replace("evidence = \"I\"", &format!("evidence = \"I\"\nstock_sha256 = \"{}\"", sha256_hex(&stock)));
    assert!(reg.apply_patch(&patch(&pinned), &stock).is_ok());
}
