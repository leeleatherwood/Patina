//! `patina defs`: validate and list the definitions.

use std::process::ExitCode;

use patina_vendor::Vendor;

use crate::library;

pub(crate) fn cmd_defs(vendors: &[&dyn Vendor]) -> ExitCode {
    let lib = match library() {
        Ok(l) => l,
        Err(code) => return code,
    };
    let found = crate::defs_check::check(&lib, vendors);
    for w in &found.warnings {
        eprintln!("warning: {w}");
    }
    if !found.problems.is_empty() {
        eprintln!("error: {} problem(s) in {}:", found.problems.len(), lib.root().display());
        for p in &found.problems {
            eprintln!("  - {p}");
        }
        return ExitCode::FAILURE;
    }
    println!("Definitions in {} — all valid", lib.root().display());
    if let Some(p) = lib.project() {
        println!("With project {}: {} of its own, marked *", p.display(), lib.from_project().len());
    }
    let counts: Vec<String> = lib.counts().iter().map(|(k, n)| format!("{n} {k}")).collect();
    println!("{}", counts.join(", "));
    println!();
    // A definition from the project is marked '*'.
    let mark = |folder: &str, id: &str| if lib.in_project(folder, id) { "* " } else { "  " };
    println!("Message sets");
    for s in lib.message_sets().values() {
        println!("{}{:<30} {} messages @ {} bit/s  {}", mark("messages", &s.id), s.id, s.messages.len(), s.bitrate, s.name);
    }
    println!("Controllers");
    for c in lib.controllers().values() {
        let behavior = match c.behavior.as_deref() {
            Some(b) => format!("sim: {b}"),
            None => "no sim behavior".into(),
        };
        let gears = c.gear_coding().map(|g| format!(", understands gears 1-{}", g.forward_max)).unwrap_or_default();
        println!("{}{:<30} {:<4} {behavior}{gears}", mark("controllers", &c.id), c.id, c.kind);
        println!("  {:<30} {}", "", c.name);
    }
    println!("Engines");
    for e in lib.engines().values() {
        let peak = e.torque_curve.iter().map(|(_, t)| *t).fold(0.0, f64::max);
        println!("{}{:<30} peak {peak:.0} N*m, redline {:.0}  {}", mark("engines", &e.id), e.id, e.redline_rpm, e.name);
    }
    println!("Transmissions");
    for t in lib.transmissions().values() {
        println!(
            "{}{:<30} {} gears, 1st {:.2} / top {:.2} {}  {}",
            mark("transmissions", &t.id),
            t.id,
            t.gears(),
            t.ratios[0],
            t.ratios[t.ratios.len() - 1],
            t.ratios_provenance.evidence,
            t.name
        );
    }
    println!("Vehicles");
    for v in lib.vehicles().values() {
        println!("{}{:<30} {} + {} + {}", mark("vehicles", &v.id), v.id, v.engine, v.ecm, v.transmission);
    }
    ExitCode::SUCCESS
}
