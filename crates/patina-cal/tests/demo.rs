//! The demo controller's image (`projects/demo/images/demo-ecm.bin`) and the build checks, end
//! to end.
//!
//! The image is composed from `projects/demo/demo-calibration.json` through the demo
//! controller's calibration map. Run with `PATINA_BLESS=1` to rewrite it after changing either.

use std::path::PathBuf;

use patina_cal::{Registry, identify, read_id};
use patina_defs::Library;
use patina_session::Table;

fn repo() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

fn lib() -> Library {
    Library::load(repo().join("defs")).unwrap_or_else(|e| panic!("{e}"))
}

/// The demo tables under their standard ids, in canonical units.
fn demo_tables() -> Vec<Table> {
    let text = std::fs::read_to_string(repo().join("projects/demo/demo-calibration.json")).unwrap();
    let tables: Vec<Table> = serde_json::from_str(&text).unwrap();
    tables
        .into_iter()
        .map(|mut t| {
            t.id = match t.id.as_str() {
                "spark_main" => "spark.base",
                "afr_target" => "fuel.lambda_target",
                "knock_retard_max" => "spark.knock.retard_max",
                "injector_deadtime" => "fuel.injector.dead_time",
                "upshift_12" => "trans.shift.up.1-2",
                "upshift_23" => "trans.shift.up.2-3",
                "upshift_34" => "trans.shift.up.3-4",
                other => panic!("no standard id for {other}"),
            }
            .into();
            if t.unit == "AFR" {
                t.values.iter_mut().for_each(|v| *v /= 14.7);
                t.unit = "lambda".into();
            }
            t
        })
        .collect()
}

fn demo_image(reg: &Registry, lib: &Library) -> Vec<u8> {
    let map = lib.controller("demo-ecm").unwrap().calibration.as_ref().unwrap();
    reg.compose(map, 0xFF, "PATINA-DEMO-0001", &demo_tables()).unwrap()
}

#[test]
fn the_demo_image_is_what_the_demo_tables_compose_to() {
    let (reg, lib) = (Registry::new(), lib());
    let want = demo_image(&reg, &lib);
    let path = repo().join("projects/demo/images/demo-ecm.bin");
    if std::env::var_os("PATINA_BLESS").is_some() {
        std::fs::write(&path, &want).unwrap();
    }
    let have = std::fs::read(&path).expect("projects/demo/images/demo-ecm.bin (PATINA_BLESS=1 writes it)");
    assert!(have == want, "projects/demo/images/demo-ecm.bin is stale: run with PATINA_BLESS=1");
}

#[test]
fn the_demo_image_decodes_to_the_demo_tables() {
    let (reg, lib) = (Registry::new(), lib());
    let image = demo_image(&reg, &lib);
    let found = identify(&lib, &image);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, "demo-ecm");
    let map = found[0].calibration.as_ref().unwrap();
    assert_eq!(read_id(map, &image).unwrap(), "PATINA-DEMO-0001");

    let decoded = reg.check_stock(lib.tables(), map, &image).unwrap();
    for want in demo_tables() {
        let got = decoded.iter().find(|t| t.id == want.id).unwrap();
        assert_eq!(got.x.breakpoints, want.x.breakpoints, "{}", want.id);
        for (a, b) in got.values.iter().zip(&want.values) {
            assert!((a - b).abs() < 1e-9, "{}: {a} vs {b}", want.id);
        }
    }
    let spark = decoded.iter().find(|t| t.id == "spark.base").unwrap();
    assert_eq!(spark.quantity, "spark_advance");
    assert_eq!(spark.category, "Spark");
    assert_eq!((spark.min, spark.max), (Some(-10.0), Some(50.0)));
    let g = spark.grid.unwrap();
    assert!((g.scale - 0.1).abs() < 1e-12);
}

