//! `map_obd_pids` and `map_analog_inputs`: the tools over [`patina_virtual::pidmap`] and
//! [`patina_virtual::inputmap`], on the car the image runs in.

use patina_defs::Library;
use patina_obd::pid::Pid as PidDef;
use patina_transport::Network;
use patina_virtual::inputmap;
use patina_virtual::pidmap::{self, Pid, Variable};
use patina_virtual::{CarSpec, UnpacedCar, vehicle};
use serde_json::{Value, json};

use crate::args::{image_bytes, parse, round};

pub fn map_obd_pids(e: &crate::Engine, args: &Value) -> Result<Value, String> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        image: String,
        vehicle: Option<String>,
        pids: Option<Vec<u8>>,
        boot_ms: Option<f64>,
    }
    let a: A = parse(args)?;
    let bytes = image_bytes(&a.image)?;
    let lib = &e.library;
    let rig = patina_re::rig::for_image(lib, &bytes)?;
    let vehicle = vehicle_for(lib, a.vehicle.as_deref(), &rig.controller);
    let name = match &vehicle {
        Some(v) => Some(vehicle::build(lib, &e.behaviors, v, &rig)?.name),
        None => None,
    };
    let controller = rig.controller.clone();
    let boot_ms = a.boot_ms.unwrap_or(2000.0).clamp(0.0, 20_000.0);
    let make = || start_car(e, &bytes, vehicle.as_deref(), name.clone(), boot_ms);
    let m = pidmap::map(make, a.pids)?;
    let pids: Vec<Value> = m.pids.iter().map(pid_entry).collect();
    Ok(json!({
        "controller": controller,
        "vehicle": name,
        "network": if m.network == Network::J1850Vpw { "J1850 VPW" } else { "CAN" },
        "supported": m.supported.iter().map(|p| format!("{p:02X}")).collect::<Vec<_>>(),
        "restarts": m.restarts,
        "pids": pids,
        "note": NOTE,
    }))
}

pub fn map_analog_inputs(e: &crate::Engine, args: &Value) -> Result<Value, String> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        image: String,
        vehicle: Option<String>,
        channels: Option<Vec<usize>>,
        pids: Option<Vec<u8>>,
        boot_ms: Option<f64>,
    }
    let a: A = parse(args)?;
    let bytes = image_bytes(&a.image)?;
    let lib = &e.library;
    let rig = patina_re::rig::for_image(lib, &bytes)?;
    let vehicle = vehicle_for(lib, a.vehicle.as_deref(), &rig.controller);
    let name = match &vehicle {
        Some(v) => Some(vehicle::build(lib, &e.behaviors, v, &rig)?.name),
        None => None,
    };
    // What the definition wires to each input, to set beside what the controller reads there.
    let sensors: Vec<(usize, Option<u32>, String)> =
        rig.engine.as_ref().map(|s| s.sensors.iter().filter(|x| x.frequency.is_none()).map(|x| (x.channel, x.position, x.quantity.clone())).collect()).unwrap_or_default();
    let wired = |ch: usize, pos: Option<u32>| -> Vec<&str> {
        sensors.iter().filter(|(c, p, _)| *c == ch && (pos.is_none() || *p == pos)).map(|(_, _, q)| q.as_str()).collect()
    };
    let label = |ch: usize, pos: Option<u32>| match pos {
        Some(p) => format!("AN{ch} at position {p}"),
        None => format!("AN{ch}"),
    };
    let controller = rig.controller.clone();
    let boot_ms = a.boot_ms.unwrap_or(2000.0).clamp(0.0, 20_000.0);
    let make = || start_car(e, &bytes, vehicle.as_deref(), name.clone(), boot_ms);
    let m = inputmap::map(make, a.channels, a.pids)?;
    let inputs: Vec<Value> = m
        .inputs
        .iter()
        .map(|i| {
            let pids: Vec<Value> = i
                .pids
                .iter()
                .map(|f| {
                    let def = patina_obd::pid::lookup(f.pid);
                    json!({
                        "pid": format!("{:02X}", f.pid),
                        "name": def.map(|d| d.name),
                        "unit": def.map(|d| d.unit),
                        "points": f.points.iter().map(|(v, d)| json!([v, def.map_or_else(|| json!(patina_core::hex::spaced(d)), |x| json!(round((x.decode)(d), 3)))])).collect::<Vec<_>>(),
                    })
                })
                .collect();
            json!({ "input": label(i.channel, i.position), "channel": i.channel, "position": i.position, "wired": wired(i.channel, i.position), "pids": pids })
        })
        .collect();
    let quiet: Vec<Value> = m.quiet.iter().map(|(c, p)| json!({ "input": label(*c, *p), "wired": wired(*c, *p) })).collect();
    Ok(json!({
        "controller": controller,
        "vehicle": name,
        "network": if m.network == Network::J1850Vpw { "J1850 VPW" } else { "CAN" },
        "multiplexer": { "channels": m.multiplexed.iter().map(|c| format!("AN{c}")).collect::<Vec<_>>(), "positions": m.positions },
        "asked": m.asked.iter().map(|p| format!("{p:02X}")).collect::<Vec<_>>(),
        "unsteady": m.unsteady.iter().map(|(p, s)| json!({ "pid": format!("{p:02X}"), "wanders": s })).collect::<Vec<_>>(),
        "inputs": inputs,
        "quiet": quiet,
        "looped": m.looped.iter().map(|c| format!("AN{c}")).collect::<Vec<_>>(),
        "restarts": m.restarts,
        "note": INPUTS_NOTE,
    }))
}

