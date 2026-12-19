//! An invented controller ("ACME") described by an invented TunerPro definition, in the style
//! of the GM definitions: read through the TunerPro interface, loaded as Patina definitions,
//! decoded, changed, built and written. Nothing here describes real hardware.

use patina_cal::Registry;
use patina_defs::{Kind, Library};
use patina_flash::{Definition, Interface, ReadRequest, WriteRequest};
use patina_tunerpro::TunerPro;

const SIZE: usize = 0x4000;

/// Patina's own definition of the controller: where its ID is, its signature, and the one
/// checksum the TunerPro definition leaves to a plugin.
const ACME: &str = r#"
name = "ACME ECM (invented)"
kind = "ecm"
family = "acme"
[calibration]
size = 0x4000
endian = "big"
id = { at = 0x104, len = 4, format = "number" }
signature = [{ at = 0x3ffe, bytes = "a55a" }]
evidence = "I"
[[calibration.checksum]]
algorithm = "sum16"
range = [0x0, 0x3ffe]
at = 0x100
skip = [[0x1000, 0x2000]]
store = "negate"
"#;

fn labels(v: &[&str]) -> String {
    v.iter().enumerate().map(|(i, l)| format!("<LABEL index=\"{i}\" value=\"{l}\" />")).collect()
}

fn axis(id: &str, units: &str, l: &[&str]) -> String {
    format!(
        r#"<XDFAXIS id="{id}" uniqueid="0x0"><EMBEDDEDDATA mmedelementsizebits="16" mmedmajorstridebits="-32" mmedminorstridebits="0" />
        <units>{units}</units><indexcount>{}</indexcount>{}<MATH equation="X"><VAR id="X" /></MATH></XDFAXIS>"#,
        l.len(),
        labels(l)
    )
}

fn table(title: &str, cat: u32, x: &str, y: &str, z: &str, units: &str, eq: &str) -> String {
    format!(
        r#"<XDFTABLE uniqueid="0x1" flags="0x30"><title>{title}</title><description>Invented.</description>
        <CATEGORYMEM index="0" category="{cat}" />{x}{y}
        <XDFAXIS id="z"><EMBEDDEDDATA {z} /><units>{units}</units><MATH equation="{eq}"><VAR id="X" /></MATH></XDFAXIS></XDFTABLE>"#
    )
}