#[test]
fn a_build_changes_only_what_was_edited() {
    let (reg, lib) = (Registry::new(), lib());
    let stock = demo_image(&reg, &lib);
    let map = lib.controller("demo-ecm").unwrap().calibration.as_ref().unwrap();
    let mut tables = reg.decode(lib.tables(), map, &stock).unwrap();

    // Nothing edited: the build is the stock image, byte for byte.
    let same = reg.build(lib.tables(), map, &stock, &tables).unwrap();
    assert!(same.image == stock && same.changed.is_empty() && same.bytes_changed == 0);

    // Two degrees more at one cell; leaner by 0.01 lambda everywhere.
    let spark = tables.iter_mut().find(|t| t.id == "spark.base").unwrap();
    let before = spark.get(4, 4);
    let i = 4 * spark.cols() + 4;
    spark.values[i] = before + 2.0;
    let lambda = tables.iter_mut().find(|t| t.id == "fuel.lambda_target").unwrap();
    let afr_step = 0.1 / 14.7;
    lambda.values.iter_mut().for_each(|v| *v = ((*v + afr_step) / afr_step).round() * afr_step);
    let b = reg.build(lib.tables(), map, &stock, &tables).unwrap();
    assert_eq!(b.changed, vec![("spark.base".to_string(), 1), ("fuel.lambda_target".to_string(), 81)]);
    // The lambda cells, the spark cell's one or two bytes, at most the checksum's two.
    assert!((81 + 1..=81 + 2 + 2).contains(&b.bytes_changed), "{}", b.bytes_changed);
    assert!(reg.bad_checksums(map, &b.image).unwrap().is_empty());
    let after = reg.decode(lib.tables(), map, &b.image).unwrap();
    assert!((after.iter().find(|t| t.id == "spark.base").unwrap().get(4, 4) - (before + 2.0)).abs() < 1e-9);
}

#[test]
fn a_build_refuses_what_the_controller_cannot_store() {
    let (reg, lib) = (Registry::new(), lib());
    let stock = demo_image(&reg, &lib);
    let map = lib.controller("demo-ecm").unwrap().calibration.as_ref().unwrap();
    let mut tables = reg.decode(lib.tables(), map, &stock).unwrap();
    let spark = tables.iter_mut().find(|t| t.id == "spark.base").unwrap();
    spark.values[0] = 10.04;
    let err = reg.build(lib.tables(), map, &stock, &tables).unwrap_err();
    assert!(err.contains("cannot store 10.04"), "{err}");

    let spark = tables.iter_mut().find(|t| t.id == "spark.base").unwrap();
    spark.values[0] = 4000.0;
    let err = reg.build(lib.tables(), map, &stock, &tables).unwrap_err();
    assert!(err.contains("does not fit"), "{err}");

    // A damaged stock image is refused before anything is built.
    let mut bad = stock.clone();
    bad[0x0800] ^= 1;
    let err = reg.build(lib.tables(), map, &bad, &[]).unwrap_err();
    assert!(err.contains("checksums do not match"), "{err}");
}

#[test]
fn the_repository_maps_name_only_what_this_build_has() {
    let lib = lib();
    let reg = Registry::new();
    for c in lib.controllers().values() {
        if let Some(map) = &c.calibration {
            assert_eq!(reg.check_map(map), Vec::<String>::new(), "{}", c.id);
        }
    }
    for p in lib.patches().values() {
        assert_eq!(reg.check_patch(p), Vec::<String>::new(), "{}", p.id);
    }
}

#[test]
fn a_checksum_setting_the_algorithm_does_not_take_is_refused() {
    let lib = lib();
    let reg = Registry::new();
    let mut map = lib.controller("demo-ecm").and_then(|c| c.calibration.clone()).expect("demo map");
    let c = &mut map.checksums[0];
    c.params.insert("stroe".into(), toml::Value::String("negate".into()));
    c.params.insert("store".into(), toml::Value::String("twice".into()));
    let problems = reg.check_map(&map).join("\n");
    assert!(problems.contains("takes no setting 'stroe' (it takes: store)"), "{problems}");
    assert!(problems.contains("store 'twice'"), "{problems}");
    map.checksums[0].algorithm = "sum12".into();
    map.codec = Some("nope".into());
    let problems = reg.check_map(&map).join("\n");
    assert!(problems.contains("checksum 'sum12' is not part of this build"), "{problems}");
    assert!(problems.contains("codec 'nope' is not part of this build"), "{problems}");
}
