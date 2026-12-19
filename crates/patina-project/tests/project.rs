//! A tune project from start to flash record, on the demo controller.

use std::path::{Path, PathBuf};

use patina_cal::{Registry, sha256_hex};
use patina_defs::{Kind, Library, OwnDefinition};
use patina_project::{FlashRecord, FlashResult, NewController, Project};
use patina_session::Table;

fn repo() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

fn lib() -> Library {
    Library::load(repo().join("defs")).unwrap_or_else(|e| panic!("{e}"))
}

fn stock() -> Vec<u8> {
    std::fs::read(repo().join("projects/demo/images/demo-ecm.bin")).unwrap()
}

/// A fresh, empty folder for one test.
fn folder(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("projects").join(name);
    if dir.exists() {
        clear_readonly(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
    }
    dir
}

fn clear_readonly(dir: &Path) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let p = entry.unwrap().path();
        if p.is_dir() {
            clear_readonly(&p);
        } else {
            let mut perm = std::fs::metadata(&p).unwrap().permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perm.set_readonly(false);
            std::fs::set_permissions(&p, perm).unwrap();
        }
    }
}

fn create(dir: &Path, lib: &Library, reg: &Registry) -> Project {
    let image = stock();
    Project::create(
        dir,
        "Demo truck",
        "Invented",
        &[NewController { slot: "ecm", definition: "demo-ecm", own: None, image: &image, how_read: "test fixture" }],
        lib,
        reg,
    )
    .unwrap()
}

fn table<'a>(tables: &'a mut [Table], id: &str) -> &'a mut Table {
    tables.iter_mut().find(|t| t.id == id).unwrap()
}

#[test]
fn a_project_starts_from_stock_and_saves_versions() {
    let (lib, reg) = (lib(), Registry::new());
    let dir = folder("versions");
    let mut p = create(&dir, &lib, &reg);

    // The folder: stock image read-only, tables one per file, readable.
    assert!(std::fs::metadata(dir.join("ecm/stock.bin")).unwrap().permissions().readonly());
    let spark = std::fs::read_to_string(dir.join("ecm/tables/spark.base.toml")).unwrap();
    assert!(spark.contains("table = \"spark.base\""), "{spark}");
    assert_eq!(spark.lines().filter(|l| l.trim_start().starts_with('[')).count(), 9, "one row per line");
    assert_eq!(p.stock_record("ecm").unwrap().calibration_id, "PATINA-DEMO-0001");

    let versions = p.versions().unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!((versions[0].number, versions[0].summary.as_str()), (0, "Stock"));
    let stock_id = versions[0].id.clone();

    let mut tables = p.tables(None).unwrap();
    assert_eq!(tables.len(), 7);
    assert!(tables.iter().all(|t| t.id.starts_with("ecm:")));
    // Nothing changed: nothing to save.
    assert!(p.save(&tables, None, "").unwrap().is_none());

    let spark = table(&mut tables, "ecm:spark.base");
    let i = 4 * spark.cols() + 4;
    spark.values[i] += 2.0;
    let v1 = p.save(&tables, Some("{\"seq\":1}\n"), "").unwrap().unwrap();
    assert_eq!(v1.number, 1);
    assert_eq!(v1.summary, "Spark advance, main: 1 cell");
    assert_eq!(std::fs::read_to_string(dir.join("journal.jsonl")).unwrap(), "{\"seq\":1}\n");

    let lambda = table(&mut tables, "ecm:fuel.lambda_target");
    lambda.values[0] = lambda.snap(0.95);
    let v2 = p.save(&tables, None, "Richer at idle").unwrap().unwrap();
    assert_eq!((v2.number, v2.summary.as_str()), (2, "Richer at idle"));

    // Reopened, the latest version is what was saved, exactly.
    drop(p);
    let p = Project::open(&dir, &lib, &reg).unwrap();
    let again = p.tables(None).unwrap();
    assert_eq!(again, tables);
    assert_eq!(p.versions().unwrap().len(), 3);
    // Any version can be read back.
    let at_v1 = p.tables(Some(&v1.id)).unwrap();
    assert_eq!(at_v1.iter().find(|t| t.id == "ecm:fuel.lambda_target"), p.tables(Some(&stock_id)).unwrap().iter().find(|t| t.id == "ecm:fuel.lambda_target"));

    // Compare: v2 against stock.
    let diff = p.compare(&stock_id, &v2.id).unwrap();
    let names: Vec<_> = diff.iter().map(|c| (c.table.as_str(), c.cells)).collect();
    assert_eq!(names, [("ecm:spark.base", 1), ("ecm:fuel.lambda_target", 1)]);
    assert!((diff[0].largest - 2.0).abs() < 1e-9);
}

