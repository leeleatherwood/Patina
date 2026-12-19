//! Layouts beyond the demo controller's: checksums stored inside the range they cover (as
//! Nissan's sum and exclusive-or pair), values sharing bytes through bit masks, and values
//! stored as a reciprocal.

use patina_cal::Registry;
use patina_defs::{Kind, Library};

const TABLES: &str = r#"
[[table]]
id = "t.trim"
name = "Timing trim"
category = "Spark"
values = ["spark_advance"]
x = ["engine_speed"]

[[table]]
id = "t.window"
name = "Knock window"
category = "Spark"
values = ["count"]
x = ["engine_speed"]

[[table]]
id = "t.lambda"
name = "Target lambda"
category = "Fuel"
values = ["lambda"]
x = ["engine_speed"]
"#;

const CONTROLLER: &str = r#"
name = "Layout test"
kind = "ecm"

[calibration]
size = 256
endian = "big"
evidence = "I"

# Nissan's pair: the 32-bit sum and the exclusive-or of the image's words, each leaving out
# both stored values.
[[calibration.checksum]]
algorithm = "sum32"
range = [0x00, 0x100]
at = 0x10
skip = [[0x14, 0x18]]

[[calibration.checksum]]
algorithm = "xor32"
range = [0x00, 0x100]
at = 0x14
skip = [[0x10, 0x14]]

[[calibration.table]]
table = "t.trim"
at = 0x40
storage = "u8"
mask = 0x7F
offset = -64
x = { quantity = "engine_speed", name = "Engine speed (RPM)", breakpoints = [800, 1600, 2400, 3200] }
evidence = "I"

[[calibration.table]]
table = "t.window"
at = 0x40
storage = "u8"
mask = 0x80
x = { quantity = "engine_speed", breakpoints = [800, 1600, 2400, 3200] }
evidence = "I"

[[calibration.table]]
table = "t.lambda"
at = 0x50
storage = "u8"
scale = 1881.6
reciprocal = true
unit = "AFR"
x = { quantity = "engine_speed", at = 0x60, storage = "u8", count = 4, scale = 50 }
evidence = "I"
"#;

fn lib() -> Library {
    let mut lib = Library::default();
    lib.add(Kind::Table, "t", TABLES).unwrap();
    lib.add(Kind::Controller, "layout", CONTROLLER).unwrap();
    lib
}

/// RomRaider's "std" Nissan checksum, written out independently: every big-endian 32-bit
/// word from `start` while below `end`, except the two stored values.
fn romraider_std(image: &[u8], start: usize, end: usize, sumloc: usize, xorloc: usize) -> (u32, u32) {
    let (mut sum, mut xor) = (0u32, 0u32);
    let mut i = start;
    while i < end {
        if i != sumloc && i != xorloc {
            let w = u32::from_be_bytes(image[i..i + 4].try_into().unwrap());
            sum = sum.wrapping_add(w);
            xor ^= w;
        }
        i += 4;
    }
    (sum, xor)
}

fn stock() -> Vec<u8> {
    let mut image: Vec<u8> = (0..256u32).map(|i| (i.wrapping_mul(97) ^ 0x5A) as u8).collect();
    // Timing trims 70, 66, 60, 64 (+6, +2, -4, 0), knock window on for the first two.
    image[0x40..0x44].copy_from_slice(&[0x80 | 70, 0x80 | 66, 60, 64]);
    // Target AFR 1881.6 / raw: 128 → 14.7, 160 → 11.76.
    image[0x50..0x54].copy_from_slice(&[128, 128, 150, 160]);
    image[0x60..0x64].copy_from_slice(&[16, 32, 48, 64]);
    let lib = lib();
    let map = lib.controller("layout").unwrap().calibration.as_ref().unwrap();
    Registry::new().fix_checksums(map, &mut image).unwrap();
    image
}

#[test]
fn nissan_style_checksums_match_romraider() {
    let image = stock();
    let (sum, xor) = romraider_std(&image, 0, 0x100, 0x10, 0x14);
    assert_eq!(u32::from_be_bytes(image[0x10..0x14].try_into().unwrap()), sum);
    assert_eq!(u32::from_be_bytes(image[0x14..0x18].try_into().unwrap()), xor);
    let lib = lib();
    let map = lib.controller("layout").unwrap().calibration.as_ref().unwrap();
    assert!(Registry::new().bad_checksums(map, &image).unwrap().is_empty());
}

