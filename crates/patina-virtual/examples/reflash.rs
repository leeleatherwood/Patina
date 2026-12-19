//! Reprogram the virtual car's ECM the way Patina would a real one: over its diagnostic CAN
//! wire, through the ECM's own boot loader, with the core's flash engine.
//!
//! `cargo run --release -p patina-virtual --example reflash -- STOCK.bin [IMAGE.bin | PATCH-ID] [--backup FILE] [--paced] [--steps]`
//!
//! The ECM boots STOCK with the key on and the engine stopped. Patina reads its image (the
//! backup, kept in FILE), checks IMAGE (default: the stock image with the D-N5 8-gear patch
//! applied), writes it, reads it back and compares. By default the ECM runs in lockstep with
//! Patina (`Lockstep`: emulated time passes only while Patina waits); `--paced` runs it as
//! the virtual car does, in real time on its own thread (about half an hour). `--steps` runs
//! the method's steps alone, the stock file standing in for the backup, and looks inside the
//! ECM afterwards: for debugging, not a flash Patina would do.

use std::time::{Duration, Instant};

use patina_defs::Library;
use patina_flash::method::{self, Progress, Target};
use patina_transport::{CanChannel, CanConfig};
use patina_virtual::{Lockstep, SimChannel};

fn probe(sim: &mut patina_re::sh::sh7058::board::Sim) -> String {
    let ops = sim.flash.borrow().ops.len();
    let chip = sim.chip.borrow();
    let m = &sim.machine;
    format!(
        "pc {:#x} vbr {:#x}; flash calls {ops}; 0x8000 {:02x} 0x8080 {:02x}; WTCSR {:02x} RSTCSR {:02x}",
        m.pc,
        m.vbr,
        m.peek(0x8000, 1).unwrap_or(0),
        m.peek(0x8080, 1).unwrap_or(0),
        chip.io.get(0xffff_ec10, 1),
        chip.io.get(0xffff_ec13, 1)
    )
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let stock = std::fs::read(&args[0]).expect("stock image");
    let label = std::path::Path::new(&args[0]).file_stem().map_or_else(|| "ECM".into(), |s| s.to_string_lossy().into_owned());
    let lib = Library::load_default().expect("definitions");
    let image = match args.get(1).filter(|a| !a.starts_with("--")) {
        Some(a) if std::path::Path::new(a).exists() => std::fs::read(a).expect("image"),
        other => {
            let id = other.map_or("nissan-9gc4b-8gear", |s| s.as_str());
            let patch = lib.patch(id).expect("patch");
            patina_cal::Registry::default().apply_patch(patch, &stock).expect("patch applies").image
        }
    };
    let backup_path = args.iter().position(|a| a == "--backup").and_then(|k| args.get(k + 1)).cloned().unwrap_or_else(|| "backup.bin".into());

    let controller = lib.controllers().values().find(|c| c.flash.as_ref().is_some_and(|f| f.fits(&stock))).expect("a controller whose [flash] fits the image");
    let flash = controller.flash.as_ref().unwrap();
    let methods = patina_vendor::flash_methods(&[&patina_nissan::Nissan]);
    let m = methods.get(&flash.method).expect("method");

    let sha = patina_cal::sha256_hex(&image);
    println!("image SHA-256 {sha}");
    let problems = method::image_problems(flash, &image);
    if !problems.is_empty() {
        println!("refused: {problems:?}");
        return;
    }

    let t0 = Instant::now();
    let mut last = Instant::now();
    let mut progress = |p: Progress| {
        if matches!(p, Progress::Step(_)) || last.elapsed() > Duration::from_secs(5) {
            last = Instant::now();
            println!("{:>6.1} s  {p:?}", t0.elapsed().as_secs_f64());
        }
    };

    if args.iter().any(|a| a == "--paced") {
        let mut ch = SimChannel::key_on(stock.clone(), label, CanConfig::normal(500_000));
        std::thread::sleep(Duration::from_secs(3));
        run_flash(&mut ch, m, flash, &stock, &image, &sha, &backup_path, &mut progress, t0);
        return;
    }
    let mut ch = Lockstep::start(stock.clone(), label, CanConfig::normal(500_000)).expect("lockstep");
    ch.idle(3000.0).expect("boot");
    if !args.iter().any(|a| a == "--steps") {
        run_flash(&mut ch, m, flash, &stock, &image, &sha, &backup_path, &mut progress, t0);
        println!("after: {}", ch.inspect(probe));
        return;
    }
    let t = Target { flash, backup: Some(&stock) };
    let r = (|| -> Result<(), String> {
        m.check(&t, &stock, &image)?;
        m.unlock(&mut ch, &t, &stock)?;
        progress(Progress::Step("unlocked".into()));
        m.erase(&mut ch, &t)?;
        progress(Progress::Step("erased".into()));
        let (lo, hi) = flash.writes;
        let mut a = lo;
        while a < hi {
            m.write(&mut ch, &t, a, &image[a as usize..a as usize + 128]).map_err(|e| format!("{a:#x}: {e}"))?;
            a += 128;
            progress(Progress::Writing { done: a - lo, total: hi - lo });
        }
        m.verify(&mut ch, &t)?;
        progress(Progress::Step("verified".into()));
        m.finish(&mut ch, &t, &stock)?;
        progress(Progress::Step("finished".into()));
        for _ in 0..6 {
            println!("  {}", ch.inspect(probe));
            ch.idle(500.0).map_err(|e| e.to_string())?;
        }
        let back = m.read(&mut ch, &t, 0x7000, 0x200, &mut |_| {})?;
        println!("0x7000.. after: {:02x?}", &back[..0x30]);
        println!("0x7100.. after: {:02x?}", &back[0x100..0x130]);
        let back = m.read(&mut ch, &t, 0xe3890, 0x40, &mut |_| {})?;
        println!("0xE3890 after: {:02x?}\n      image: {:02x?}", &back[..0x20], &image[0xe3890..0xe38b0]);
        Ok(())
    })();
    println!("{:>6.1} s  steps: {r:?}\n  {}", t0.elapsed().as_secs_f64(), ch.inspect(probe));
}

#[allow(clippy::too_many_arguments)]
fn run_flash(
    ch: &mut dyn CanChannel,
    m: &dyn method::Method,
    flash: &patina_defs::FlashDef,
    stock: &[u8],
    image: &[u8],
    sha: &str,
    backup_path: &str,
    progress: &mut dyn FnMut(Progress),
    t0: Instant,
) {
    let mut keep = |b: &[u8]| -> Result<String, String> {
        std::fs::write(backup_path, b).map_err(|e| e.to_string())?;
        Ok(format!("{backup_path} ({} bytes, same as the stock file: {})", b.len(), b == stock))
    };
    match method::flash_controller(m, flash, ch, image, sha, &mut keep, progress) {
        Ok(f) => {
            let after = format!("{backup_path}.after.bin");
            let _ = std::fs::write(&after, &f.after);
            println!("read back kept in {after}");
            println!(
                "{:>6.1} s  flashed {} bytes; backup {}; read back {} ({} bytes differ from the image, all in the loader's own spans)",
                t0.elapsed().as_secs_f64(),
                f.written,
                f.backup_sha256,
                f.after_sha256,
                f.kept_differences
            )
        }
        Err(e) => println!("{:>6.1} s  FAILED: {e}", t0.elapsed().as_secs_f64()),
    }
}