#[test]
fn builds_are_checked_and_reproducible() {
    let (lib, reg) = (lib(), Registry::new());
    let dir = folder("builds");
    let mut p = create(&dir, &lib, &reg);
    let stock_id = p.versions().unwrap()[0].id.clone();

    let b = p.build(&reg, &stock_id, "ecm").unwrap();
    assert_eq!(b.image, stock(), "stock builds to the stock image");

    let mut tables = p.tables(None).unwrap();
    let shift = table(&mut tables, "ecm:trans.shift.up.1-2");
    shift.values.iter_mut().for_each(|v| *v += 200.0);
    let v1 = p.save(&tables, None, "").unwrap().unwrap();
    let b1 = p.build(&reg, &v1.id, "ecm").unwrap();
    assert_eq!(b1.changed, vec![("trans.shift.up.1-2".to_string(), 5)]);
    assert_eq!(p.build(&reg, &v1.id, "ecm").unwrap().image, b1.image, "same version, same bytes");

    // A controller read back is recognised as the version flashed to it.
    assert_eq!(p.identify(&reg, "ecm", &b1.image).unwrap().unwrap().id, v1.id);
    assert_eq!(p.identify(&reg, "ecm", &stock()).unwrap().unwrap().id, stock_id);
    let mut other = b1.image.clone();
    other[0x3C0] ^= 0x10;
    assert!(p.identify(&reg, "ecm", &other).unwrap().is_none());

    p.record_flash(FlashRecord {
        version: v1.id.clone(),
        slot: "ecm".into(),
        definition: "demo-ecm".into(),
        sha256: sha256_hex(&b1.image),
        when: "2026-12-15 12:00:00 +0000".into(),
        result: FlashResult::Written,
        note: String::new(),
    })
    .unwrap();
    assert_eq!(p.flashes().unwrap().len(), 1);
    assert_eq!(p.versions().unwrap().len(), 2, "a flash record is not a version");
    assert!(dir.join("flashes.toml").exists());
}

#[test]
fn variants_branch_from_a_version_and_share_flash_history() {
    let (lib, reg) = (lib(), Registry::new());
    let dir = folder("variants");
    let mut p = create(&dir, &lib, &reg);
    let main = p.variant();
    let mut tables = p.tables(None).unwrap();
    table(&mut tables, "ecm:spark.base").values[0] += 1.0;
    p.save(&tables, None, "Base tune").unwrap().unwrap();
    p.record_flash(FlashRecord {
        version: p.versions().unwrap()[0].id.clone(),
        slot: "ecm".into(),
        definition: "demo-ecm".into(),
        sha256: "00".into(),
        when: "now".into(),
        result: FlashResult::Written,
        note: String::new(),
    })
    .unwrap();

    p.new_variant("e85").unwrap();
    assert_eq!(p.variant(), "e85");
    let lambda = table(&mut tables, "ecm:fuel.lambda_target");
    lambda.values.iter_mut().for_each(|v| *v = lambda_snap(*v - 0.05));
    p.save(&tables, None, "E85").unwrap().unwrap();
    let e85_file = std::fs::read_to_string(dir.join("ecm/tables/fuel.lambda_target.toml")).unwrap();
    assert_eq!(p.versions().unwrap().len(), 3);

    p.switch_variant(&main).unwrap();
    assert_eq!(p.versions().unwrap().len(), 2);
    let main_file = std::fs::read_to_string(dir.join("ecm/tables/fuel.lambda_target.toml")).unwrap();
    assert_ne!(main_file, e85_file, "the folder follows the variant");
    assert_ne!(p.tables(None).unwrap(), tables);
    assert_eq!(p.flashes().unwrap().len(), 1, "flash history is the truck's, not the variant's");
    let mut v = p.variants().unwrap();
    v.sort();
    assert_eq!(v, vec!["e85".to_string(), main]);
    assert!(p.new_variant("bad name").is_err());
}

