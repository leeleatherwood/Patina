//! `patina flash`: read or write a controller over a bus, with the backup and confirmation the core asks for.

use patina_engine::Args;
use std::{fs, process::ExitCode};

use patina_vendor::Vendor;

use crate::{fail, library, registry, usage_error};

pub(crate) fn cmd_flash(args: &[String], vendors: &[&dyn Vendor]) -> ExitCode {
    use patina_flash::method;
    let methods = patina_vendor::flash_methods(vendors);
    let lib = match library() {
        Ok(l) => l,
        Err(c) => return c,
    };
    let (mut verb, mut uri, mut out, mut file, mut confirm, mut backup, mut controller) = (None, None, None, None, None, None, None);
    let (mut address, mut size, mut module, mut params) = (None, 16, None, toml::Table::new());
    let mut args = Args::new(args);
    let parsed = (|| {
        while let Some(a) = args.next() {
            match a {
                "--out" => out = Some(args.value(a)?),
                "--file" => file = Some(args.value(a)?),
                "--confirm" => confirm = Some(args.value(a)?),
                "--backup" => backup = Some(args.value(a)?),
                "--controller" => controller = Some(args.value(a)?),
                "--address" => address = Some(number(args.value(a)?)?),
                "--module" => {
                    let id = args.value(a)?;
                    module = Some(patina_obd::Module::parse(id).ok_or_else(|| format!("'{id}' is not a module id (e.g. 7E9)"))?);
                }
                "--param" => {
                    let set = args.value(a)?;
                    params.extend(toml::from_str::<toml::Table>(set).map_err(|_| format!("'{set}' is not a setting: KEY=VALUE, the value as in TOML"))?);
                }
                "--size" => size = number(args.value(a)?)?,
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
    if verb == "probe" {
        let Some(module) = module else { return usage_error("probe: name the module, --module <ID> (e.g. 7E9)") };
        let _ = (candidates, address, size, params, out, &methods);
        return probe_sessions(ch, module);
    }
    if verb == "unlock-probe" {
        let Some(module) = module else { return usage_error("unlock-probe: name the module, --module <ID> (e.g. 71F)") };
        let _ = (&candidates, address, size, &params, out, &methods, backup, file);
        return unlock_probe(ch, module, confirm == Some("one-key"));
    }
    if verb == "memory" {
        let ([c], Some(address), Some(_)) = (candidates.as_slice(), address, controller) else {
            return usage_error("memory: name the controller to read as and the address: --controller <ID> --address <A>");
        };
        let Some((c, f, m)) = method::flashable(&methods, [*c]).into_iter().next() else {
            return fail(format!("{}'s flash method is not in this program", c.id));
        };
        let aimed = module.map(|to| m.aimed_at(f, to.request_id(), to.response_id())).transpose();
        let aimed = match aimed.and_then(|a| method::with_params(m, a.as_ref().unwrap_or(f), &params)) {
            Ok(a) => a,
            Err(e) => return fail(e),
        };
        if let Some(to) = module {
            println!("Asking module {to}.");
        }
        return read_memory(ch, (c, &aimed, m), address, size, out);
    }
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
    let mut progress = printer();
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
        other => usage_error(&format!("flash {other}: read, memory, probe, unlock-probe, write or recover")),
    };
    let _ = ch.close();
    code
}

/// Map a module's diagnostic sessions: for every session byte 0x00-0xFF, enter it (service 10)
/// and record how it and a memory read (service 23) answer. Switches sessions, which lapse on
/// their own; reads no memory. A positive memory read is reported but its bytes are dropped.
fn probe_sessions(ch: Box<dyn patina_transport::CanChannel>, module: patina_obd::Module) -> ExitCode {
    use patina_obd::Error;
    let mut obd = patina_obd::Obd::new(ch);
    obd.set_target(Some(module));
    obd.set_timeout(std::time::Duration::from_millis(400));
    // The answer to service 10 / 23: entered / read, a negative code, or no answer.
    let word = |r: &Result<Vec<u8>, Error>| match r {
        Ok(_) => "ok".to_string(),
        Err(Error::Negative { code, .. }) => format!("{code:02X}"),
        Err(Error::Timeout) => "-".to_string(),
        Err(e) => format!("{e}"),
    };
    let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(" ");
    // A positive 27 answer carries the seed: the sub-function byte echoed, then the seed bytes.
    let seed = |r: &Result<Vec<u8>, Error>| match r {
        Ok(v) if v.len() > 1 => format!("seed {} bytes: {}", v.len() - 1, hex(&v[1..])),
        Ok(v) => format!("accepted: {}", hex(v)),
        Err(Error::Negative { code, .. }) => format!("{code:02X}"),
        Err(Error::Timeout) => "-".to_string(),
        Err(e) => format!("{e}"),
    };
    println!("Mapping module {module}: service 10 (enter session), then 23 (read) and 27 (request a security seed) per session.");
    println!("  codes: ok/seed = accepted; 11 service-not-supported; 12 sub-function/format; 7F not-in-this-session; 33 security; - no answer");
    println!("  27 requests a seed only; it never sends a key, reads no memory and changes nothing.");
    let mut entered = Vec::new();
    let mut seeds: Vec<(u8, u8, Vec<u8>)> = Vec::new();
    for s in 0u8..=0xff {
        let ten = obd.request(0x10, &[s]);
        // Only a session the module actually entered says anything.
        if ten.is_err() {
            continue;
        }
        let read = obd.request(0x23, &[0, 0, 0, 0, 0, 4]);
        entered.push((s, word(&read)));
        // Request a security seed two ways: UDS (27 01) and the Nissan loader style (27 81).
        // Seed only, never a key.
        let seed01 = obd.request(0x27, &[0x01]);
        let seed81 = obd.request(0x27, &[0x81]);
        for (sub, r) in [(0x01u8, &seed01), (0x81u8, &seed81)] {
            if let Some(v) = r.as_ref().ok().filter(|v| v.len() > 1) {
                seeds.push((s, sub, v[1..].to_vec()));
            }
        }
        println!("  session {s:02X}: entered; read 23 -> {}; 27 01 -> {}; 27 81 -> {}", word(&read), seed(&seed01), seed(&seed81));
    }
    let _ = obd.close();
    if entered.is_empty() {
        println!("No session was entered: the module may not use service 10, or not answer {module}.");
        return ExitCode::SUCCESS;
    }
    if let Some((s, _)) = entered.iter().find(|(_, r)| r == "ok") {
        println!("Service 23 reads in session {s:02X}: use --param \"read_sessions = [0x{s:02x}]\".");
    } else {
        println!("No session let service 23 read. The dump path is an upload (35) or boot loader, gated by security access (27).");
    }
    if let Some((s, sub, v)) = seeds.first() {
        println!("Security access (27 {sub:02X}) returns a {}-byte seed in session {s:02X}: find its key algorithm off-vehicle; do not send a key blind.", v.len());
    } else {
        println!("No session returned a security seed to 27 01 / 27 81: security access is not offered where service 10 reached.");
    }
    ExitCode::SUCCESS
}

/// Read-only one-shot unlock probe. Enters the loader session (service 10) and requests a
/// security seed (27 81) — both read-only. Only with `--confirm one-key` does it then send a
/// SINGLE security-access key (all zeros, 27 82) and stop, whatever answers: it never sends a
/// second key, and never writes, erases or programs anything.
///
/// A factory-erased key slot accepts any key (the loader is meant to be reflashed), so the one
/// key unlocks it; the probe then reads which READ services the unlocked loader offers — 23
/// (read memory), BD (fast dump), 34 80 (request download), BF 00 (RAM-jump check) — reading a
/// few bytes and writing nothing. A programmed slot returns 35 (invalidKey): the probe stops,
/// the module stays live, and a key cycle clears the volatile security lockout. Verified against
/// the real NCS loader firmware in the emulator (examples loader_sids, loader_key).
fn unlock_probe(ch: Box<dyn patina_transport::CanChannel>, module: patina_obd::Module, send_key: bool) -> ExitCode {
    use patina_obd::Error;
    let mut obd = patina_obd::Obd::new(ch);
    obd.set_target(Some(module));
    obd.set_timeout(std::time::Duration::from_millis(500));
    let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(" ");
    let show = |r: &Result<Vec<u8>, Error>| match r {
        Ok(v) => format!("{} (positive)", hex(v)),
        Err(Error::Negative { code, .. }) => format!("7F .. {code:02X}"),
        Err(Error::Timeout) => "- (no answer)".to_string(),
        Err(e) => format!("{e}"),
    };

    println!("Module {module}: one-shot unlock probe. Read-only; sends at most one key, then stops.");
    let s10 = obd.request(0x10, &[0x85]);
    println!("  10 85 (enter session) -> {}", show(&s10));
    if s10.is_err() {
        let _ = obd.close();
        return fail("the module did not enter session 85: its loader is not reachable here.");
    }
    let seed = obd.request(0x27, &[0x81]);
    println!("  27 81 (request seed)  -> {}", show(&seed));
    let Ok(sv) = &seed else {
        let _ = obd.close();
        return fail("no seed from 27 81: security access is not offered where service 10 reached.");
    };
    if !send_key {
        println!("\nSeed in hand ({} bytes). No key was sent: this run is read-only.", sv.len().saturating_sub(1));
        println!("To send ONE key (all zeros) and probe the unlocked loader, repeat the command with:  --confirm one-key");
        println!("A factory-erased key slot accepts any key; a programmed slot returns 35 (invalidKey), the probe stops, and a key cycle clears the lockout.");
        let _ = obd.close();
        return ExitCode::SUCCESS;
    }
    // EXACTLY ONE key. Never a second, whatever happens below.
    println!("\nSending ONE key: 27 82 00 00 00 00");
    let key = obd.request(0x27, &[0x82, 0, 0, 0, 0]);
    println!("  27 82 00 00 00 00     -> {}", show(&key));
    match &key {
        Ok(_) => {
            println!("\nUNLOCKED: a factory-erased key slot accepted the key. Probing the loader's READ services (reads only, no writes):");
            for (name, sid, data) in [
                ("23 readMemoryByAddress", 0x23u8, vec![0x00u8, 0x00, 0x00, 0x00, 0x00, 0x04]),
                ("BD fast-dump", 0xBD, vec![0x01, 0x00, 0x01, 0x00, 0x00]),
                ("34 80 requestDownload", 0x34, vec![0x80]),
                ("BF 00 RAMjumpCheck", 0xBF, vec![0x00]),
            ] {
                println!("    {name:26} -> {}", show(&obd.request(sid, &data)));
            }
            println!("\nIf 23 answered positive, the ROM reads directly:  patina flash memory <URI> --controller <ID> --module {module} --address 0 --size <N>");
        }
        Err(Error::Negative { code: 0x35, .. }) => {
            println!("\nKey slot is PROGRAMMED (35 invalidKey). Stopping: no second key is sent.");
            println!("Cycle the ignition to clear the security lockout. The CAN unlock needs the real key, which cannot be computed without the ROM. The module is unharmed.");
        }
        _ => {
            println!("\nThe key did not unlock the loader. Stopping: no second key is sent. Cycle the ignition if security access is now refused.");
        }
    }
    let _ = obd.close();
    ExitCode::SUCCESS
}

/// A number, decimal or 0x hex.
fn number(s: &str) -> Result<u64, String> {
    patina_engine::args::Addr::Text(s.to_string()).get().map_err(|_| format!("'{s}' is not a number"))
}

/// Prints a run's progress: every step, and the counts every few seconds.
fn printer() -> impl FnMut(patina_flash::method::Progress) {
    use patina_flash::method::Progress;
    let t0 = std::time::Instant::now();
    let mut last = std::time::Instant::now();
    move |p: Progress| {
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
    }
}

/// Look at `size` bytes of the controller on `ch`, read as `c` is, or read them into the file
/// `out`; refused with the engine running.
fn read_memory(
    ch: Box<dyn patina_transport::CanChannel>,
    (c, f, m): (&patina_defs::ControllerDef, &patina_defs::FlashDef, &dyn patina_flash::method::Method),
    address: u64,
    size: u64,
    out: Option<&str>,
) -> ExitCode {
    let mut obd = patina_obd::Obd::new(ch);
    let code = match obd.engine_rpm() {
        Some(n) if n > 0.0 => fail(format!("nothing read: the engine is running ({n:.0} rpm); stop it, key on")),
        rpm => {
            println!("Engine speed: {}", rpm.map_or("not reported".into(), |n| format!("{n:.0} rpm")));
            println!("Reading as {}, method {}; the controller on the channel is not identified.", c.id, f.method);
            let read = match obd.can_channel() {
                Some(ch) if out.is_some() => {
                    let r = read_into(ch, (f, m), address, size, std::path::Path::new(out.unwrap_or_default()));
                    let _ = obd.close();
                    return r.map_or_else(fail, |()| ExitCode::SUCCESS);
                }
                Some(ch) => patina_flash::method::read_memory(m, f, ch, address, size),
                None => Err("flash methods talk CAN".into()),
            };
            match read {
                Ok(bytes) => {
                    for (i, row) in bytes.chunks(16).enumerate() {
                        let text: String = row.iter().map(|&b| if (0x20..0x7f).contains(&b) { b as char } else { '.' }).collect();
                        println!("{:08X}  {:<47}  {text}", address + 16 * i as u64, patina_core::hex::spaced(row));
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e),
            }
        }
    };
    let _ = obd.close();
    code
}

/// The most a read into a file takes: what Patina's image tools open.
const READ_INTO_MAX: u64 = 16 << 20;

/// Read `size` bytes into the new file `out`. What has been read is kept in `out`.part, and a
/// read that stopped goes on from there when run again.
fn read_into(
    ch: &mut dyn patina_transport::CanChannel,
    (f, m): (&patina_defs::FlashDef, &dyn patina_flash::method::Method),
    address: u64,
    size: u64,
    out: &std::path::Path,
) -> Result<(), String> {
    use std::io::Write;
    if size == 0 || size > READ_INTO_MAX {
        return Err(format!("{size} bytes: from 1 to {READ_INTO_MAX} into a file"));
    }
    if out.exists() {
        return Err(format!("nothing read: {} already exists", out.display()));
    }
    let mut part = out.as_os_str().to_owned();
    part.push(".part");
    let part = std::path::PathBuf::from(part);
    let at = |e: std::io::Error| format!("{}: {e}", part.display());
    let have = if part.exists() { fs::read(&part).map_err(at)? } else { Vec::new() };
    if !have.is_empty() {
        println!("Going on from {}: {} of {size} bytes.", part.display(), have.len());
    }
    let mut file = fs::OpenOptions::new().create(true).append(true).open(&part).map_err(at)?;
    let mut keep = |b: &[u8]| file.write_all(b).and_then(|()| file.flush()).map_err(at);
    patina_flash::method::read_range(m, f, ch, address, size, &have, &mut keep, &mut printer())
        .map_err(|e| format!("{e}\nRun the same command again to go on from {}.", part.display()))?;
    drop(file);
    let bytes = fs::read(&part).map_err(at)?;
    fs::rename(&part, out).map_err(at)?;
    println!(
        "Read {} bytes from {address:#x} into {} (SHA-256 {}). Its software and sums are not checked.",
        bytes.len(),
        out.display(),
        patina_cal::sha256_hex(&bytes)
    );
    Ok(())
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