/// How the input map was learned, for the tool's answer.
const INPUTS_NOTE: &str = "Learned by asking the controller running on its rig (key on, engine stopped): each \
                           analog input set at 1 V and 4 V in place of whatever the definition wires \
                           there (on an input behind the board's multiplexer, every position at once, then each \
                           alone), held 0.5 s, and the mode 01 PIDs whose answers differ are what the \
                           controller reads on it; each is then read at 0.25–4.75 V: points are [volts, \
                           value by the PID's standard formula]. wired: the quantities the controller's \
                           definition puts on that input ([[sim.wiring.sensors]]). A reading no PID \
                           reports (a switch, a reference, a sensor read only while the engine runs) shows \
                           as quiet; a monitor a setting trips can move other PIDs. each input is set on a \
                           fresh controller, so a fault one input sets does not colour the next. unsteady: \
                           PIDs whose answers wander with nothing set, by how much (their first two bytes); \
                           such a PID follows an input only when the input moves it four times as far.";

/// How the map was learned, for the tool's answer.
const NOTE: &str = "Learned by asking the controller running on its rig (key on, engine stopped): per \
                    PID, the RAM read while it answers by code that does not run without a request \
                    (less what that code writes), held in groups at three values to find what moves the \
                    answer, then each variable held at seven values (across its range, or a quarter, a \
                    sixteenth … of it until the answer follows a line) and the answer, decoded by the \
                    standard formula (the unit given), fitted: value = per_count × raw + offset. A \
                    variable the answer depends on only through a flag, or a PID whose answer changes \
                    by itself, is not mapped. Samples are [raw held, answer bytes, decoded].";

/// The vehicle to run the controller in: the one asked for ("none": none), else the only one
/// the library has for the controller.
fn vehicle_for(lib: &Library, asked: Option<&str>, controller: &str) -> Option<String> {
    match asked {
        Some("none") => None,
        Some(v) => Some(v.to_string()),
        None => match vehicle::vehicles_for(lib, controller).as_slice() {
            [(id, _)] => Some(id.clone()),
            _ => None,
        },
    }
}

/// A fresh car: the image on its rig, in `vehicle` if any, warm, booted for `boot_ms`.
fn start_car(e: &crate::Engine, bytes: &[u8], vehicle: Option<&str>, name: Option<String>, boot_ms: f64) -> Result<UnpacedCar, String> {
    let lib = &e.library;
    let rig = patina_re::rig::for_image(lib, bytes)?;
    let buses = match vehicle {
        Some(v) => vehicle::build(lib, &e.behaviors, v, &rig)?.buses,
        None => Vec::new(),
    };
    let controls = patina_re::plant::engine::Controls::warm();
    let mut b = UnpacedCar::start(CarSpec { image: bytes.to_vec(), rig, state_dir: None, auto_start: false, controls, vehicle: name, buses });
    b.run_for(boot_ms);
    Ok(b)
}

/// A variable as `address/size`.
fn var_text(v: &pidmap::Var) -> String {
    format!("{:#x}/{}", v.addr, v.size)
}

/// One PID's entry: its name and unit, its answer and value, and what it was mapped to.
fn pid_entry(p: &Pid) -> Value {
    let def = patina_obd::pid::lookup(p.pid);
    let mut entry = json!({
        "pid": format!("{:02X}", p.pid),
        "name": def.map(|d| d.name),
        "unit": def.map(|d| d.unit),
        "supported": p.supported,
    });
    if let Some(a) = &p.answer {
        entry["answer"] = json!(patina_core::hex::spaced(a));
        if let Some(d) = def {
            entry["value"] = json!(round((d.decode)(a), 3));
        }
    }
    if let Some(n) = &p.note {
        entry["note"] = json!(n);
    }
    if let Some(c) = &p.candidates {
        entry["candidates"] = json!(c.iter().map(var_text).collect::<Vec<_>>());
        entry["silencing"] = json!(p.silencing.iter().map(var_text).collect::<Vec<_>>());
        entry["variables"] = json!(p.variables.iter().map(|v| variable_entry(v, def)).collect::<Vec<_>>());
    }
    entry
}

/// One variable a PID answers from: its fit (or "flag" when none) and its samples, each
/// decoded by the PID's formula (`def`), or read big-endian when the PID is not a standard one.
fn variable_entry(v: &Variable, def: Option<&PidDef>) -> Value {
    let n = def.map_or(2, |d| usize::from(d.bytes)).max(1);
    let phys = |d: &[u8]| def.map_or(d.iter().take(n).fold(0u64, |acc, b| acc << 8 | u64::from(*b)) as f64, |x| (x.decode)(d));
    json!({
        "address": format!("{:#x}", v.var.addr),
        "size": v.var.size,
        "kind": if v.fit.is_some() { "value" } else { "flag" },
        "per_count": v.fit.map(|f| round(f.0, 6)),
        "offset": v.fit.map(|f| round(f.1, 4)),
        "counts_per_unit": v.fit.and_then(|f| (f.0 != 0.0).then(|| round(1.0 / f.0, 4))),
        "worst": v.fit.map(|f| round(f.2, 4)),
        "samples": v.samples.iter().map(|(x, d)| json!([format!("{x:#x}"), patina_core::hex::spaced(d), round(phys(d), 3)])).collect::<Vec<_>>(),
    })
}