fn lambda_snap(v: f64) -> f64 {
    let step = 0.1 / 14.7;
    (v / step).round() * step
}

#[test]
fn damaged_or_unknown_stock_images_are_refused() {
    let (lib, reg) = (lib(), Registry::new());
    let mut bad = stock();
    bad[0x0800] ^= 1;
    let err = Project::create(
        &folder("refused"),
        "x",
        "",
        &[NewController { slot: "ecm", definition: "demo-ecm", own: None, image: &bad, how_read: "" }],
        &lib,
        &reg,
    )
    .err()
    .unwrap();
    assert!(err.contains("checksums do not match"), "{err}");

    // Someone replaced the stock image after the fact.
    let dir = folder("tampered");
    drop(create(&dir, &lib, &reg));
    let stock_toml = std::fs::read_to_string(dir.join("ecm/stock.toml")).unwrap();
    assert!(stock_toml.contains("sha256"));
    // The project reads its stock from history, not the folder, so a changed file is ignored:
    clear_readonly(&dir);
    std::fs::write(dir.join("ecm/stock.bin"), b"junk").unwrap();
    assert!(Project::open(&dir, &lib, &reg).is_ok());
}

#[test]
fn a_definition_that_came_with_the_read_stays_with_the_project() {
    let reg = Registry::new();
    // The definition reaches Patina with the image (as another tool's would), not from defs/.
    let mut bare = lib();
    for id in bare.controllers().keys().cloned().collect::<Vec<_>>() {
        bare.remove(Kind::Controller, &id);
    }
    let own = OwnDefinition {
        id: "read-ecm".into(),
        controller: std::fs::read_to_string(repo().join("defs/controllers/demo-ecm.toml")).unwrap(),
        tables: "[[table]]\nid = \"test.unused\"\nname = \"Unused\"\ncategory = \"Test\"\nvalues = [\"number\"]\nx = [\"engine_speed\"]\n".into(),
    };
    let image = stock();
    let dir = folder("own-definition");
    let new = |definition, own| NewController { slot: "ecm", definition, own, image: &image, how_read: "test" };
    let err = Project::create(&dir, "x", "", &[new("demo-ecm", Some(&own))], &bare, &reg).err().unwrap();
    assert!(err.contains("not 'demo-ecm'"), "{err}");
    let p = Project::create(&dir, "Read truck", "", &[new("read-ecm", Some(&own))], &bare, &reg).unwrap();
    assert_eq!(p.slots()[0].definition, "read-ecm");
    assert_eq!(p.definition("ecm").unwrap().id, "read-ecm");
    assert!(dir.join("ecm/definition/controller.toml").is_file());
    assert!(std::fs::read_to_string(dir.join("ecm/definition/tables.toml")).unwrap().contains("test.unused"));
    drop(p);
    // Opened again with a library that has never heard of it.
    let p = Project::open(&dir, &bare, &reg).unwrap();
    assert!(!p.tables(None).unwrap().is_empty());
}

