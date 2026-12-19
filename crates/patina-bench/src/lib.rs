//! patina-bench: the virtual car, as a library: [`run`] with the program's vendor crates (the
//! `patina-bench` binary passes the ones that ship with Patina).
//!
//! A controller image boots on its board with its engine (both from the definitions, found by
//! the image's signature) and runs in real time. The window is the driver's seat and the
//! simulator's inside view; the car's only link to the outside is its diagnostic wire, a CAN
//! channel picked by URI — by default an SLCAN adapter served on a local socket that Patina
//! connects to with `tcp:127.0.0.1:35000?mode=normal`, as it would to a CANable on a truck.
//! With a vehicle definition (`--vehicle`, or the one that runs the image's controller) the
//! vehicle's other controllers share the ECM's bus — a behaviour TCU with the drivetrain behind
//! it, replayed body modules — and the wire sees them all.

mod app;
mod mcp;
mod wire;

use std::{
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Arc,
    time::{Duration, Instant},
};

use patina_core::GearReport;
use patina_defs::Library;
use patina_re::{plant::engine::Controls, rig};
use patina_vendor::Vendor;
use patina_virtual::{Car, CarSpec, vehicle};

const HELP: &str = "\
patina-bench - the virtual car: a controller image on its board and engine, in real time

USAGE:
    patina-bench [IMAGE] [OPTIONS]

    Without IMAGE a file dialog asks for one.

OPTIONS:
    --wire <URI>        the car's diagnostic wire (default, for a controller on CAN,
                        tcp:127.0.0.1:35000?serve&mode=normal; on J1850 VPW,
                        vpw:127.0.0.1:35000?serve&mode=normal); e.g. slcan:COM5?mode=normal
                        to put the ECM on a real bus
    --rig <CONTROLLER>  run on this controller's rig (when no definition identifies the image)
    --project <DIR>     the project to work in (default: $PATINA_PROJECT, else the project
                        the current folder is in): saved state and captures go in its
                        .patina/, or with no project in a folder of your own
    --state <DIR>       where the ECM keeps its EEPROM and RAM between runs
                        (default ecus/<image file name> in that .patina/); 'none' keeps nothing
    --vehicle <ID>      the vehicle around the ECM: its other controllers on the ECM's bus
                        (default: the one vehicle definition that runs this image's controller);
                        'none' runs the ECM alone
    --gear-report <R>   how the vehicle's transmissions report gears: 'true', or 'virtual:N'
                        (capped at N); default: true when the ECM's definition understands the
                        transmission's gears, else virtual (e.g. 'true' for an ECM reflashed to
                        take more gears than its definition says)
    --start             crank the engine at power-up until it runs
    --headless <SECS>   no window: run SECS seconds, printing what the car does
    --mcp <PORT>        serve the bench's own MCP endpoint on 127.0.0.1:PORT (the driver's
                        seat, the inside view, the flight recorder, saving the car's state,
                        the technician checks); off by default
    --check[=NAMES]     no window: run the technician checks on the image as fast as the
                        emulator goes, scanning it in process, and print them (NAMES: a
                        comma-separated subset of start, idle, free_rev, stall, pull,
                        diagnostics, no_pending_codes); the state is 'none' unless --state
";

/// What the command line asked for.
pub struct Args {
    pub image: Option<PathBuf>,
    /// `--project`; `None` finds it (`patina_defs::place`).
    pub project: Option<PathBuf>,
    /// The state folder of the project worked in, resolved after the arguments.
    pub state_root: PathBuf,
    /// None: the default for the controller's network.
    pub wire: Option<String>,
    pub rig: Option<String>,
    pub state: Option<String>,
    pub vehicle: Option<String>,
    /// Every transmission's gear report, instead of the vehicle's default.
    pub gear_report: Option<GearReport>,
    pub start: bool,
    pub headless: Option<f64>,
    pub mcp: Option<u16>,
    /// Run the checks (these, or all when empty) and exit.
    pub check: Option<Vec<String>>,
}

