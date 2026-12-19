//! `patina engine` and `patina mcp`.

use std::{
    io,
    process::{Child, Command, ExitCode, Stdio},
    sync::Arc,
    time::Duration,
};

use patina_engine::{Args, DEFAULT_PORT, Engine, Options, bridge, http::HttpServer};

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

/// For MCP clients that start a stdio server (Claude Desktop, Claude Code, command-configured
/// clients). Relays to the engine at the port, so the session is shared with the GUI and other
/// clients. With no engine there, it starts one (`patina engine`, this program, with the same
/// options) as a process of its own, and stops it when the client goes; with `--no-start` it
/// only relays. An engine stopped meanwhile — to run a new build, say — is reconnected to, or
/// started again, on the next request.
pub fn cmd_mcp(args: &[String], _vendors: &[&dyn Vendor]) -> ExitCode {
    let mut port = DEFAULT_PORT;
    let mut host = true;
    // The options the engine is started with: everything but the relay's own.
    let mut engine_args: Vec<String> = Vec::new();
    let mut opts = Options::default();
    let mut it = Args::new(args);
    let parsed = (|| {
        while let Some(a) = it.next() {
            let before = it.position();
            if opts.take(a, &mut it)? {
                engine_args.push(a.to_string());
                engine_args.extend(args[before..it.position()].iter().cloned());
                continue;
            }
            match a {
                "--port" => port = it.number(a)?,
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
    let mut child: Option<Child> = None;
    let mut start = || {
        if bridge::engine_alive(&addr) {
            return true;
        }
        if let Some(mut c) = child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        let exe = match std::env::current_exe() {
            Ok(e) => e,
            Err(e) => {
                eprintln!("patina mcp: cannot start the engine: {e}");
                return false;
            }
        };
        let spawned = Command::new(exe)
            .arg("engine")
            .args(["--port", &port.to_string()])
            .args(&engine_args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn();
        match spawned {
            Ok(c) => child = Some(c),
            Err(e) => {
                eprintln!("patina mcp: cannot start the engine: {e}");
                return false;
            }
        }
        // Opening the definitions and the journal takes a moment; an engine that cannot start
        // (its port or its journal taken) ends at once, its reason on stderr.
        for _ in 0..300 {
            if bridge::engine_alive(&addr) {
                eprintln!("patina mcp: started an engine at http://{addr}");
                return true;
            }
            if let Some(Ok(Some(status))) = child.as_mut().map(Child::try_wait) {
                eprintln!("patina mcp: the engine it started ended ({status})");
                child = None;
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        eprintln!("patina mcp: the engine started at {addr} did not answer");
        false
    };
    eprintln!("patina mcp: relaying to the engine at {addr}");
    let result = if host {
        bridge::run(&addr, Some(&mut start), io::stdin().lock(), io::stdout().lock())
    } else {
        bridge::run(&addr, None, io::stdin().lock(), io::stdout().lock())
    };
    if let Some(mut c) = child {
        let _ = c.kill();
        let _ = c.wait();
    }
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(e),
    }
}
