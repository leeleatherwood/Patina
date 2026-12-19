//! Each MCP tool's `inputSchema` and the struct its arguments are read into are written
//! separately. This keeps them in step: a tool called with a key no struct has answers that
//! the key is unknown and names every field its struct does have; those must be the schema's
//! properties, no more and no less.

use std::collections::BTreeSet;

use patina_defs::Library;
use patina_engine::{Engine, tools};
use patina_session::ClientKind;
use serde_json::json;

/// The fields serde lists after "unknown field `…`, ": "expected one of `a`, `b`",
/// "expected `a`", or "there are no fields".
fn fields_named(message: &str) -> Option<BTreeSet<String>> {
    let rest = &message[message.find("unknown field `")?..];
    let rest = &rest[rest.find("`, ")? + 3..];
    if rest.starts_with("there are no fields") {
        return Some(BTreeSet::new());
    }
    let list = rest.strip_prefix("expected one of ").or_else(|| rest.strip_prefix("expected "))?;
    Some(list.split('`').skip(1).step_by(2).map(str::to_string).collect())
}

#[test]
fn every_tool_schema_names_its_struct_fields() {
    let lib = Library::load_default().unwrap();
    let e = Engine::new(lib, patina_vendor::behaviors(&[&patina_nissan::Nissan]), None).unwrap();
    let me = e.session().connect(ClientKind::Ai, "schema test").unwrap();
    let mut checked = 0;
    let mut wrong = Vec::new();
    for t in tools::all() {
        let Err(msg) = (t.run)(&e, me, &json!({ "not_an_argument": 1 })) else { continue };
        let Some(fields) = fields_named(&msg) else { continue };
        let schema = (t.schema)();
        let props: BTreeSet<String> = schema["properties"].as_object().map(|p| p.keys().cloned().collect()).unwrap_or_default();
        if fields != props {
            wrong.push(format!(
                "{}: only in the struct {:?}, only in the schema {:?}",
                t.name,
                fields.difference(&props).collect::<Vec<_>>(),
                props.difference(&fields).collect::<Vec<_>>()
            ));
        }
        checked += 1;
    }
    assert!(wrong.is_empty(), "schemas and argument structs differ:\n{}", wrong.join("\n"));
    // Most tools read their arguments into a struct that refuses unknown keys.
    assert!(checked >= 40, "only {checked} tools could be checked");
}
