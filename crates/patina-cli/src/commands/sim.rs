//! `patina sim`: a simulated drive from the definitions.

use patina_bus::candump_line;
use patina_core::{GearReport, GearState};
use patina_engine::Args;
use patina_sim::{SimSetup, Simulation, scenario};
use std::{fs, process::ExitCode};

use patina_vendor::Vendor;

use crate::{library, usage_error};

pub(crate) fn cmd_sim(args: &[String], vendors: &[&dyn Vendor]) -> ExitCode {
    let mut setup = SimSetup::default();
    let mut trace: Option<String> = None;
    let mut args = Args::new(args);
    let parsed = (|| {
        while let Some(a) = args.next() {
            match a {
                "--vehicle" => setup.vehicle = Some(args.value(a)?.into()),
                "--trans" => setup.transmission = Some(args.value(a)?.into()),
                "--true-gears" => setup.gear_report = Some(GearReport::True),
                "--virtual-cap" => setup.gear_report = Some(GearReport::Virtual { cap: args.number(a)? }),
                "--plausibility" => setup.ratio_plausibility = Some(true),
                "--trace" => trace = Some(args.value(a)?.into()),
                other => return Err(format!("unknown sim option '{other}'")),
            }
        }
        Ok(())
    })();
    if let Err(e) = parsed {
        return usage_error(&e);
    }
    let lib = match library() {
        Ok(l) => l,
        Err(code) => return code,
    };
    let mut sim = match Simulation::build(&lib, &patina_vendor::behaviors(vendors), &setup) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    if trace.is_some() {
        sim = sim.with_trace();
    }
    let s = scenario::launch_and_cruise(&mut sim);

    let g = |g: GearState| g.to_string();
    println!("Patina simulated drive");
    println!("{}", sim.description);
    println!();
    println!("   time   shift   on the bus   cut requested");
    for e in &s.shifts {
        let cut = if e.cut_requested > 0.0 { format!("{:.0}%", e.cut_requested * 100.0) } else { "-".into() };
        println!("{:>6.2}s   {}->{}     {:>3}->{:<3}      {cut}", e.start_ms as f64 / 1000.0, e.from, e.to, g(e.reported_from), g(e.reported_to));
    }
    println!();
    println!("Top speed:             {:.1} mph", s.top_speed_mph);
    println!("Highest gear:          {}", s.highest_gear);
    println!("Torque cuts applied:   {} of {} upshifts", s.ecm.cut_episodes, s.upshifts);
    println!("Invalid gear codes:    {}", s.ecm.invalid_gear_codes);
    println!("ECM thought reverse:   {:.1} s while moving", s.ecm.reverse_while_moving_ms as f64 / 1000.0);
    let seen: Vec<String> = s.ecm.gears_seen.iter().map(|x| x.to_string()).collect();
    println!("ECM gears seen:        {}", seen.join(" "));
    println!("ECM DTCs:              {}", list(&s.ecm_dtcs));
    println!("TCU faults:            {}{}", list(&s.tcu_faults), if s.tcu_limp { " (LIMP)" } else { "" });

    if let Some(path) = trace {
        let lines: Vec<String> = sim.bus.trace().iter().map(|e| candump_line(e, "vcan0")).collect();
        if let Err(e) = fs::write(&path, lines.join("\n") + "\n") {
            eprintln!("could not write {path}: {e}");
            return ExitCode::FAILURE;
        }
        println!("Trace:                 {} frames -> {path}", lines.len());
    }
    ExitCode::SUCCESS
}

fn list(items: &[String]) -> String {
    if items.is_empty() { "none".into() } else { items.join(", ") }
}