impl Args {
    /// The options [`load`] takes from the command line.
    fn load_options<'a>(&'a self, vendors: &'a [&'a dyn Vendor]) -> LoadOptions<'a> {
        LoadOptions {
            vendors,
            state_root: &self.state_root,
            rig: self.rig.as_deref(),
            state: self.state.as_deref(),
            vehicle: self.vehicle.as_deref(),
            gear_report: self.gear_report,
        }
    }
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args {
        image: None,
        project: None,
        state_root: PathBuf::new(),
        wire: None,
        rig: None,
        state: None,
        vehicle: None,
        gear_report: None,
        start: false,
        headless: None,
        mcp: None,
        check: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(x) = it.next() {
        match x.as_str() {
            "--project" => a.project = Some(it.next().ok_or("--project needs a folder")?.into()),
            "--wire" => a.wire = Some(it.next().ok_or("--wire needs a URI")?),
            "--rig" => a.rig = Some(it.next().ok_or("--rig needs a controller")?),
            "--state" => a.state = Some(it.next().ok_or("--state needs a folder (or none)")?),
            "--vehicle" => a.vehicle = Some(it.next().ok_or("--vehicle needs a vehicle id (or none)")?),
            "--gear-report" => a.gear_report = Some(parse_gear_report(&it.next().ok_or("--gear-report needs 'true' or 'virtual:N'")?)?),
            "--start" => a.start = true,
            "--headless" => a.headless = Some(it.next().and_then(|s| s.parse().ok()).ok_or("--headless needs seconds")?),
            "--mcp" => a.mcp = Some(it.next().and_then(|s| s.parse().ok()).ok_or("--mcp needs a port")?),
            "--check" => a.check = Some(Vec::new()),
            c if c.starts_with("--check=") => {
                a.check = Some(c["--check=".len()..].split(',').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect())
            }
            "-h" | "--help" => return Err(String::new()),
            o if o.starts_with('-') => return Err(format!("unknown option '{o}'")),
            o => a.image = Some(o.into()),
        }
    }
    if let Some(p) = &a.project {
        patina_defs::place::choose(p)?;
    }
    a.state_root = patina_defs::place::active_state_dir(None)?;
    Ok(a)
}

/// `true` or `virtual:N`.
fn parse_gear_report(s: &str) -> Result<GearReport, String> {
    match s {
        "true" => Ok(GearReport::True),
        _ => s
            .strip_prefix("virtual:")
            .and_then(|n| n.parse().ok())
            .map(|cap| GearReport::Virtual { cap })
            .ok_or_else(|| format!("--gear-report '{s}': 'true' or 'virtual:N'")),
    }
}

/// A car ready to start: the image, its rig, where its state lives.
pub struct Loaded {
    pub path: PathBuf,
    pub spec: CarSpec,
}

/// How [`load`] builds the car around an image.
#[derive(Clone, Copy)]
pub struct LoadOptions<'a> {
    /// The vendor crates whose behaviours the vehicle's other controllers run.
    pub vendors: &'a [&'a dyn Vendor],
    /// The state folder of the project worked in.
    pub state_root: &'a Path,
    /// The controller whose rig to use; `None`: the one the image's signature finds.
    pub rig: Option<&'a str>,
    /// Where the car keeps its state ("none": nowhere); `None`: `ecus/<image>` in `state_root`.
    pub state: Option<&'a str>,
    /// The vehicle around the controller ("none": the ECM alone); `None`: the one vehicle
    /// definition that runs the rig's controller.
    pub vehicle: Option<&'a str>,
    /// How the vehicle's transmissions report gears; `None`: as the vehicle says.
    pub gear_report: Option<GearReport>,
}

/// Load the image at `path`, find its rig, and build the vehicle around it, as `o` says.
pub fn load(lib: &Library, path: &Path, o: &LoadOptions) -> Result<Loaded, String> {
    let LoadOptions { vendors, state_root, rig: rig_name, state, vehicle, gear_report } = *o;
    let image = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let rig = match rig_name {
        Some(r) => {
            // The software too, when the image is one of the controller's.
            let sw = rig::identify(lib, &image).into_iter().find(|f| lib.controller(r).is_some_and(|c| c.id == f.controller)).map(|f| f.software);
            rig::Rig::load(lib, r, sw.as_deref())?
        }
        None => rig::for_image(lib, &image)?,
    };
    let state_dir = match state {
        Some("none") => None,
        Some(d) => Some(PathBuf::from(d)),
        None => Some(rig::state_dir(state_root, path)),
    };
    let vehicle = match vehicle {
        Some("none") => None,
        Some(v) => Some(v.to_string()),
        None => match vehicle::vehicles_for(lib, &rig.controller).as_slice() {
            [(id, _)] => Some(id.clone()),
            _ => None,
        },
    };
    // The vendor crates' behaviours, for the vehicle's behaviour models.
    let behaviors = patina_vendor::behaviors(vendors);
    let (vehicle, buses) = match vehicle {
        Some(v) => {
            let b = vehicle::build_with(lib, &behaviors, &v, &rig, gear_report)?;
            (Some(b.name), b.buses)
        }
        None => (None, Vec::new()),
    };
    Ok(Loaded { path: path.to_path_buf(), spec: CarSpec { image, rig, state_dir, auto_start: false, controls: Controls::warm(), vehicle, buses } })
}

/// Run the virtual car with `vendors`: the behaviours its vehicle's other controllers run.
pub fn run(vendors: &'static [&'static dyn Vendor]) -> ExitCode {
    patina_vendor::install(vendors);
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            if !e.is_empty() {
                eprintln!("error: {e}\n");
            }
            eprint!("{HELP}");
            return if e.is_empty() { ExitCode::SUCCESS } else { ExitCode::FAILURE };
        }
    };
    let lib = match Library::load_default() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("error: definitions: {e}");
            return ExitCode::FAILURE;
        }
    };
    if let Some(which) = &args.check {
        return check(&lib, vendors, &args, which);
    }
    let bench: mcp::Shared = std::sync::Arc::default();
    if let Some(port) = args.mcp {
        match mcp::serve(port, bench.clone()) {
            Ok(url) => eprintln!("bench MCP endpoint: {url}"),
            Err(e) => {
                eprintln!("error: {e}");
                return ExitCode::FAILURE;
            }
        }
    }
    match args.headless {
        Some(secs) => headless(&lib, vendors, &args, secs, &bench),
        None => app::run(lib, vendors, args, bench),
    }
}

