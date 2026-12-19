//! A small set of RomRaider definitions in the Nissan style, imported, loaded as Patina
//! definitions, and used end to end: decoding an image, checking it, building a change.

use patina_cal::Registry;
use patina_defs::{Kind, Library};
use patina_romraider::Definitions;

const SCALINGS: &str = r#"<roms>
<scalingbase name="RPM (x*50)" units="RPM" expression="x*50" to_byte="x/50"/>
<scalingbase name="Load (x*0.78125)" units="%" expression="x*0.78125" to_byte="x/0.78125"/>
<scalingbase name="Target AFR (1881.6/x)" units="Target AFR (Gasoline Scale)" expression="1881.6/x" to_byte="1881.6/x"/>
<scalingbase name="Degrees Adjustment (x-64)" units="Timing Adjustment (°)" expression="x-64" to_byte="x+64"/>
<scalingbase name="Knock Window" units="Knock Window (0: Off | 1: On)" expression="x" to_byte="x"/>
<scalingbase name="ms (x*0.01)" units="ms" expression="x*0.01" to_byte="x/0.01"/>
<scalingbase name="Voltage sqrt(x*1280000)" units="V" expression="sqrt(x*1280000)" to_byte="x^2/1280000"/>
"#;

const TEMPLATE: &str = r#"<rom>
  <romid><xmlid>TPL</xmlid><make>Nissan</make></romid>
  <table type="3D" name="Target AFR Map (8x8)" category="Fuel Delivery//Air Fuel Ratio//Main" storagetype="uint8" sizex="4" sizey="3">
    <scaling base="Target AFR (1881.6/x)"/>
    <table type="X Axis" name="Cylinder Filling Up Efficiency" storagetype="uint8"><scaling base="Load (x*0.78125)"/></table>
    <table type="Y Axis" name="Engine Speed" storagetype="uint8"><scaling base="RPM (x*50)"/></table>
    <description>Target air-fuel ratio.</description>
  </table>
  <table type="3D" name="High Octane Ignition Timing Map (16x16)" category="Ignition Timing//Main" storagetype="uint8" sizex="4" sizey="3" mask="7F">
    <scaling base="Degrees Adjustment (x-64)"/>
    <table type="X Axis" name="Cylinder Filling Up Efficiency" storagetype="uint8"><scaling base="Load (x*0.78125)"/></table>
    <table type="Y Axis" name="Engine Speed" storagetype="uint8"><scaling base="RPM (x*50)"/></table>
    <description>Trim added to the computed MBT advance.</description>
  </table>
  <table type="3D" name="High Octane Ignition Timing Map Knock Window" category="Ignition Timing//Knock Control" storagetype="uint8" sizex="4" sizey="3" mask="80">
    <scaling base="Knock Window"/>
    <table type="X Axis" name="Cylinder Filling Up Efficiency" storagetype="uint8"><scaling base="Load (x*0.78125)"/></table>
    <table type="Y Axis" name="Engine Speed" storagetype="uint8"><scaling base="RPM (x*50)"/></table>
  </table>
  <table type="2D" name="Cranking Fuel" category="Engine Start" storagetype="uint16" sizex="3">
    <scaling base="ms (x*0.01)"/>
    <table type="Static X Axis" name="Coolant Temperature (°F)" sizex="3"><data>-40</data><data>32</data><data>212</data></table>
  </table>
  <table type="2D" name="Rev Limit" category="Fuel Cut" storagetype="uint8" sizey="2">
    <scaling base="RPM (x*50)"/>
    <table type="Static Y Axis" name="Fuel" sizey="2"><data>Cut</data><data>Restore</data></table>
  </table>
  <table type="2D" name="Throttle Table" category="Throttle" storagetype="uint8" sizex="3">
    <scaling base="ms (x*0.01)"/>
    <table type="Static X Axis" name="Engine Speed" storagetype="uint8"><scaling base="RPM (x*50)"/></table>
  </table>
  <table type="1D" name="Injector Latency" category="Fuel" storagetype="uint16"><scaling base="ms (x*0.01)"/></table>
  <table type="1D" name="MAF Voltage" category="Airflow" storagetype="uint16"><scaling base="Voltage sqrt(x*1280000)"/></table>
  <table type="BitwiseSwitch" name="Flags" storagetype="uint8"/>
</rom>"#;

