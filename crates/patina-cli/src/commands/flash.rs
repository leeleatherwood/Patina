//! `patina flash`: read or write a controller over a bus, with the backup and confirmation the core asks for.

use patina_engine::Args;
use std::{fs, process::ExitCode};

use patina_vendor::Vendor;

use crate::{fail, library, registry, usage_error};

pub(crate) fn cmd_flash(args: &[String], vendors: &[&dyn Vendor]) -> ExitCode {
    use patina_flash::method::{self, Progress};
    let methods = patina_vendor::flash_methods(vendors);
    let lib = match library() {
        Ok(l) => l,
        Err(c) => return c,
    };
    let (mut verb, mut uri, mut out, mut file, mut confirm, mut backup, mut controller) = (None, None, None, None, None, None, None);
    let mut args = Args::new(args);
    let parsed = (|| {
        while let Some(a) = args.next() {
            match a {
                "--out" => out = Some(args.value(a)?),
                "--file" => file = Some(args.value(a)?),
                "--confirm" => confirm = Some(args.value(a)?),
                "--backup" => backup = Some(args.value(a)?),
                "--controller" => controller = Some(args.value(a)?),
                v if verb.is_none() && !v.starts_with("--") => verb = Some(v),
                u if uri.is_none() && !u.starts_with("--") => uri = Some(u),
                other => return Err(format!("unexpected '{other}'")),
            }
        }
        Ok(())
    })();
    if let Err(e) = parsed {
        return usage_error(&e);
    }
    let Some(verb) = verb else {
        println!("Flash methods: {}", methods.ids().collect::<Vec<_>>().join(", "));
        for c in lib.controllers().values().filter(|c| c.flash.is_some()) {
            let f = c.flash.as_ref().unwrap();
            println!("  {:<36} {} [{}], writes {:#x}..{:#x}", c.id, f.method, f.provenance.evidence, f.writes.0, f.writes.1);
        }
        return ExitCode::SUCCESS;
    };
    let Some(uri) = uri else { return usage_error("give the channel: e.g. tcp:127.0.0.1:35000?mode=normal or slcan:COM5?mode=normal") };
    let mut ch = match registry().open_can(uri) {
        Ok(ch) => ch,
        Err(e) => return fail(format!("could not open {uri}: {e}")),
    };
    // The controller: named, or the one whose software the controller on the channel holds.
    let candidates: Vec<&patina_defs::ControllerDef> = match controller {
        Some(id) => match lib.controller(id) {
            Some(c) if c.flash.is_some() => vec![c],
            Some(_) => return fail(format!("{id} has no [flash] section: no method is known for it")),
            None => return usage_error(&format!("no controller '{id}'")),
        },
        None => lib.controllers().values().filter(|c| c.flash.is_some()).collect(),
    };
    // A controller left in its loader does not answer with its software: it must be named.
    let found = if verb == "recover" {
        let [c] = candidates.as_slice() else {
            return usage_error("recover: name the controller, --controller <ID> (left in its loader it cannot say what it is)");
        };
        method::flashable(&methods, [*c]).into_iter().next()
    } else {
        method::identify(&methods, candidates, ch.as_mut())
    };
    let Some((c, f, m)) = found else { return fail("no controller with a known flash method answers on this channel with its software") };
    println!("{} ({}), method {} [{}]", c.name, c.id, f.method, f.provenance.evidence);
    let t0 = std::time::Instant::now();
    let mut last = std::time::Instant::now();
    let mut progress = |p: Progress| {
        let line = match &p {
            Progress::Step(s) => Some(s.clone()),
            Progress::Reading { done, total } | Progress::Writing { done, total } | Progress::Checking { done, total } => {
                (last.elapsed().as_secs() >= 5 || done == total).then(|| {
                    let what = match p {
                        Progress::Reading { .. } => "reading",
                        Progress::Writing { .. } => "writing",
                        _ => "reading back",
                    };
                    format!("{what} {done} of {total} bytes")
                })
            }
        };
        if let Some(l) = line {
            last = std::time::Instant::now();
            println!("{:>7.1} s  {l}", t0.elapsed().as_secs_f64());
        }
    };
    let code = match verb {
        "read" => {
            let Some(out) = out else { return usage_error("give where to keep the image: --out <FILE>") };
            match method::read_controller(m, f, ch.as_mut(), &mut progress) {
                Ok(img) => match patina_flash::write_file(std::path::Path::new(out), &img) {
                    Ok(()) => {
                        println!("Read {} bytes into {out} (SHA-256 {}); its software and sums check.", img.len(), patina_cal::sha256_hex(&img));
                        ExitCode::SUCCESS
                    }
                    Err(e) => fail(e),
                },
                Err(e) => fail(e),
            }
        }
        "write" => {
            let (Some(file), Some(backup)) = (file, backup) else {
                return usage_error("give the image and where to keep the backup: --file <IMAGE> --backup <FILE>");
            };
            let image = match fs::read(file) {
                Ok(b) => b,
                Err(e) => return fail(format!("{file}: {e}")),
            };
            let sha = match fits(file, &image, f) {
                Ok(sha) => sha,
                Err(code) => return code,
            };
            let Some(confirm) = confirm else {
                return ask_to_confirm(
                    file,
                    &sha,
                    &[format!("Writing it erases {:#x}..{:#x} of the controller and writes the image there.", f.writes.0, f.writes.1)],
                );
            };
            let mut keep = |b: &[u8]| -> Result<String, String> {
                patina_flash::write_file(std::path::Path::new(backup), b)?;
                Ok(format!("{backup} ({} bytes)", b.len()))
            };
            match method::flash_controller(m, f, ch.as_mut(), &image, confirm, &mut keep, &mut progress) {
                Ok(done) => {
                    println!(
                        "Wrote {} bytes; read back, the controller holds the image (SHA-256 {}), {} bytes in its loader's own records differ. Backup {} ({backup}).",
                        done.written, done.sha256, done.kept_differences, done.backup_sha256
                    );
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e),
            }
        }
        "recover" => {
            let (Some(file), Some(backup)) = (file, backup) else {
                return usage_error("give the image and the backup the stopped write kept: --file <IMAGE> --backup <FILE>");
            };
            let (image, kept) = match (fs::read(file), fs::read(backup)) {
                (Ok(i), Ok(b)) => (i, b),
                (Err(e), _) => return fail(format!("{file}: {e}")),
                (_, Err(e)) => return fail(format!("{backup}: {e}")),
            };
            let sha = match fits(file, &image, f) {
                Ok(sha) => sha,
                Err(code) => return code,
            };
            let Some(confirm) = confirm else {
                return ask_to_confirm(
                    file,
                    &sha,
                    &[
                        format!("{backup} (SHA-256 {}) stands for what the controller held; it is not read.", patina_cal::sha256_hex(&kept)),
                        format!("Recovering erases {:#x}..{:#x} of the controller again and writes the image there.", f.writes.0, f.writes.1),
                    ],
                );
            };
            match method::recover_controller(m, f, ch.as_mut(), &image, confirm, &kept, &mut progress) {
                Ok(done) => {
                    println!(
                        "Recovered: wrote {} bytes; read back, the controller holds the image (SHA-256 {}), {} bytes in its loader's own records differ, and outside them what the backup {} held.",
                        done.written, done.sha256, done.kept_differences, done.backup_sha256
                    );
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e),
            }
        }
        other => usage_error(&format!("flash {other}: read, write or recover")),
    };
    let _ = ch.close();
    code
}

/// The image's SHA-256, once it is known to fit the controller (its software and sums).
fn fits(file: &str, image: &[u8], f: &patina_defs::FlashDef) -> Result<String, ExitCode> {
    let problems = patina_flash::method::image_problems(f, image);
    if !problems.is_empty() {
        return Err(fail(format!("{file} cannot go to this controller: {}", problems.join("; "))));
    }
    Ok(patina_cal::sha256_hex(image))
}

/// Without `--confirm`: what going ahead would do, and the command that does it.
fn ask_to_confirm(file: &str, sha: &str, what: &[String]) -> ExitCode {
    println!("{file}: SHA-256 {sha}; its software and sums check.");
    for line in what {
        println!("{line}");
    }
    println!("To go ahead, run again with --confirm {sha}");
    ExitCode::from(2)
}
