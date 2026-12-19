//! The project tools: list, save and restore versions, create and switch variants, on a demo
//! project made for the test.

use std::path::PathBuf;

use patina_cal::Registry;
use patina_defs::Library;
use patina_engine::{Engine, tools};
use patina_project::{NewController, Project};
use patina_session::{ClientId, Edit, Op};
use serde_json::{Value, json};

fn repo() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

fn call(e: &Engine, name: &str, args: Value) -> Result<Value, String> {
    let r = tools::call(e, ClientId::ENGINE, name, &args).expect("a tool");
    if r["isError"] == true { Err(r["content"][0]["text"].as_str().unwrap_or_default().to_string()) } else { Ok(r["structuredContent"].clone()) }
}

#[test]
fn versions_are_saved_restored_and_kept_per_variant() {
    let lib = Library::load(repo().join("defs")).unwrap();
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("project-tools");
    if dir.exists() {
        // The stock image is read-only.
        for f in walk(&dir) {
            let mut p = std::fs::metadata(&f).unwrap().permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            p.set_readonly(false);
            std::fs::set_permissions(&f, p).unwrap();
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
    let image = std::fs::read(repo().join("projects/demo/images/demo-ecm.bin")).unwrap();
    let new = NewController { slot: "ecm", definition: "demo-ecm", own: None, image: &image, how_read: "test fixture" };
    Project::create(&dir, "Demo truck", "Invented", &[new], &lib, &Registry::new()).unwrap();
    let e = Engine::new(lib, patina_vendor::behaviors(&[]), None).unwrap();
    let project = dir.display().to_string();

    let v = call(&e, "list_versions", json!({ "project": project })).unwrap();
    assert_eq!(v["versions"].as_array().unwrap().len(), 1, "{v}");
    assert!(v["unsaved"].is_null(), "the tables are not in the session yet");
    assert!(call(&e, "save_version", json!({ "project": project, "rationale": "x" })).is_err());

    let r = call(&e, "restore_version", json!({ "project": project, "version": "0" })).unwrap();
    assert_eq!(r["tables_changed"], 0);
    assert!(r["tables_loaded"].as_u64().unwrap() > 0, "{r}");

    // One cell changed, then saved.
    let id = e.session().state().tables.keys().find(|t| t.ends_with("spark.base")).cloned().unwrap();
    let cells = e.session().table(&id).unwrap().all();
    e.session().edit(ClientId::ENGINE, Edit::new(&id, cells, Op::Add { delta: 1.0 }).because("more")).unwrap();
    let v = call(&e, "list_versions", json!({ "project": project })).unwrap();
    assert_eq!(v["unsaved"][0]["table"], id.as_str(), "{v}");
    let s = call(&e, "save_version", json!({ "project": project, "rationale": "More spark" })).unwrap();
    assert_eq!(s["saved"]["version"], 1, "{s}");
    assert_eq!(call(&e, "save_version", json!({ "project": project, "rationale": "again" })).unwrap()["saved"], Value::Null);

    // Back to stock in the draft, and forward again.
    assert_eq!(call(&e, "restore_version", json!({ "project": project, "version": "0" })).unwrap()["tables_changed"], 1);
    let first = call(&e, "list_versions", json!({ "project": project })).unwrap()["variant"].as_str().unwrap().to_string();
    assert!(call(&e, "switch_variant", json!({ "project": project, "variant": first })).unwrap_err().contains("save or undo"));
    assert_eq!(call(&e, "restore_version", json!({ "project": project, "version": "1" })).unwrap()["tables_changed"], 1);

    // A variant: its own versions, the first one's kept.
    assert_eq!(call(&e, "create_variant", json!({ "project": project, "name": "race" })).unwrap()["variant"], "race");
    let r = call(&e, "switch_variant", json!({ "project": project, "variant": first })).unwrap();
    assert_eq!((r["variant"].as_str(), r["tables_changed"].as_u64()), (Some(first.as_str()), Some(0)), "{r}");
    assert!(call(&e, "restore_version", json!({ "project": project, "version": "7" })).unwrap_err().contains("no version '7'"));
}

fn walk(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() { out.extend(walk(&p)) } else { out.push(p) }
    }
    out
}