const ROM: &str = r#"<rom base="TPL">
  <romid>
    <xmlid>TEST1</xmlid><internalidaddress>100</internalidaddress><internalidstring>TEST1</internalidstring>
    <make>Nissan</make><model>Titan</model><year>2007</year><memmodel>SH7058</memmodel><filesize>4kb</filesize>
  </romid>
  <checksum type="alt" start="0x200" end="0x2FE" sumloc="0x1F0" xorloc="0x1F4"/>
  <checksum type="std" start="0" end="0xFFF" sumloc="0x180" xorloc="0x184"/>
  <table name="Target AFR Map (8x8)" storageaddress="0x400">
    <table type="X Axis" storageaddress="0x300"/><table type="Y Axis" storageaddress="0x310"/>
  </table>
  <table name="High Octane Ignition Timing Map (16x16)" storageaddress="0x420">
    <table type="X Axis" storageaddress="0x300"/><table type="Y Axis" storageaddress="0x310"/>
  </table>
  <table name="High Octane Ignition Timing Map Knock Window" storageaddress="0x420">
    <table type="X Axis" storageaddress="0x300"/><table type="Y Axis" storageaddress="0x310"/>
  </table>
  <table name="Cranking Fuel" storageaddress="0x440"/>
  <table name="Rev Limit" storageaddress="0x450"/>
  <table name="Throttle Table" storageaddress="0x460"><table type="X Axis" storageaddress="0x320"/></table>
  <table name="Injector Latency" storageaddress="0x470"/>
  <table name="MAF Voltage" storageaddress="0x480"/>
  <table name="Flags" storageaddress="0x490"/>
  <table name="CID1100 supmask" storageaddress="0x7E83"/>
</rom>"#;

fn definitions() -> Definitions {
    let mut d = Definitions::default();
    d.add(SCALINGS, "ScalingData.xml").unwrap();
    d.add(TEMPLATE, "A2L.xml").unwrap();
    d.add(&format!("<?xml version=\"1.0\"?>\n{ROM}"), "TEST1.xml").unwrap();
    d
}

