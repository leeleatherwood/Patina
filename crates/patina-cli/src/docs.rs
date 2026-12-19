//! The documentation site's generated reference pages (`site/src/reference/generated/`).
//!
//! Each page is rendered from what this build of `patina` contains: the MCP tool catalogue,
//! the command-line help, the adapters, networks, interfaces and flash methods it registers,
//! and the definitions in `defs/` (never a project's, which stays with its owner). The
//! site's hand-written pages include them with `{{#include generated/…}}`.
//!
//! `cargo test -p patina-cli` fails when a page no longer matches the code;
//! `PATINA_BLESS=1 cargo test -p patina-cli docs` writes them again.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use patina_defs::Library;
use patina_engine::tools::{self, Tier};
use patina_flash::Medium;
use patina_transport::{AdapterStatus, Network};
use serde_json::Value;

const HEADER: &str = "<!-- Generated from the code by `PATINA_BLESS=1 cargo test -p patina-cli docs`. \
                      Do not edit: change the code and generate it again. -->\n\n";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every generated page: file name and contents.
fn pages() -> Vec<(&'static str, String)> {
    let lib = Library::load(repo().join("defs")).expect("defs/ loads");
    vec![
        ("mcp-tools.md", mcp_tools()),
        ("cli-help.md", cli_help()),
        ("adapters.md", adapters()),
        ("networks.md", networks()),
        ("interfaces.md", interfaces()),
        ("flash-methods.md", flash_methods(&lib)),
        ("known-hardware.md", known_hardware(&lib)),
        ("standard-tables.md", standard_tables(&lib)),
    ]
}

/// Prose from the code as markdown: `<` and `>` outside code spans escaped, so a placeholder
/// such as `.patina/ecus/<name>` is not taken for an HTML tag.
fn text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_code = false;
    for c in s.chars() {
        match c {
            '`' => {
                in_code = !in_code;
                out.push(c);
            }
            '<' if !in_code => out.push_str("&lt;"),
            '>' if !in_code => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
    out
}

/// Table cell text: one line, pipes escaped.
fn cell(s: &str) -> String {
    text(&s.split_whitespace().collect::<Vec<_>>().join(" ")).replace('|', "\\|")
}

fn or_dash(s: Option<&str>) -> String {
    s.filter(|s| !s.is_empty()).map_or("—".into(), cell)
}

// ---- MCP tools ----

const TIERS: [(Tier, &str); 5] = [
    (Tier::Observe, "Reads the session, the definitions or a vehicle. A vehicle only answers; nothing on it changes."),
    (Tier::Analyze, "Computes without changing anything: image analysis, simulation."),
    (Tier::Draft, "Changes the session's draft, its views or a project's files. Never touches a vehicle."),
    (Tier::Vehicle, "Connects to a vehicle or changes a controller's diagnostic session. Erases and writes nothing."),
    (Tier::Write, "Changes or erases what a controller stores. Destructive."),
];

fn hints(tier: Tier) -> &'static str {
    match tier {
        Tier::Observe | Tier::Analyze => "`readOnlyHint: true`, `idempotentHint: true`",
        Tier::Draft | Tier::Vehicle => "`readOnlyHint: false`, `destructiveHint: false`",
        Tier::Write => "`readOnlyHint: false`, `destructiveHint: true`",
    }
}

/// A JSON schema's type, briefly: `string`, `integer ≥ 0`, `"a" \| "b"`, `array of string`.
fn type_of(s: &Value) -> String {
    if let Some(e) = s.get("enum").and_then(Value::as_array) {
        return e.iter().map(|v| format!("`{v}`")).collect::<Vec<_>>().join(" \\| ");
    }
    for key in ["oneOf", "anyOf"] {
        if let Some(alts) = s.get(key).and_then(Value::as_array) {
            return alts.iter().map(type_of).collect::<Vec<_>>().join(" or ");
        }
    }
    let base = match s.get("type") {
        Some(Value::String(t)) if t == "array" => match s.get("items") {
            Some(items) => format!("array of {}", type_of(items)),
            None => "array".into(),
        },
        Some(Value::String(t)) => t.clone(),
        Some(Value::Array(ts)) => ts.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" or "),
        _ if s.get("properties").is_some() => "object".into(),
        _ => "any".into(),
    };
    let mut bounds = Vec::new();
    if let Some(m) = s.get("minimum") {
        bounds.push(format!("≥ {m}"));
    }
    if let Some(m) = s.get("maximum") {
        bounds.push(format!("≤ {m}"));
    }
    if bounds.is_empty() { base } else { format!("{base} {}", bounds.join(", ")) }
}

