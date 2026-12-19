//! The scan tab's background poller: it follows one connection, reads through the engine one
//! request at a time, and publishes what it reads into the tab's shared state.

use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use patina_engine::{Engine, diag::CodeKind};
use patina_obd::Module;
use patina_session::ClientId;

use super::{CodeRow, HISTORY, Live, LogSink, Request, Row, Selected};

/// What a poller needs: the engine, who it acts as, the connection it follows, and what it
/// shares with the tab.
pub(super) struct Link {
    pub(super) engine: Arc<Engine>,
    pub(super) me: ClientId,
    pub(super) generation: u64,
    pub(super) live: Arc<Mutex<Live>>,
    pub(super) stop: Arc<AtomicBool>,
    pub(super) requests: Arc<Mutex<Vec<Request>>>,
    pub(super) module: Selected,
    pub(super) log: LogSink,
}

/// Read the freeze frame (captured once when a code set) and publish it.
fn read_freeze(engine: &Engine, m: Option<Module>, live: &Mutex<Live>) {
    if let Ok(ff) = engine.diagnostics().freeze_frame(m, 0) {
        let dtc = ff.dtc.map_or(String::new(), |d| d.code);
        let rows: Vec<(String, String)> =
            ff.readings.iter().filter(|r| r.value.is_finite()).map(|r| (r.name.to_string(), format!("{:.1} {}", r.value, r.unit))).collect();
        let mut l = live.lock().unwrap();
        l.freeze_dtc = dtc;
        l.freeze = rows;
    }
}

/// Read the I/M readiness monitors and publish them.
fn read_readiness(engine: &Engine, m: Option<Module>, live: &Mutex<Live>) {
    if let Ok(r) = engine.diagnostics().readiness(m) {
        live.lock().unwrap().readiness = r;
    }
}

/// Read all three DTC lists (stored, pending, permanent) and publish them.
fn read_dtcs(engine: &Engine, m: Option<Module>, live: &Mutex<Live>) {
    let Ok(lists) = engine.diagnostics().read_codes(m, &CodeKind::ALL) else { return };
    let mut rows = Vec::new();
    for l in lists {
        let kind = match l.kind {
            CodeKind::Stored => "Stored",
            CodeKind::Pending => "Pending",
            CodeKind::Permanent => "Permanent",
        };
        for d in l.codes.unwrap_or_default() {
            rows.push(CodeRow { kind, desc: engine.library.describe_dtc(&d.code), code: d.code });
        }
    }
    live.lock().unwrap().dtcs = rows;
}

/// Carry out what the person asked for, through the engine (which logs it).
fn serve(engine: &Engine, me: ClientId, m: Option<Module>, live: &Mutex<Live>, r: Request) {
    let d = engine.diagnostics();
    let note = match r {
        Request::Clear => {
            // A clear goes to one module, never broadcast: the one shown, else the first.
            let target = m.unwrap_or(d.status().first_module());
            match d.clear_codes(me, target, None) {
                Ok(rep) if rep.before.is_empty() => format!("{target}: no codes were set; freeze frame and monitors reset"),
                Ok(rep) => format!("{target}: cleared {}", rep.before.join(", ")),
                Err(e) => e,
            }
        }
        Request::OpenEnhanced => {
            // Like a clear, the session switch goes to one module: the one shown, else the first.
            let target = m.unwrap_or(d.status().first_module());
            match d.open_enhanced(me, target) {
                Ok(v) => format!("{v} session open on {target}"),
                Err(e) => e,
            }
        }
        Request::CloseEnhanced => match d.close_enhanced(me) {
            Ok(()) => "enhanced session closed".to_string(),
            Err(e) => e,
        },
    };
    let mut l = live.lock().unwrap();
    l.note = note;
    if matches!(r, Request::CloseEnhanced) {
        l.enhanced.clear();
    }
}

