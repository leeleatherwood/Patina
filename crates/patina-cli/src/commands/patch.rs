//! `patina patch`: apply a patch definition to an image.

use patina_engine::Args;
use std::{fs, process::ExitCode};

use crate::{fail, library, usage_error};

/// `patch ID --file IMAGE --out FILE`: a patched copy of an image file. Writes a file only;
/// flashing it is another step, and none exists yet.
pub(crate) fn cmd_patch(args: &[String]) -> ExitCode {
    let (mut id, mut file, mut out) = (None, None, None);
    let mut args = Args::new(args);
    let parsed = (|| {
        while let Some(a) = args.next() {
            match a {
                "--file" => file = Some(args.value(a)?),
                "--out" => out = Some(args.value(a)?),
                i if id.is_none() && !i.starts_with("--") => id = Some(i),
                other => return Err(format!("unexpected '{other}'")),
            }
        }
        Ok(())
    })();
    if let Err(e) = parsed {
        return usage_error(&e);
    }
    let lib = match library() {
        Ok(l) => l,
        Err(c) => return c,
    };
    let Some(id) = id else {
        let ids: Vec<String> = lib.patches().values().map(|p| format!("  {:<28} {}", p.id, p.name)).collect();
        println!("Patches:\n{}", if ids.is_empty() { "  none".into() } else { ids.join("\n") });
        return ExitCode::SUCCESS;
    };
    let Some(patch) = lib.patch(id) else {
        return usage_error(&format!("no patch '{id}' (patina patch lists them)"));
    };
    let (Some(file), Some(out)) = (file, out) else {
        return usage_error("give the stock image and where to write: --file <IMAGE> --out <FILE>");
    };
    let stock = match fs::read(file) {
        Ok(b) => b,
        Err(e) => return fail(format!("{file}: {e}")),
    };
    let done = match patina_cal::Registry::new().apply_patch(patch, &stock) {
        Ok(d) => d,
        Err(e) => return fail(e),
    };
    if let Err(e) = fs::write(out, &done.image) {
        return fail(format!("{out}: {e}"));
    }
    let sites: std::collections::BTreeSet<&str> = patch.edits.iter().map(|e| e.site.as_str()).collect();
    println!(
        "{}: {} edits at {} sites ({}), {} bytes differ from stock.",
        patch.name,
        done.edits,
        sites.len(),
        sites.into_iter().collect::<Vec<_>>().join(" "),
        done.bytes_changed
    );
    for (at, before, after) in &done.checksums {
        println!("  checksum at {at:#07x}: {before:#x} -> {after:#x}");
    }
    println!("Wrote {out} (SHA-256 {}). Nothing was flashed.", done.sha256);
    ExitCode::SUCCESS
}
