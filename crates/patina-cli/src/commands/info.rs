//! `patina interfaces`, `permissions`, `ports`, `adapters`, `networks`: what this build offers.

use patina_transport::{AdapterStatus, Network, serial};
use std::process::ExitCode;

use crate::{interfaces, registry};

pub(crate) fn cmd_interfaces() -> ExitCode {
    let all = interfaces();
    for (medium, heading) in [(patina_flash::Medium::Hardware, "On the vehicle"), (patina_flash::Medium::Files, "Another tool's files")] {
        println!("{heading}:");
        for i in all.all().map(|i| i.info()).filter(|i| i.medium == medium) {
            let state = if i.not_yet.is_some() { "not yet" } else { "ready" };
            println!("  {:<10} {:<8} {}", i.id, state, i.name);
            println!("{:22}{}", "", i.about);
            if let Some(s) = &i.setting {
                println!("{:22}--setting: {} (e.g. {})", "", s.label.to_lowercase(), s.example);
            }
            if let Some(n) = &i.not_yet {
                println!("{:22}{n}", "");
            }
        }
        println!();
    }
    ExitCode::SUCCESS
}

/// Claude Code `settings.json` permissions: observe, analyze and draft tools allowed; tools
/// that connect to a vehicle, change its diagnostic session or change a controller set to ask.
/// Generated from the catalogue, so it never drifts.
pub(crate) fn cmd_permissions(args: &[String]) -> ExitCode {
    use patina_engine::tools::{Tier, all};
    let server = args.first().map_or("patina", String::as_str);
    let name = |t: &patina_engine::tools::Tool| format!("mcp__{server}__{}", t.name);
    let asks = |t: &&patina_engine::tools::Tool| matches!(t.tier, Tier::Vehicle | Tier::Write);
    let allow: Vec<String> = all().filter(|t| !asks(t)).map(name).collect();
    let ask: Vec<String> = all().filter(asks).map(name).collect();
    let profile = serde_json::json!({ "permissions": { "allow": allow, "ask": ask } });
    println!("{}", serde_json::to_string_pretty(&profile).unwrap_or_default());
    eprintln!(
        "Merge into .claude/settings.json (project) or ~/.claude/settings.json (user). \
         Assumes the MCP server is named '{server}' (pass another name as an argument)."
    );
    ExitCode::SUCCESS
}

pub(crate) fn cmd_ports() -> ExitCode {
    match serial::list_ports() {
        Ok(ports) if ports.is_empty() => {
            println!("No serial ports found. Is the adapter plugged in (and its driver installed)?");
            ExitCode::SUCCESS
        }
        Ok(ports) => {
            for p in ports {
                let usb = p.usb_id.map(|(v, d)| format!("USB {v:04X}:{d:04X}")).unwrap_or_else(|| "-".into());
                let desc = [p.manufacturer.as_deref(), p.product.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" ");
                println!("{:<14} {usb:<15} {desc}", p.name);
                if let Some(h) = p.hint {
                    println!("{:<14} -> {h}", "");
                }
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

pub(crate) fn cmd_adapters() -> ExitCode {
    for k in registry().kinds() {
        let status = match k.status {
            AdapterStatus::Available => "available",
            AdapterStatus::Planned => "planned",
        };
        let nets: Vec<&str> = k.networks.iter().map(|n| n.name()).collect();
        println!("{:<10} {status:<10} {}", k.scheme, k.name);
        println!("{:<21} networks: {}", "", nets.join(", "));
        println!("{:<21} example:  {}", "", k.example);
        println!("{:<21} {}", "", k.notes);
        println!();
    }
    ExitCode::SUCCESS
}

pub(crate) fn cmd_networks() -> ExitCode {
    let r = registry();
    for n in Network::ALL {
        let pins: Vec<String> = n.obd_pins().iter().map(u8::to_string).collect();
        let rate = format!("{:.1} kbit/s", f64::from(n.nominal_bitrate()) / 1000.0);
        let avail: Vec<&str> = r.kinds().iter().filter(|k| k.status == AdapterStatus::Available && k.networks.contains(&n)).map(|k| k.scheme).collect();
        println!("{:<10} pins {:<6} {rate:<13} {}", n.name(), pins.join("/"), n.typical_use());
        println!("{:<10} adapters available now: {}", "", if avail.is_empty() { "none yet".to_string() } else { avail.join(", ") });
    }
    ExitCode::SUCCESS
}