#[test]
fn the_kept_definition_can_be_corrected_as_a_version() {
    let (lib, reg) = (lib(), Registry::new());
    let controller = std::fs::read_to_string(repo().join("defs/controllers/demo-ecm.toml")).unwrap();
    let own = OwnDefinition { id: "read-ecm".into(), controller: controller.clone(), tables: String::new() };
    let image = stock();
    let dir = folder("set-definition");
    let new = NewController { slot: "ecm", definition: "read-ecm", own: Some(&own), image: &image, how_read: "test" };
    let mut p = Project::create(&dir, "Read truck", "", &[new], &lib, &reg).unwrap();
    // An edit saved first: it must survive the definition changing.
    let mut tables = p.tables(None).unwrap();
    let spark = table(&mut tables, "ecm:spark.base");
    spark.values[0] += 1.0;
    let edited = spark.values[0];
    p.save(&tables, None, "More spark").unwrap().unwrap();

    let renamed = controller.replace("name = \"Spark advance, main\"", "name = \"Spark advance, gasoline\"");
    assert_ne!(renamed, controller);
    let v = p.set_definition(&lib, &reg, "ecm", &renamed, "", "Name the spark map for its fuel").unwrap().unwrap();
    assert_eq!(v.number, 2);
    let tables = p.tables(None).unwrap();
    let spark = tables.iter().find(|t| t.id == "ecm:spark.base").unwrap();
    assert_eq!(spark.name, "Spark advance, gasoline");
    assert_eq!(spark.values[0], edited);
    assert!(std::fs::read_to_string(dir.join("ecm/definition/controller.toml")).unwrap().contains("gasoline"));

    // Dropping a table the project has is refused, and so is one that misdescribes stock.
    let start = renamed.find("[[calibration.table]]\ntable = \"fuel.lambda_target\"").unwrap();
    let end = renamed[start + 1..].find("[[calibration.table]]").map_or(renamed.len(), |e| start + 1 + e);
    let dropped = format!("{}{}", &renamed[..start], &renamed[end..]);
    let err = p.set_definition(&lib, &reg, "ecm", &dropped, "", "").unwrap_err();
    assert!(err.contains("drops table fuel.lambda_target"), "{err}");
    let wrong = renamed.replace("known = [\"PATINA-DEMO-0001\"]", "known = [\"SOMETHING-ELSE-01\"]");
    assert!(p.set_definition(&lib, &reg, "ecm", &wrong, "", "").is_err());

    drop(p);
    let p = Project::open(&dir, &lib, &reg).unwrap();
    assert_eq!(p.versions().unwrap().len(), 3);
}

/// A controller known only well enough to reprogram (`[flash]`, no `[calibration]`): its
/// images are identified by its software, a project starts from one with no tables, and
/// version 0 builds back to the image with its sums checked.
#[test]
fn a_controller_known_only_by_its_flash_section_starts_a_project() {
    const DEF: &str = r#"
name = "Flash-only ECM"
kind = "ECM"
family = "test"
[flash]
method = "test-method"
size = 0x1000
match = [{ at = 0x10, text = "SOFT1" }]
writes = [0x400, 0x1000]
evidence = "I"
[[flash.checksum]]
algorithm = "sum16"
range = [0x400, 0x1000]
at = 0x400
"#;
    let reg = Registry::new();
    let mut lib = lib();
    lib.add(patina_defs::Kind::Controller, "flash-only", DEF).unwrap();
    let map = lib.controller("flash-only").unwrap().calibration.clone().expect("a map from [flash]");
    assert!(map.tables.is_empty() && map.checksums.len() == 1);
    let mut image = vec![0x5a; 0x1000];
    image[0x10..0x15].copy_from_slice(b"SOFT1");
    reg.fix_checksums(&map, &mut image).unwrap();
    assert!(patina_cal::identify(&lib, &image).iter().any(|c| c.id == "flash-only"));
    let mut other = image.clone();
    other[0x14] = b'2';
    assert!(!patina_cal::identify(&lib, &other).iter().any(|c| c.id == "flash-only"), "another software");

    let dir = folder("flash-only");
    let new = |image| NewController { slot: "ecm", definition: "flash-only", own: None, image, how_read: "test" };
    let mut broken = image.clone();
    broken[0x800] ^= 1;
    let err = Project::create(&dir, "x", "", &[new(&broken)], &lib, &reg).err().unwrap();
    assert!(err.contains("checksum"), "a sum that fails is refused: {err}");
    let p = Project::create(&dir, "Flash only", "", &[new(&image)], &lib, &reg).unwrap();
    assert!(p.tables(None).unwrap().is_empty());
    let v0 = p.versions().unwrap().into_iter().last().unwrap();
    let b = p.build(&reg, &v0.id, "ecm").unwrap();
    assert_eq!(b.image, image);
    assert!(std::fs::read_to_string(dir.join("ecm/stock.toml")).unwrap().contains("SOFT1"), "its software as the calibration ID");
}