/// RomRaider's "std"/"alt" calculation, written out independently.
fn romraider(image: &[u8], start: usize, end: usize, sumloc: usize, xorloc: usize) -> (u32, u32) {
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

/// Fix checksums as RomRaider would: "alt" first, then "std", which covers it.
fn romraider_fix(image: &mut [u8]) {
    for (start, end, s, x) in [(0x200, 0x2FE, 0x1F0, 0x1F4), (0, 0xFFF, 0x180, 0x184)] {
        let (sum, xor) = romraider(image, start, end, s, x);
        image[s..s + 4].copy_from_slice(&sum.to_be_bytes());
        image[x..x + 4].copy_from_slice(&xor.to_be_bytes());
    }
}

fn image() -> Vec<u8> {
    let mut img: Vec<u8> = (0..4096u32).map(|i| (i.wrapping_mul(131) >> 3) as u8).collect();
    img[0x100..0x105].copy_from_slice(b"TEST1");
    img[0x300..0x304].copy_from_slice(&[64, 96, 128, 160]); // 50, 75, 100, 125 %
    img[0x310..0x313].copy_from_slice(&[16, 40, 80]); // 800, 2000, 4000 rpm
    for y in 0..3 {
        for x in 0..4 {
            img[0x400 + y * 4 + x] = (128 + y * 10 + x) as u8;
            let flag = if x < 2 { 0x80 } else { 0 };
            img[0x420 + y * 4 + x] = flag | (64 + y * 4 + x) as u8;
        }
    }
    for (i, v) in [500u16, 300, 100].iter().enumerate() {
        img[0x440 + 2 * i..0x442 + 2 * i].copy_from_slice(&v.to_be_bytes());
    }
    img[0x450..0x452].copy_from_slice(&[130, 128]);
    img[0x320..0x323].copy_from_slice(&[10, 20, 30]);
    img[0x460..0x463].copy_from_slice(&[1, 2, 3]);
    img[0x470..0x472].copy_from_slice(&100u16.to_be_bytes());
    romraider_fix(&mut img);
    img
}

/// The repository's definitions: the standard tables say which RomRaider tables they are.
fn lib() -> Library {
    Library::load(concat!(env!("CARGO_MANIFEST_DIR"), "/../../defs")).unwrap_or_else(|e| panic!("{e}"))
}

fn library(import: &patina_romraider::Import) -> Library {
    let mut lib = Library::default();
    let fuel = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../defs/tables/fuel.toml")).unwrap();
    lib.add(Kind::Table, "fuel", &fuel).unwrap();
    for (name, text) in &import.catalogues {
        lib.add(Kind::Table, name, text).unwrap_or_else(|e| panic!("{name}: {e}\n{text}"));
    }
    for c in &import.controllers {
        lib.add(Kind::Controller, &c.id, &c.toml).unwrap_or_else(|e| panic!("{}: {e}\n{}", c.id, c.toml));
    }
    lib
}

#[test]
fn converts_what_patina_can_represent_and_says_what_it_cannot() {
    let import = definitions().convert(&lib());
    assert_eq!(import.controllers.len(), 1, "the template is not a controller: {:?}", import.not_imported);
    let c = &import.controllers[0];
    assert_eq!(c.id, "nissan-test1");
    assert_eq!(c.title, "Nissan Titan 2007 (TEST1)");
    assert_eq!(c.standard, ["fuel.lambda_target"]);
    assert_eq!(c.tables, 7);
    let skipped: Vec<&str> = c.skipped.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(skipped, ["MAF Voltage", "Flags"], "logger entries are not tables");
    assert!(c.skipped[0].1.contains("neither linear nor reciprocal"));
    assert!(c.toml.contains("# - Flags: bitwiseswitch tables are not supported yet"));
    let cat = &import.catalogues["nissan-romraider"];
    assert!(cat.contains("id = \"nissan.high_octane_ignition_timing_map_16x16\""));
    assert!(cat.contains("Trim added to the computed MBT advance."));
    assert!(!cat.contains("target_afr"), "mapped to the standard table instead");
}

#[test]
fn imported_definitions_decode_check_and_build() {
    let import = definitions().convert(&lib());
    let lib = library(&import);
    let map = lib.controller("nissan-test1").unwrap().calibration.as_ref().unwrap();
    let reg = Registry::new();
    let stock = image();
    assert_eq!(patina_cal::identify(&lib, &stock).len(), 1);
    let tables = reg.check_stock(lib.tables(), map, &stock).unwrap_or_else(|e| panic!("{e}"));
    let get = |id: &str| tables.iter().find(|t| t.id == id).unwrap_or_else(|| panic!("{id}")).clone();

    // Target AFR, turned so engine speed runs across: Patina (row r, column c) is RomRaider
    // (x = r, y = c), stored as 1881.6 / raw AFR.
    let lambda = get("fuel.lambda_target");
    assert_eq!(lambda.name, "Target AFR Map (8x8)");
    assert_eq!(lambda.x.breakpoints, [800.0, 2000.0, 4000.0]);
    assert_eq!(lambda.y.as_ref().unwrap().breakpoints, [50.0, 75.0, 100.0, 125.0]);
    assert_eq!(lambda.y.as_ref().unwrap().name, "Cylinder Filling Up Efficiency");
    assert!((lambda.get(1, 2) - 128.0 / 149.0).abs() < 1e-12);
    assert!((lambda.get(0, 0) - 1.0).abs() < 1e-12, "raw 128 is 14.7 AFR");

    let trim = get("nissan.high_octane_ignition_timing_map_16x16");
    assert_eq!(trim.quantity, "spark_advance");
    assert_eq!(trim.get(2, 3), 11.0);
    let window = get("nissan.high_octane_ignition_timing_map_knock_window");
    assert_eq!(window.get(0, 0), 1.0);
    assert_eq!(window.get(0, 3), 0.0);

    let crank = get("nissan.cranking_fuel");
    assert_eq!(crank.x.name, "Coolant Temperature");
    assert_eq!(crank.x.breakpoints, [-40.0, 0.0, 100.0], "°F converted to °C");
    assert_eq!(crank.values, [5.0, 3.0, 1.0]);
    let rev = get("nissan.rev_limit");
    assert_eq!(rev.x.name, "Fuel: 0 Cut, 1 Restore");
    assert_eq!(rev.values, [6500.0, 6400.0]);
    assert_eq!(get("nissan.throttle_table").x.breakpoints, [500.0, 1000.0, 1500.0], "the template's static axis, stored in this ROM");
    assert_eq!(get("nissan.injector_latency").values, [1.0]);

    // A richer target and more advance in one cell; the knock window bits stay.
    let mut lambda2 = lambda.clone();
    let g = lambda.grid.unwrap();
    let at = lambda2.cols() * 3; // row 3, column 0
    lambda2.values[at] = g.snap(0.85);
    let mut trim2 = trim.clone();
    trim2.values[0] = 3.0;
    let build = reg.build(lib.tables(), map, &stock, &[lambda2, trim2]).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(build.image[0x400 + 3], 151, "RomRaider (x 3, y 0)");
    assert_eq!(build.image[0x420], 0x80 | 67);
    let mut expect = build.image.clone();
    romraider_fix(&mut expect);
    assert_eq!(build.image, expect, "checksums as RomRaider computes them");
}

#[test]
fn templates_and_unknown_files_are_reported() {
    let mut d = Definitions::default();
    d.add(TEMPLATE, "A2L.xml").unwrap();
    d.add(
        &ROM.replace("<checksum type=\"alt\" start=\"0x200\" end=\"0x2FE\" sumloc=\"0x1F0\" xorloc=\"0x1F4\"/>", "")
            .replace("<checksum type=\"std\" start=\"0\" end=\"0xFFF\" sumloc=\"0x180\" xorloc=\"0x184\"/>", ""),
        "TEST1.xml",
    )
    .unwrap();
    let import = d.convert(&lib());
    assert!(import.controllers.is_empty());
    assert_eq!(import.not_imported.len(), 1);
    assert!(import.not_imported[0].1.contains("checksums are not described"));
    assert!(Definitions::default().add("<rom><table", "bad.xml").is_err());
}

#[test]
fn romraider_is_an_interface_that_reads_and_writes_image_files() {
    use patina_flash::{Definition, Interface, ReadRequest, WriteRequest};
    use patina_romraider::RomRaider;

    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("romraider-interface");
    let _ = std::fs::remove_dir_all(&dir);
    let defs = dir.join("definitions");
    std::fs::create_dir_all(defs.join("Nissan")).unwrap();
    std::fs::write(defs.join("ScalingData.xml"), SCALINGS).unwrap();
    std::fs::write(defs.join("A2L.xml"), TEMPLATE).unwrap();
    std::fs::write(defs.join("Nissan").join("TEST1.xml"), format!("<?xml version=\"1.0\"?>\n{ROM}")).unwrap();
    let stock = image();
    let read_from = dir.join("stock.bin");
    std::fs::write(&read_from, &stock).unwrap();

    // Patina's own definitions know nothing of this controller.
    let mut base = Library::default();
    let fuel = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../defs/tables/fuel.toml")).unwrap();
    base.add(Kind::Table, "fuel", &fuel).unwrap();
    assert!(patina_cal::identify(&base, &stock).is_empty());

    let rr = RomRaider::default();
    let setting = defs.to_string_lossy().into_owned();
    let req = |file| ReadRequest { setting: &setting, file, lib: &base };
    let err = rr.read(&ReadRequest { setting: "", file: Some(&read_from), lib: &base }).err().unwrap();
    assert!(err.contains("folder of RomRaider definitions"), "{err}");

    let read = rr.read(&req(Some(&read_from))).unwrap();
    assert_eq!(read.image, stock);
    assert_eq!(read.candidates.len(), 1);
    let c = &read.candidates[0];
    assert_eq!(c.title, "Nissan Titan 2007 (TEST1)");
    assert!(c.notes[0].starts_with("7 tables, as standard: fuel.lambda_target"), "{:?}", c.notes);
    assert!(read.how.contains("stock.bin") && read.how.contains("TEST1"), "{}", read.how);
    let Definition::Own(own) = &c.definition else { panic!("the definition comes with the read") };
    assert!(own.controller.contains("stays with the project"));
    assert!(own.tables.contains("nissan.cranking_fuel"));

    // What the read carries describes the image completely.
    let lib = base.with_own(std::slice::from_ref(own)).unwrap();
    let def = lib.controller(&own.id).unwrap();
    let reg = Registry::new();
    let tables = reg.check_stock(lib.tables(), def.calibration.as_ref().unwrap(), &stock).unwrap();
    let mut rev = tables.iter().find(|t| t.id == "nissan.rev_limit").unwrap().clone();
    rev.values[0] = 6600.0;
    let built = reg.build(lib.tables(), def.calibration.as_ref().unwrap(), &stock, &[rev]).unwrap();

    let out = dir.join("tuned.bin");
    let w = |image: &[u8]| rr.write(&WriteRequest { setting: &setting, file: Some(&out), image, definition: def });
    let said = w(&built.image).unwrap();
    assert!(said.contains("open it in RomRaider"), "{said}");
    assert_eq!(std::fs::read(&out).unwrap(), built.image);

    // An image RomRaider would not recognise is not written.
    let mut other = built.image.clone();
    other[0x100] = b'X';
    std::fs::remove_file(&out).unwrap();
    assert!(w(&other).err().unwrap().contains("no longer identify"));
    assert!(!out.exists());

    // An image no definition knows reads, with nothing to describe it.
    std::fs::write(&read_from, &other).unwrap();
    assert!(rr.read(&req(Some(&read_from))).unwrap().candidates.is_empty());
}