#[test]
fn masked_and_reciprocal_tables_decode_and_build() {
    let lib = lib();
    let map = lib.controller("layout").unwrap().calibration.as_ref().unwrap();
    let reg = Registry::new();
    let stock = stock();
    let tables = reg.check_stock(lib.tables(), map, &stock).unwrap();
    let get = |id: &str| tables.iter().find(|t| t.id == id).unwrap().clone();

    let trim = get("t.trim");
    assert_eq!(trim.values, [6.0, 2.0, -4.0, 0.0]);
    assert_eq!(trim.x.name, "Engine speed (RPM)");
    assert_eq!(get("t.window").values, [1.0, 1.0, 0.0, 0.0]);
    let lambda = get("t.lambda");
    assert!((lambda.values[0] - 1.0).abs() < 1e-12);
    assert!((lambda.values[3] - 0.8).abs() < 1e-12);
    assert_eq!(lambda.x.breakpoints, [800.0, 1600.0, 2400.0, 3200.0]);
    let grid = lambda.grid.unwrap();
    assert!(grid.reciprocal);
    // 0.85 is between raw 150 (0.8533) and 151 (0.8477): it snaps to the nearer raw number.
    assert!((grid.snap(0.85) - 128.0 / 151.0).abs() < 1e-12);

    // Change one trim and one target; the knock window bits stay as they were.
    let mut trim2 = trim.clone();
    trim2.values[0] = 10.0;
    let mut lambda2 = lambda.clone();
    lambda2.values[2] = grid.snap(0.85);
    let build = reg.build(lib.tables(), map, &stock, &[trim2, lambda2]).unwrap();
    assert_eq!(build.image[0x40], 0x80 | 74);
    assert_eq!(build.image[0x52], 151);
    assert_eq!(build.changed, [("t.trim".to_string(), 1), ("t.lambda".to_string(), 1)]);
    let (sum, xor) = romraider_std(&build.image, 0, 0x100, 0x10, 0x14);
    assert_eq!(u32::from_be_bytes(build.image[0x10..0x14].try_into().unwrap()), sum);
    assert_eq!(u32::from_be_bytes(build.image[0x14..0x18].try_into().unwrap()), xor);

    // A value the controller cannot store is refused, not clamped.
    let mut bad = trim.clone();
    bad.values[1] = 70.0;
    assert!(reg.build(lib.tables(), map, &stock, &[bad]).unwrap_err().contains("does not fit"));
}

/// GM's P01 and P59, from Patina's own definitions: an image is recognised by its size and
/// signature, its operating-system number is a number, and the operating-system checksum
/// leaves the calibration area out. The image is synthetic.
#[test]
fn gm_images_are_recognised_by_signature_and_number() {
    let lib = Library::load(concat!(env!("CARGO_MANIFEST_DIR"), "/../../defs")).unwrap_or_else(|e| panic!("{e}"));
    let reg = Registry::new();
    let p59 = lib.controller("gm-pcm-p59").unwrap().calibration.as_ref().unwrap();
    let mut img = patina_cal::blank(p59, 0x00, "12587603");
    assert_eq!(img[0x504..0x508], 12_587_603u32.to_be_bytes());
    assert_eq!(patina_cal::read_id(p59, &img).as_deref(), Some("12587603"));
    // No signature yet: not a P59 image.
    assert!(patina_cal::identify(&lib, &img).is_empty());
    for at in [0x1fffe, 0xffffe] {
        img[at..at + 2].copy_from_slice(&[0x4a, 0xfc]);
    }
    img[0x30000] = 0x12;
    img[0x8000] = 0x77; // in the calibration area: not this checksum's business
    reg.fix_checksums(p59, &mut img).unwrap();
    let ids: Vec<&str> = patina_cal::identify(&lib, &img).iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["gm-pcm-p59"]);
    let mut words = 0u16;
    for a in (0..0xffffe).step_by(2) {
        if !(0x4000..0x20000).contains(&a) {
            words = words.wrapping_add(u16::from_be_bytes([img[a], img[a + 1]]));
        }
    }
    assert_eq!(words, 0, "the words, checksum included, add up to zero");
    img[0x8000] = 0x78;
    assert!(reg.bad_checksums(p59, &img).unwrap().is_empty());
    img[0x30000] = 0x13;
    assert_eq!(reg.bad_checksums(p59, &img).unwrap().len(), 1);
}
