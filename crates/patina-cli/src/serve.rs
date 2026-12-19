//! `patina engine` and `patina mcp`.

use std::{io, process::ExitCode, sync::Arc};

use patina_engine::{Args, DEFAULT_PORT, Engine, Options, bridge, http::HttpServer, mcp};

use patina_vendor::Vendor;

use crate::{fail, usage_error};

/// Open the engine with this program's vendors, reporting the tables loaded on stderr.
fn open(opts: Options, vendors: &[&dyn Vendor]) -> Result<Arc<Engine>, String> {
    let (engine, report) = opts.open(vendors)?;
    for line in report {
        eprintln!("{line}");
    }
    Ok(engine)
}

pub fn cmd_engine(args: &[String], vendors: &[&dyn Vendor]) -> ExitCode {
    let mut port = DEFAULT_PORT;
    let mut opts = Options::default();
    let mut args = Args::new(args);
    let parsed = (|| {
        while let Some(a) = args.next() {
            if opts.take(a, &mut args)? {
                continue;
            }
            match a {
                "--port" => port = args.number(a)?,
                other => return Err(format!("unknown engine option '{other}'")),
            }
        }
        Ok(())
    })();
    if let Err(e) = parsed {
        return usage_error(&e);
    }

    let addr = format!("127.0.0.1:{port}");
    if bridge::engine_alive(&addr) {
        return fail(format!("a Patina engine is already running at http://{addr}"));
    }
    // Bind first: if the port is taken, no second engine touches the journal.
    let server = match HttpServer::bind(port) {
        Ok(s) => s,
        Err(e) => return fail(e),
    };
    let engine = match open(opts, vendors) {
        Ok(e) => e,
        Err(e) => return fail(e),
    };
    let url = server.mcp_url();
    let (tables, events) = {
        let s = engine.session();
        (s.state().tables.len(), s.state().last_seq)
    };
    eprintln!("Patina engine at http://{}", server.addr);
    eprintln!("  definitions: {}   tables in the draft: {tables}   session events: {events}", engine.library.root().display());
    eprintln!("  journal: {}", engine.journal.as_ref().map_or("off".into(), |j| j.display().to_string()));
    eprintln!("  state (backups, saved ECU state): {}", engine.state_dir().display());
    eprintln!();
    eprintln!("Connect an AI client:");
    eprintln!("  Claude Code:     claude mcp add --transport http patina {url}");
    eprintln!("  VS Code:         an \"http\" MCP server with url {url}");
    eprintln!("  stdio clients:   the command `patina mcp`");
    eprintln!("Ctrl-C to stop");
    server.run(engine);
    ExitCode::SUCCESS
}

/// For MCP clients that start a stdio server (Claude Desktop, command-configured clients).
/// If an engine is running, relay to it so the session is shared. If not, host the engine in
/// this process — its HTTP server included, so other clients can attach — for as
/// long as this client stays connected.
pub fn cmd_mcp(args: &[String], vendors: &[&dyn Vendor]) -> ExitCode {
    let mut port = DEFAULT_PORT;
    let mut host = true;
    let mut opts = Options::default();
    let mut args = Args::new(args);
    let parsed = (|| {
        while let Some(a) = args.next() {
            if opts.take(a, &mut args)? {
                continue;
            }
            match a {
                "--port" => port = args.number(a)?,
                "--no-start" => host = false,
                other => return Err(format!("unknown mcp option '{other}'")),
            }
        }
        Ok(())
    })();
    if let Err(e) = parsed {
        return usage_error(&e);
    }
    // stdout carries the protocol: everything for people goes to stderr.
    let addr = format!("127.0.0.1:{port}");
    let stdin = io::stdin();
    let stdout = io::stdout();
    let relay = |why: &str| {
        eprintln!("patina mcp: {why}; relaying to the engine at {addr}");
        match bridge::run(&addr, stdin.lock(), stdout.lock()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => fail(e),
        }
    };
    if bridge::engine_alive(&addr) {
        return relay("an engine is running");
    }
    if !host {
        return relay("--no-start");
    }
    let server = match HttpServer::bind(port) {
        Ok(s) => s,
        // Another client may have just started one.
        Err(_) if bridge::engine_alive(&addr) => return relay("an engine started meanwhile"),
        Err(e) => return fail(e),
    };
    let engine = match open(opts, vendors) {
        Ok(e) => e,
        Err(e) => return fail(e),
    };
    eprintln!("patina mcp: hosting the engine at http://{} (GUI at /) while this client is connected", server.addr);
    let _running = server.spawn(engine.clone());
    match mcp::serve_lines(&engine, stdin.lock(), stdout.lock()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(e),
    }
}