fn mcp_tools() -> String {
    let mut out = String::from(HEADER);
    let count = tools::all().count();
    let _ = writeln!(out, "{count} tools, by tier.\n");
    for (tier, about) in TIERS {
        let in_tier: Vec<_> = tools::all().filter(|t| t.tier == tier).collect();
        let mut name = tier.name().to_string();
        name[..1].make_ascii_uppercase();
        let _ = writeln!(out, "## {name} tier\n\n{about}\n\nMCP hints: {}.\n", hints(tier));
        let _ = writeln!(out, "| Tool | What it does |\n|---|---|");
        for t in &in_tier {
            let _ = writeln!(out, "| [`{0}`](#{0}) | {1} |", t.name, cell(t.title));
        }
        out.push('\n');
        for t in in_tier {
            let _ = writeln!(out, "### `{}`\n\n**{}**\n\n{}\n", t.name, text(t.title), text(t.description));
            let schema = (t.schema)();
            let required: Vec<&str> = schema["required"].as_array().map(|r| r.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
            match schema["properties"].as_object().filter(|p| !p.is_empty()) {
                None => out.push_str("No arguments.\n\n"),
                Some(props) => {
                    out.push_str("| Argument | Type | Required | Description |\n|---|---|---|---|\n");
                    for (arg, s) in props {
                        let _ = writeln!(
                            out,
                            "| `{arg}` | {} | {} | {} |",
                            type_of(s),
                            if required.contains(&arg.as_str()) { "yes" } else { "" },
                            or_dash(s["description"].as_str()),
                        );
                    }
                    out.push('\n');
                }
            }
        }
    }
    out
}

// ---- Command line ----

fn cli_help() -> String {
    format!("{HEADER}```text\n{}```\n", super::HELP)
}

fn adapters() -> String {
    let mut out = String::from(HEADER);
    out.push_str("| Scheme | Adapter | Status | Networks | Example | Notes |\n|---|---|---|---|---|---|\n");
    for k in super::registry().kinds() {
        let status = match k.status {
            AdapterStatus::Available => "available",
            AdapterStatus::Planned => "planned",
        };
        let nets: Vec<&str> = k.networks.iter().map(|n| n.name()).collect();
        let _ = writeln!(out, "| `{}` | {} | {status} | {} | `{}` | {} |", k.scheme, cell(k.name), nets.join(", "), k.example, cell(k.notes));
    }
    out
}

fn networks() -> String {
    let registry = super::registry();
    let mut out = String::from(HEADER);
    out.push_str("| Network | OBD-II pins | Nominal rate | Typical use | Adapters available now |\n|---|---|---|---|---|\n");
    for n in Network::ALL {
        let pins: Vec<String> = n.obd_pins().iter().map(u8::to_string).collect();
        let avail: Vec<String> =
            registry.kinds().iter().filter(|k| k.status == AdapterStatus::Available && k.networks.contains(&n)).map(|k| format!("`{}`", k.scheme)).collect();
        let _ = writeln!(
            out,
            "| {} | {} | {:.1} kbit/s | {} | {} |",
            n.name(),
            pins.join(", "),
            f64::from(n.nominal_bitrate()) / 1000.0,
            cell(n.typical_use()),
            if avail.is_empty() { "none yet".into() } else { avail.join(", ") }
        );
    }
    out
}

fn interfaces() -> String {
    let all = super::interfaces();
    let mut out = String::from(HEADER);
    out.push_str("| Interface | Name | Kind | Ready | What it is | Setting |\n|---|---|---|---|---|---|\n");
    for i in all.all().map(|i| i.info()) {
        let kind = match i.medium {
            Medium::Hardware => "on the vehicle",
            Medium::Files => "another tool's files",
        };
        let ready = match &i.not_yet {
            None => "yes".to_string(),
            Some(why) => format!("not yet: {}", cell(why)),
        };
        let setting = i.setting.as_ref().map_or("—".into(), |s| format!("{} (e.g. `{}`)", cell(s.label), s.example));
        let _ = writeln!(out, "| `{}` | {} | {kind} | {ready} | {} | {setting} |", i.id, cell(&i.name), cell(&i.about));
    }
    out
}

fn flash_methods(lib: &Library) -> String {
    let methods = patina_vendor::flash_methods(crate::VENDORS);
    let mut out = String::from(HEADER);
    let ids: Vec<String> = methods.ids().map(|m| format!("`{m}`")).collect();
    let _ = writeln!(out, "Flash methods in this build: {}.\n", ids.join(", "));
    out.push_str("| Controller | Method | Evidence | Writes |\n|---|---|---|---|\n");
    for c in published(lib, "controllers", lib.controllers()) {
        if let Some(f) = &c.flash {
            let _ = writeln!(out, "| `{}` | `{}` | {} | `{:#x}`–`{:#x}` |", c.id, f.method, f.provenance.evidence, f.writes.0, f.writes.1);
        }
    }
    out
}

// ---- Definitions ----

/// The definitions of one folder that are published: everything but a project's.
fn published<'a, T>(lib: &'a Library, folder: &'a str, map: &'a std::collections::BTreeMap<String, T>) -> impl Iterator<Item = &'a T> {
    map.iter().filter(move |(id, _)| !lib.in_project(folder, id)).map(|(_, d)| d)
}

