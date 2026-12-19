//! Patina's desktop app, as a library: [`run`] with the program's vendor crates (the
//! `patina-gui` binary passes the ones that ship with Patina).
//!
//! It hosts the engine in its own process: the session (journal included) and, unless told
//! not to, the MCP server, so an AI client such as Claude Code can work on the same draft.

mod app;
mod gauge;
mod grid;
mod model;
use patina_engine::project;
mod surface;
mod theme;

use std::process::ExitCode;

use patina_engine::{DEFAULT_PORT, Options, http::HttpServer};
use patina_session::ClientKind;
use patina_vendor::Vendor;

const HELP: &str = "\
patina-gui - Patina's desktop app

USAGE:
    patina-gui [OPTIONS]

OPTIONS:
    --project <DIR>     work in this project, and open it if it is a tune project (default:
                        $PATINA_PROJECT, else the project the current folder is in); the
                        session journal, backups and saved state are kept in its .patina/
    --demo              open projects/demo/demo-calibration.json (invented values)
    --tables <FILE>     open calibration tables (JSON array); repeatable
    --journal <FILE>    session journal (default session.jsonl in the project's .patina/;
                        resumed if present)
    --no-journal        keep the session in memory only
    --port <N>          MCP server port for AI clients (default 7878)
    --no-mcp            no MCP server
";

/// Run the desktop app with `vendors`: what the definitions can select (behaviours, flash
/// methods, enhanced diagnostics).
pub fn run(vendors: &'static [&'static dyn Vendor]) -> ExitCode {
    patina_vendor::install(vendors);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut opts = Options::default();
    let mut port = DEFAULT_PORT;
    let mut mcp = true;
    let mut args = patina_engine::Args::new(&args);
    let mut help = false;
    let parsed = (|| {
        while let Some(a) = args.next() {
            if opts.take(a, &mut args)? {
                continue;
            }
            match a {
                "--port" => port = args.number(a)?,
                "--no-mcp" => mcp = false,
                "-h" | "--help" => help = true,
                other => return Err(format!("unknown option '{other}'")),
            }
        }
        Ok(())
    })();
    if let Err(e) = parsed {
        return usage(&e);
    }
    if help {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }

    // A tune project named on the command line is opened; its session journal is the one the
    // engine keeps in the project's .patina/ (`Project::session_journal`).
    let project_dir = opts.project.clone();
    let (engine, mut notes) = match opts.open(vendors) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let project = match &project_dir {
        Some(dir) => match project::OpenProject::open(dir, &engine) {
            Ok((p, loaded)) => {
                notes.push(format!("Opened {}: {} saved versions, {loaded} tables loaded", p.name(), p.versions.len()));
                Some(p)
            }
            Err(e) => {
                eprintln!("error: {}: {e}", dir.display());
                return ExitCode::FAILURE;
            }
        },
        None => None,
    };
    let mut mcp_error = None;
    let server = if mcp {
        // A window that opened this one may still be letting go of the port.
        let mut bound = HttpServer::bind(port);
        for _ in 0..10 {
            if bound.is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
            bound = HttpServer::bind(port);
        }
        match bound {
            Ok(s) => Some(s.spawn(engine.clone())),
            Err(e) => {
                mcp_error = Some(format!("MCP unavailable: {e}"));
                None
            }
        }
    } else {
        None
    };
    let me = match engine.session().connect(ClientKind::Gui, "Desktop") {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default().with_title("Patina").with_inner_size([1600.0, 900.0]).with_min_inner_size([1280.0, 720.0]),
        ..Default::default()
    };
    // A project opened from this window opens in a new one, serving MCP as this one was told.
    let mcp_args = if !mcp {
        vec!["--no-mcp".to_string()]
    } else if port != DEFAULT_PORT {
        vec!["--port".to_string(), port.to_string()]
    } else {
        Vec::new()
    };
    let setup = app::Setup { engine, me, mcp: server, mcp_error, notes, project, mcp_args };
    match eframe::run_native("Patina", options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, setup))))) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn usage(msg: &str) -> ExitCode {
    eprintln!("error: {msg}\n\n{HELP}");
    ExitCode::from(2)
}