/// Where captures go: `captures/` in the state folder.
pub fn captures_dir(state_root: &Path) -> PathBuf {
    state_root.join("captures")
}

/// Run the technician checks unpaced, in process, and print them.
fn check(lib: &Library, vendors: &[&dyn Vendor], args: &Args, which: &[String]) -> ExitCode {
    let Some(path) = &args.image else {
        eprintln!("error: --check needs an IMAGE");
        return ExitCode::FAILURE;
    };
    if let Some(bad) = which.iter().find(|w| !patina_virtual::check::CHECKS.contains(&w.as_str())) {
        eprintln!("error: unknown check '{bad}' (checks: {})", patina_virtual::check::CHECKS.join(", "));
        return ExitCode::FAILURE;
    }
    let state = args.state.as_deref().or(Some("none"));
    let loaded = match load(lib, path, &LoadOptions { state, ..args.load_options(vendors) }) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let limits = match patina_virtual::check::Limits::of(&loaded.spec.rig) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let car = Arc::new(Car::start_unpaced(loaded.spec));
    let mut obd = match car.network().family() {
        patina_transport::NetworkFamily::J1850 => patina_obd::Obd::j1850(Box::new(patina_virtual::channel::CarJ1850::new(car.clone()))),
        _ => patina_obd::Obd::new(Box::new(patina_virtual::channel::CarCan::new(car.clone()))),
    };
    obd.set_timeout(Duration::from_millis(1500));
    let report = patina_virtual::check::run(&car, &mut obd, which, &limits);
    print!("{}", report.text());
    car.stop();
    if report.failed > 0 { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

/// Run without a window, printing a line a second.
fn headless(lib: &Library, vendors: &[&dyn Vendor], args: &Args, secs: f64, bench: &mcp::Shared) -> ExitCode {
    let Some(path) = &args.image else {
        eprintln!("error: --headless needs an IMAGE");
        return ExitCode::FAILURE;
    };
    let mut loaded = match load(lib, path, &args.load_options(vendors)) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    loaded.spec.auto_start = args.start;
    let r = &loaded.spec.rig;
    println!(
        "{}: {} ({}), engine {}",
        path.display(),
        r.controller_name,
        r.software.as_deref().unwrap_or("no software data"),
        r.engine_id.as_deref().unwrap_or("none")
    );
    if let Some(v) = &loaded.spec.vehicle {
        let nodes: Vec<String> = loaded.spec.buses.iter().flat_map(|b| b.view().nodes.into_iter().map(|n| format!("{} ({})", n.name, n.kind))).collect();
        println!("vehicle: {v}; on its bus with the ECM: {}", nodes.join(", "));
    }
    let car = Arc::new(Car::start(loaded.spec));
    let uri = args.wire.clone().unwrap_or_else(|| wire::default_uri(car.network()).to_string());
    let mut wire = match wire::Wire::open(&uri, car.clone()) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("error: wire {uri}: {e}");
            return ExitCode::FAILURE;
        }
    };
    println!("wire: {}", wire.view().describe);
    if let Ok(mut b) = bench.lock() {
        *b = Some(mcp::OnBench { car: car.clone(), image: path.clone(), wire: uri.clone(), captures: captures_dir(&args.state_root) });
    }
    let t0 = Instant::now();
    while t0.elapsed().as_secs_f64() < secs {
        std::thread::sleep(Duration::from_secs(1));
        let s = car.snapshot();
        let w = wire.view();
        let client = w.server.as_ref().and_then(|s| s.client).map_or("-".into(), |c| c.to_string());
        println!(
            "{:6.1} s  {:?}  rpm {:6.0}  plate {:4.1} %  duty {:+.2}  speed {:.2}x  capacity {:.2}x  lag {:.0} ms  wire in {} out {} client {client}{}{}",
            s.ms / 1000.0,
            s.power,
            s.rpm,
            s.plate * 100.0,
            s.throttle_duty.unwrap_or(0.0),
            s.speed,
            s.capacity,
            s.lag_ms,
            w.frames_in,
            w.frames_out,
            w.error.map_or(String::new(), |e| format!("  ({e})")),
            if s.j1850_sent > 0 {
                format!("  J1850 out {} in {} last {}", s.j1850_sent, s.j1850_received, patina_core::hex::spaced(&s.j1850_last))
            } else {
                String::new()
            },
        );
    }
    wire.close();
    car.stop();
    let s = car.snapshot();
    for b in &s.buses {
        for n in &b.nodes {
            println!("  {} ({}): sent {} heard {} · {}", n.name, n.kind, n.sent, n.heard, n.status.join(" · "));
        }
    }
    for e in s.events {
        println!("  {e}");
    }
    ExitCode::SUCCESS
}