/// Read a module's identity and supported PIDs, its codes, freeze frame and monitors, and
/// publish them (rows reset). Returns the PIDs to stream.
fn setup(engine: &Engine, m: Option<Module>, live: &Mutex<Live>) -> Vec<u8> {
    let d = engine.diagnostics();
    let info = d
        .vehicle_info(m)
        .map(|vi| {
            let mut parts = Vec::new();
            if !vi.ecu_name.is_empty() {
                parts.push(vi.ecu_name.clone());
            }
            if !vi.cal_ids.is_empty() {
                parts.push(format!("CAL {}", vi.cal_ids.join(", ")));
            }
            if !vi.vin.is_empty() {
                parts.push(format!("VIN {}", vi.vin));
            }
            parts.join("  ·  ")
        })
        .unwrap_or_default();
    let pids = d.supported_pids(m).unwrap_or_default();
    {
        let mut l = live.lock().unwrap();
        l.info = info;
        l.dtcs.clear();
        l.freeze_dtc.clear();
        l.freeze.clear();
        l.readiness = patina_obd::Readiness::default();
        l.rows = pids
            .iter()
            .map(|&pid| {
                let def = patina_obd::lookup(pid);
                Row {
                    pid,
                    name: def.map_or_else(|| format!("PID {pid:02X}"), |d| d.name.to_string()),
                    unit: def.map_or(String::new(), |d| d.unit.to_string()),
                    value: f64::NAN,
                    history: VecDeque::new(),
                    known: def.is_some(),
                    raw: Vec::new(),
                }
            })
            .collect();
        let who = m.map_or_else(String::new, |m| format!(" from {m}"));
        if pids.is_empty() {
            l.status = format!("connected, but no supported PIDs{who}");
            l.error = true;
        } else {
            l.status = format!("streaming {} PIDs{who}", pids.len());
            l.error = false;
        }
    }
    read_dtcs(engine, m, live);
    read_freeze(engine, m, live);
    read_readiness(engine, m, live);
    pids
}

/// The background poller for one connection (generation): find the modules on the bus, then
/// stream the chosen module's PIDs, re-reading codes, monitors and enhanced data about once a
/// second, until stopped or the connection ends. Every read goes through the engine, one
/// request at a time.
pub(super) fn poll(link: Link) {
    let Link { engine, me, generation, live, stop, requests, module, log } = link;
    let d = engine.diagnostics();
    let current = || {
        let st = d.status();
        st.connected && st.generation == generation
    };

    // Give a freshly-started virtual vehicle a moment to crank and catch.
    thread::sleep(Duration::from_millis(500));

    // Which modules answer; read the first unless the person picks another.
    if let Ok(found) = d.list_modules() {
        let mut sel = module.lock().unwrap();
        if sel.is_none() {
            *sel = found.first().and_then(|i| i.module);
        }
    }
    let mut cur = *module.lock().unwrap();
    let mut pids = setup(&engine, cur, &live);
    let mut last_slow = Instant::now();

    while !stop.load(Ordering::Relaxed) && current() {
        let chosen = *module.lock().unwrap();
        if chosen != cur {
            cur = chosen;
            // The log's columns were the old module's PIDs: end it rather than mix them.
            if log.lock().unwrap().take().is_some() {
                live.lock().unwrap().note = "logging stopped: another module was chosen".into();
            }
            pids = setup(&engine, cur, &live);
        }
        let asked: Vec<Request> = std::mem::take(&mut *requests.lock().unwrap());
        for r in asked {
            serve(&engine, me, cur, &live, r);
            if matches!(r, Request::Clear) {
                read_dtcs(&engine, cur, &live);
                read_freeze(&engine, cur, &live);
                read_readiness(&engine, cur, &live);
            }
        }
        let st = d.status();
        // Codes, monitors (and the freeze frame until it names its code) about once a second;
        // enhanced data while its session is open.
        if last_slow.elapsed() >= Duration::from_secs(1) {
            if st.enhanced_open {
                if let Ok((_, _, rows)) = d.read_enhanced() {
                    live.lock().unwrap().enhanced = rows;
                }
            }
            if !st.standard_blocked(cur) {
                read_dtcs(&engine, cur, &live);
                read_readiness(&engine, cur, &live);
                if live.lock().unwrap().freeze_dtc.is_empty() {
                    read_freeze(&engine, cur, &live);
                }
            }
            last_slow = Instant::now();
        }
        // The standard stream pauses while a session that suppresses it is held on this module.
        if pids.is_empty() || st.standard_blocked(cur) {
            thread::sleep(Duration::from_millis(50));
            continue;
        }
        for &pid in &pids {
            if stop.load(Ordering::Relaxed) || *module.lock().unwrap() != cur {
                break;
            }
            if let Ok(r) = d.read_pid(cur, pid) {
                if r.value.is_finite() {
                    if let Some(log) = log.lock().unwrap().as_mut() {
                        log.record(pid, r.value);
                    }
                }
                let mut l = live.lock().unwrap();
                if let Some(row) = l.rows.iter_mut().find(|row| row.pid == pid) {
                    row.value = r.value;
                    row.raw = r.raw;
                    if r.value.is_finite() {
                        row.history.push_back(r.value as f32);
                        if row.history.len() > HISTORY {
                            row.history.pop_front();
                        }
                    }
                }
            }
        }
    }

    if !current() {
        let mut l = live.lock().unwrap();
        if !l.error {
            l.status = "disconnected".into();
        }
    }
}