/// The definition. `seg` is the engine segment's checksum address (another layout moves it).
fn xdf(title: &str, seg: u32) -> String {
    let one = axis("y", "", &["0"]);
    let mut items = vec![
        table(
            "S0001 - Spark High-Octane Table (Degrees)",
            1,
            &axis("x", "RPM", &["800", "1600", "2400", "3200"]),
            &axis("y", "Grams/Cyl", &["0.2", "0.4", "0.6"]),
            r#"mmedtypeflags="0x01" mmedaddress="0x1100" mmedelementsizebits="16" mmedrowcount="3" mmedcolcount="4""#,
            "Degrees",
            "X/2",
        ),
        table(
            "F0002 - Power Enrichment (EQ Ratio)",
            2,
            &axis("x", "RPM", &["1000", "3000", "5000"]),
            &one,
            r#"mmedaddress="0x1200" mmedelementsizebits="16" mmedrowcount="1" mmedcolcount="3""#,
            "EQ Ratio",
            "X/1024",
        ),
        table(
            "T0003 - Upshift Speed (MPH)",
            3,
            &axis("x", "% TPS", &["0%", "50%", "100%"]),
            &axis("y", "Shift", &["1-2", "2-3"]),
            r#"mmedtypeflags="0x04" mmedaddress="0x1300" mmedelementsizebits="8" mmedrowcount="2" mmedcolcount="3""#,
            "MPH",
            "X",
        ),
        // Interleaved: one byte in every two.
        table(
            "T0004 - Interleaved Table",
            3,
            &axis("x", "Gear", &["1", "2"]),
            &one,
            r#"mmedaddress="0x1310" mmedelementsizebits="8" mmedrowcount="1" mmedcolcount="2" mmedminorstridebits="16""#,
            "Factor",
            "X/256",
        ),
        // Its RPM axis is stored, and falls: Patina's axes rise.
        format!(
            r#"<XDFTABLE uniqueid="0x2"><title>I0005 - Idle Airflow (Grams/sec)</title>
            <XDFAXIS id="x"><EMBEDDEDDATA mmedaddress="0x1500" mmedelementsizebits="8" /><units>RPM</units><indexcount>4</indexcount><MATH equation="X*25"><VAR id="X" /></MATH></XDFAXIS>
            {one}
            <XDFAXIS id="z"><EMBEDDEDDATA mmedaddress="0x1504" mmedelementsizebits="8" mmedrowcount="1" mmedcolcount="4" /><units>Grams/sec</units><MATH equation="X/10"><VAR id="X" /></MATH></XDFAXIS></XDFTABLE>"#
        ),
        // The same with a rising axis.
        format!(
            r#"<XDFTABLE uniqueid="0x3"><title>I0006 - Idle Airflow In Gear (Grams/sec)</title>
            <XDFAXIS id="x"><EMBEDDEDDATA mmedaddress="0x1510" mmedelementsizebits="8" /><units>RPM</units><indexcount>4</indexcount><MATH equation="X*25"><VAR id="X" /></MATH></XDFAXIS>
            {one}
            <XDFAXIS id="z"><EMBEDDEDDATA mmedaddress="0x1514" mmedelementsizebits="8" mmedrowcount="1" mmedcolcount="4" /><units>Grams/sec</units><MATH equation="X/10"><VAR id="X" /></MATH></XDFAXIS></XDFTABLE>"#
        ),
        // Cells at their own addresses.
        r#"<XDFTABLE uniqueid="0x4"><title>VIN</title>
            <XDFAXIS id="x"><indexcount>1</indexcount></XDFAXIS><XDFAXIS id="y"><indexcount>2</indexcount></XDFAXIS>
            <XDFAXIS id="z"><EMBEDDEDDATA mmedelementsizebits="8" mmedrowcount="2" /><MATH equation="X"><VAR id="X" /></MATH>
            <MATH row="1" col="1" equation="X"><VAR id="X" type="address" address="0x300" sizeinbits="8" /></MATH></XDFAXIS></XDFTABLE>"#
            .to_string(),
        r#"<XDFCONSTANT uniqueid="0x5"><title>F0007 - Fuel Tank Size</title><CATEGORYMEM index="0" category="2" />
            <EMBEDDEDDATA mmedaddress="0x1400" mmedelementsizebits="16" /><units>Gallons</units><MATH equation="X*0.1"><VAR id="X" /></MATH></XDFCONSTANT>"#
            .to_string(),
        r#"<XDFFLAG uniqueid="0x6"><title>S0008 - Knock Sensing Enable</title><CATEGORYMEM index="0" category="1" />
            <EMBEDDEDDATA mmedaddress="0x1402" mmedelementsizebits="8" /><mask>0x01</mask></XDFFLAG>"#
            .to_string(),
    ];
    items.push(format!(
        r#"<XDFCHECKSUM uniqueid="0x7"><title>1 - Operating System Checksum</title><REGION>
        <pluginmoduleid>00000000-0000-0000-0000-000000000000</pluginmoduleid>
        <datastart>0x0</datastart><dataend>0x3FFD</dataend><datasizebits>0x10</datasizebits><storeaddress>0x100</storeaddress><calculationmethod>0x0</calculationmethod>
        </REGION></XDFCHECKSUM>
        <XDFCHECKSUM uniqueid="0x8"><title>2 - Engine Checksum</title><REGION>
        <datastart>{:#X}</datastart><dataend>0x1FFF</dataend><datasizebits>0x10</datasizebits><storeaddress>{seg:#X}</storeaddress><calculationmethod>0x1</calculationmethod>
        </REGION></XDFCHECKSUM>"#,
        seg + 2
    ));
    format!(
        r#"<!-- Written by hand -->
<XDFFORMAT version="1.60">
  <XDFHEADER><flags>0x1</flags><deftitle>{title}</deftitle><description>Invented for Patina's tests.</description><author>Patina</author>
    <BASEOFFSET offset="0" subtract="0" /><DEFAULTS datasizeinbits="16" lsbfirst="0" />
    <REGION type="0xFFFFFFFF" startaddress="0x0" size="0x3FFF" />
    <CATEGORY index="0x0" name="Spark" /><CATEGORY index="0x1" name="Fuel" /><CATEGORY index="0x2" name="Transmission" />
  </XDFHEADER>
  {}
</XDFFORMAT>"#,
        items.join("\n")
    )
}

fn put16(img: &mut [u8], at: usize, v: u16) {
    img[at..at + 2].copy_from_slice(&v.to_be_bytes());
}

fn sum16(img: &[u8], range: (usize, usize), skip: &[(usize, usize)]) -> u16 {
    let mut s = 0u16;
    for a in (range.0..range.1).step_by(2) {
        if !skip.iter().any(|(b, e)| a >= *b && a < *e) {
            s = s.wrapping_add(u16::from_be_bytes([img[a], img[a + 1]]));
        }
    }
    s.wrapping_neg()
}

fn image() -> Vec<u8> {
    let mut img = vec![0u8; SIZE];
    img[0x104..0x108].copy_from_slice(&4242u32.to_be_bytes());
    img[0x3ffe] = 0xa5;
    img[0x3fff] = 0x5a;
    // Spark, half degrees: 10°, 12°, … row by row.
    for i in 0..12u16 {
        put16(&mut img, 0x1100 + 2 * i as usize, 20 + 4 * i);
    }
    // EQ ratio 1.0, 1.125, 1.25 (lambda 1, 0.889, 0.8).
    for (i, v) in [1024u16, 1152, 1280].iter().enumerate() {
        put16(&mut img, 0x1200 + 2 * i, *v);
    }
    // Column after column: 1-2 then 2-3 at 0, 50, 100 % TPS.
    img[0x1300..0x1306].copy_from_slice(&[10, 20, 30, 40, 50, 60]);
    img[0x1310..0x1314].copy_from_slice(&[1, 0, 2, 0]);
    img[0x1500..0x1508].copy_from_slice(&[40, 32, 28, 24, 5, 6, 7, 8]);
    img[0x1510..0x1518].copy_from_slice(&[24, 28, 32, 40, 5, 6, 7, 8]);
    put16(&mut img, 0x1400, 260); // 26 gallons
    img[0x1402] = 0x01;
    // Data in the rest of the segment (a definition whose checksum covered only zeros would hold).
    img[0x1900] = 0x33;
    let seg = sum16(&img, (0x1002, 0x2000), &[]);
    put16(&mut img, 0x1000, seg);
    let os = sum16(&img, (0, 0x3ffe), &[(0x100, 0x102), (0x1000, 0x2000)]);
    put16(&mut img, 0x100, os);
    img
}

fn base(with_acme: bool) -> Library {
    let mut lib = Library::default();
    for t in ["fuel", "spark"] {
        let text = std::fs::read_to_string(format!("{}/../../defs/tables/{t}.toml", env!("CARGO_MANIFEST_DIR"))).unwrap();
        lib.add(Kind::Table, t, &text).unwrap();
    }
    if with_acme {
        lib.add(Kind::Controller, "acme-ecm", ACME).unwrap();
    }
    lib
}

#[test]
fn tunerpro_is_an_interface_that_reads_and_writes_image_files() {
    let dir = std::env::temp_dir().join(format!("patina-tunerpro-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = dir.join("xdf");
    std::fs::create_dir_all(defs.join("other")).unwrap();
    std::fs::write(defs.join("ACME 4242.xdf"), xdf("ACME OS 4242", 0x1000)).unwrap();
    // Another operating system: its engine segment starts elsewhere.
    std::fs::write(defs.join("other").join("ACME 4343.xdf"), xdf("ACME OS 4343", 0x1800)).unwrap();
    std::fs::write(defs.join("protected.xdf"), [0x01u8, 0x9c, 0x00, 0xff]).unwrap();
    let stock = image();
    let from = dir.join("stock.bin");
    std::fs::write(&from, &stock).unwrap();

    let tp = TunerPro::default();
    let setting = defs.to_string_lossy().into_owned();
    let lib = base(true);
    assert_eq!(patina_cal::identify(&lib, &stock).len(), 1, "Patina's own definition identifies the image");

    let read = tp.read(&ReadRequest { setting: &setting, file: Some(&from), lib: &lib }).unwrap();
    assert_eq!(read.image, stock);
    assert_eq!(read.candidates.len(), 1, "only the definition whose checksums hold");
    let c = &read.candidates[0];
    assert_eq!(c.title, "ACME OS 4242");
    assert_eq!(c.notes[0], "calibration ID 4242");
    assert!(c.notes[1].starts_with("6 tables, as standard: spark.base"), "{:?}", c.notes);
    assert_eq!(c.notes[2], "2 checksums held on the image");
    let Definition::Own(own) = &c.definition else { panic!("the definition comes with the read") };
    assert_eq!(own.id, "acme-acme-os-4242");
    assert!(own.controller.contains("TunerPro computes it with a plugin"));
    assert!(own.controller.contains(r#"known = ["4242"]"#));
    for (item, why) in [("T0004 - Interleaved Table", "interleaved"), ("I0005 - Idle Airflow", "strictly increase"), ("VIN", "own address")] {
        let line = own.controller.lines().find(|l| l.starts_with(&format!("# - {item}"))).unwrap_or_else(|| panic!("{item} not listed"));
        assert!(line.contains(why), "{line}");
    }

    // What the read carries describes the image completely.
    let lib2 = lib.with_own(std::slice::from_ref(own)).unwrap();
    let def = lib2.controller(&own.id).unwrap();
    let map = def.calibration.as_ref().unwrap();
    let reg = Registry::new();
    let tables = reg.check_stock(lib2.tables(), map, &stock).unwrap();
    let get = |id: &str| tables.iter().find(|t| t.id == id).unwrap_or_else(|| panic!("{id}"));
    let spark = get("spark.base");
    assert_eq!(spark.x.breakpoints, [800.0, 1600.0, 2400.0, 3200.0]);
    assert_eq!(spark.y.as_ref().unwrap().breakpoints, [200.0, 400.0, 600.0], "grams per cylinder, in mg");
    assert_eq!(&spark.values[..3], &[10.0, 12.0, 14.0]);
    let pe = get("acme.f0002_power_enrichment");
    assert_eq!(pe.quantity, "lambda");
    for (v, want) in pe.values.iter().zip([1.0, 1.0 / 1.125, 0.8]) {
        assert!((v - want).abs() < 1e-9, "{:?}", pe.values);
    }
    let shift = get("acme.t0003_upshift_speed");
    assert_eq!(shift.values.len(), 6);
    assert!((shift.values[1] - 30.0 * 1.609_344).abs() < 1e-9, "column after column: {:?}", shift.values);
    assert!(get("acme.f0007_fuel_tank_size").values[0] > 25.9);
    assert_eq!(get("acme.s0008_knock_sensing_enable").values, [1.0]);
    let idle = get("acme.i0006_idle_airflow_in_gear");
    assert_eq!(idle.x.breakpoints, [600.0, 700.0, 800.0, 1000.0], "a stored axis");
    for (v, want) in idle.values.iter().zip([0.5, 0.6, 0.7, 0.8]) {
        assert!((v - want).abs() < 1e-9, "{:?}", idle.values);
    }

    // A change builds, with both checksums fixed, and writes.
    let mut s = spark.clone();
    s.values[0] = 15.0;
    let built = reg.build(lib2.tables(), map, &stock, &[s]).unwrap();
    assert!(reg.bad_checksums(map, &built.image).unwrap().is_empty());
    assert_ne!(built.image[0x1000..0x1002], stock[0x1000..0x1002], "the engine segment's checksum moved");
    assert_eq!(built.image[0x100..0x102], stock[0x100..0x102], "the operating system's leaves the calibration out");
    let out = dir.join("tuned.bin");
    let said = tp.write(&WriteRequest { setting: &setting, file: Some(&out), image: &built.image, definition: def }).unwrap();
    assert!(said.contains("open it in TunerPro"), "{said}");
    assert_eq!(std::fs::read(&out).unwrap(), built.image);

    // Without Patina's own definition, the plugin's checksum is unknown, and it says so.
    let err = tp.read(&ReadRequest { setting: &setting, file: Some(&from), lib: &base(false) }).err().unwrap();
    assert!(err.contains("do not recognise it") && err.contains("plugins") && err.contains("1 could not be read"), "{err}");

    let _ = std::fs::remove_dir_all(&dir);
}