fn known_hardware(lib: &Library) -> String {
    let mut out = String::from(HEADER);

    out.push_str("## Controllers\n\n");
    out.push_str("| Id | Name | Kind | CPU | Calibration tables | In the simulator | Flash method |\n");
    out.push_str("|---|---|---|---|---|---|---|\n");
    for c in published(lib, "controllers", lib.controllers()) {
        let tables = match &c.calibration {
            None => "—".to_string(),
            Some(m) if m.tables.is_empty() => "none: identifies images only".into(),
            Some(m) => m.tables.len().to_string(),
        };
        let mut sim = Vec::new();
        if c.sim.is_some() {
            sim.push("runs its firmware".to_string());
        }
        if let Some(b) = &c.behavior {
            sim.push(format!("behaviour model `{b}`"));
        }
        if let Some(g) = c.gear_coding() {
            sim.push(format!("gears 1–{}", g.forward_max));
        }
        let _ = writeln!(
            out,
            "| `{}` | {} | {} | {} | {tables} | {} | {} |",
            c.id,
            cell(&c.name),
            c.kind,
            or_dash(c.identity.cpu.as_deref()),
            if sim.is_empty() { "—".into() } else { sim.join(", ") },
            c.flash.as_ref().map_or("—".into(), |f| format!("`{}`", f.method)),
        );
    }

    out.push_str("\n## Engines\n\n| Id | Name | Idle | Redline | In the simulator |\n|---|---|---|---|---|\n");
    for e in published(lib, "engines", lib.engines()) {
        let _ = writeln!(
            out,
            "| `{}` | {} | {} rpm | {} rpm | {} |",
            e.id,
            cell(&e.name),
            e.idle_rpm,
            e.redline_rpm,
            if e.sim.is_some() { "digital engine" } else { "torque curve only" }
        );
    }

    out.push_str("\n## Transmissions\n\n| Id | Name | Forward gears | Ratios | Own controller |\n|---|---|---|---|---|\n");
    for t in published(lib, "transmissions", lib.transmissions()) {
        let _ = writeln!(
            out,
            "| `{}` | {} | {} | {} {} | {} |",
            t.id,
            cell(&t.name),
            t.ratios.len(),
            t.ratios.iter().map(f64::to_string).collect::<Vec<_>>().join(", "),
            t.ratios_provenance.evidence,
            t.controller.as_deref().map_or("none: shifted by the engine controller".into(), |c| format!("`{c}`")),
        );
    }

    out.push_str("\n## Vehicles\n\n| Id | Name | Engine | Engine controller | Transmission |\n|---|---|---|---|---|\n");
    for v in published(lib, "vehicles", lib.vehicles()) {
        let _ = writeln!(out, "| `{}` | {} | `{}` | `{}` | `{}` |", v.id, cell(&v.name), v.engine, v.ecm, v.transmission);
    }

    out.push_str("\n## Message sets\n\n| Id | Name | Bit rate | Messages |\n|---|---|---|---|\n");
    for s in published(lib, "messages", lib.message_sets()) {
        let _ = writeln!(out, "| `{}` | {} | {} kbit/s | {} |", s.id, cell(&s.name), s.bitrate / 1000, s.messages.len());
    }

    out.push_str("\n## Patches\n\n| Id | Name | For controller | Edits | Evidence |\n|---|---|---|---|---|\n");
    for p in published(lib, "patches", lib.patches()) {
        let _ = writeln!(out, "| `{}` | {} | `{}` | {} | {} |", p.id, cell(&p.name), p.controller, p.edits.len(), p.provenance.evidence);
    }
    out
}

fn quantities(qs: &[patina_core::Quantity]) -> String {
    qs.iter()
        .map(|q| {
            let unit = q.canonical().symbol;
            if unit.is_empty() { format!("`{}`", q.name()) } else { format!("`{}` ({unit})", q.name()) }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn standard_tables(lib: &Library) -> String {
    let mut out = String::from(HEADER);
    let mut by_category: std::collections::BTreeMap<&str, Vec<_>> = Default::default();
    for t in lib.tables().values() {
        by_category.entry(t.category.as_str()).or_default().push(t);
    }
    for (category, tables) in by_category {
        let _ = writeln!(out, "## {category}\n");
        out.push_str("| Id | Name | Values | Columns | Rows |\n|---|---|---|---|---|\n");
        for t in tables {
            let _ = writeln!(
                out,
                "| `{}` | {} | {} | {} | {} |",
                t.id,
                cell(&t.name),
                quantities(&t.values),
                quantities(&t.x),
                t.y.as_deref().map_or("— (one-dimensional)".into(), quantities),
            );
        }
        out.push('\n');
    }
    out
}

#[test]
fn generated_reference_pages_are_current() {
    let dir = repo().join("site/src/reference/generated");
    let bless = std::env::var_os("PATINA_BLESS").is_some();
    let mut stale = Vec::new();
    for (name, text) in pages() {
        let path = dir.join(name);
        if bless {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&path, &text).unwrap();
            continue;
        }
        // Git may check text files out with CRLF line endings.
        let on_disk = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
        if on_disk != text {
            stale.push(name);
        }
    }
    assert!(stale.is_empty(), "generated reference pages out of date: {stale:?}; run `PATINA_BLESS=1 cargo test -p patina-cli docs`");
}
