//! Technician checks on a virtual car: the drive a mechanic would give a car after work on it,
//! and the scan a diagnostic tool would run. The same checks for any controller, engine and
//! transmission; what counts as healthy comes from data — the controller definition's
//! `[sim.checks]`, each limit with its evidence — and where there is none, a check reports what
//! it measured and fails only on what is wrong whatever the car (a stall, an unanswered
//! request, a throttle left on its spring, a pending trouble code).
//!
//! The car is driven through its driver's controls ([`Car::set_controls`], [`Car::drive`]) and
//! read the way a technician would: the inside view for what a gauge or a dyno shows, and an
//! [`Obd`] on its diagnostic connector — over its wire on the bench, or in process
//! ([`crate::channel`]). Time is the car's emulated time, so the checks run the same paced or
//! unpaced.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use patina_obd::{Obd, Readiness};
use patina_re::plant::engine::Controls;
use patina_sim::Range;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Car, Power, Snapshot, vehicle::Drive};

/// Every check, in the order they run.
pub const CHECKS: [&str; 7] = ["start", "idle", "free_rev", "stall", "pull", "diagnostics", "no_pending_codes"];

/// A limit from the controller definition's `[sim.checks]`.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Limit {
    pub value: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// M, O, I, D or W.
    pub evidence: String,
    #[serde(default)]
    pub source: String,
}

impl Limit {
    fn lo(&self) -> Option<f64> {
        self.min.or(self.value)
    }

    /// Whether `x` is within the limit, and the limit as text.
    fn judge(&self, x: f64, unit: &str) -> (bool, String) {
        let ok = self.lo().is_none_or(|lo| x >= lo) && self.max.is_none_or(|hi| x <= hi);
        let text = match (self.lo(), self.max) {
            (Some(lo), Some(hi)) => format!("{lo}–{hi} {unit}"),
            (Some(lo), None) => format!("at least {lo} {unit}"),
            (None, Some(hi)) => format!("at most {hi} {unit}"),
            (None, None) => "no bound given".into(),
        };
        (ok, text)
    }
}

/// The limits a controller definition gives, by name. Known names: `idle_rpm` (min / max),
/// `free_rev_min_rpm`, `stall_rpm` (min / max), `pull_min_kmh` (speed reached in the pull),
/// `pull_min_gear` (gear reached in the pull).
#[derive(Debug, Clone, Default)]
pub struct Limits {
    pub owner: String,
    pub limits: std::collections::BTreeMap<String, Limit>,
}

pub const LIMIT_NAMES: [&str; 5] = ["idle_rpm", "free_rev_min_rpm", "stall_rpm", "pull_min_kmh", "pull_min_gear"];

impl Limits {
    /// The rig's `[sim.checks]`.
    pub fn of(rig: &patina_re::rig::Rig) -> Result<Limits, String> {
        let mut limits = std::collections::BTreeMap::new();
        for (k, v) in &rig.checks {
            if !LIMIT_NAMES.contains(&k.as_str()) {
                return Err(format!("{}: [sim.checks]: unknown limit '{k}' (known: {})", rig.controller, LIMIT_NAMES.join(", ")));
            }
            let l: Limit = v.clone().try_into().map_err(|e| format!("{}: [sim.checks.{k}]: {e}", rig.controller))?;
            if l.evidence.parse::<patina_core::Evidence>().is_err() {
                return Err(format!("{}: [sim.checks.{k}]: evidence must be M, O, I, D or W", rig.controller));
            }
            limits.insert(k.clone(), l);
        }
        Ok(Limits { owner: rig.controller.clone(), limits })
    }

    fn get(&self, name: &str) -> Option<&Limit> {
        self.limits.get(name)
    }

    fn source(&self, name: &str) -> Option<String> {
        self.get(name).map(|l| {
            format!(
                "controller {} [sim.checks] {name} [{}]{}",
                self.owner,
                l.evidence,
                if l.source.is_empty() { String::new() } else { format!(": {}", l.source) }
            )
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Pass,
    Fail,
    /// Measured; no limit in the definitions to judge it against.
    Measured,
    /// Not run (what it needs is missing, or an earlier check failed).
    Skipped,
}

#[derive(Debug, Clone, Serialize)]
pub struct CheckResult {
    pub check: String,
    pub status: Status,
    pub summary: String,
    pub measured: Value,
    pub limit: Option<String>,
    pub limit_source: Option<String>,
}

impl CheckResult {
    fn new(check: &str, status: Status, summary: impl Into<String>, measured: Value) -> Self {
        CheckResult { check: check.into(), status, summary: summary.into(), measured, limit: None, limit_source: None }
    }

    /// Judge `x` against limit `name` when there is one (else it stays Measured).
    fn judge(mut self, limits: &Limits, name: &str, x: f64, unit: &str) -> Self {
        if let Some(l) = limits.get(name) {
            let (ok, text) = l.judge(x, unit);
            if self.status == Status::Measured {
                self.status = if ok { Status::Pass } else { Status::Fail };
            }
            self.limit = Some(text);
            self.limit_source = limits.source(name);
        }
        self
    }

    /// Fail with `bad` when there is something wrong whatever the limits.
    fn bad(mut self, bad: Option<String>) -> Self {
        if let Some(b) = bad {
            self.status = Status::Fail;
            self.summary = format!("{b}; {}", self.summary);
        }
        self
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub car: String,
    pub results: Vec<CheckResult>,
    pub passed: usize,
    pub failed: usize,
    pub measured: usize,
    pub skipped: usize,
    /// Emulated seconds the checks took.
    pub emulated_s: f64,
}

impl Report {
    /// One line per check, for a terminal.
    pub fn text(&self) -> String {
        let mut s = format!(
            "{}: {} passed, {} failed, {} measured, {} skipped ({:.0} s emulated)\n",
            self.car, self.passed, self.failed, self.measured, self.skipped, self.emulated_s
        );
        for r in &self.results {
            let tag = match r.status {
                Status::Pass => "PASS",
                Status::Fail => "FAIL",
                Status::Measured => "    ",
                Status::Skipped => "skip",
            };
            s += &format!("  {tag}  {:<17} {}", r.check, r.summary);
            if let Some(l) = &r.limit {
                s += &format!("  [limit {l}]");
            }
            s.push('\n');
        }
        s
    }
}

/// Run `which` checks (all when empty) on `car`, scanning with `obd`. The driver's controls
/// and drive are put back as they were at the end.
pub fn run(car: &Arc<Car>, obd: &mut Obd, which: &[String], limits: &Limits) -> Report {
    let want = |c: &str| which.is_empty() || which.iter().any(|w| w == c);
    let saved_controls = car.controls();
    let saved_drive = car.drive_state();
    let t0 = elapsed(car);
    let mut out = Vec::new();
    let mut d = Driver { car: car.clone() };
    d.prepare();

    // The engine running, warm, in park.
    let started = d.ensure_running();
    if want("start") {
        out.push(match &started {
            Ok(rpm) => CheckResult::new("start", Status::Pass, format!("running at {rpm:.0} rpm"), json!({ "rpm": rpm })),
            Err(e) => CheckResult::new("start", Status::Fail, e.clone(), json!({})),
        });
    }
    let running = started.is_ok();
    let skip = |c: &str| CheckResult::new(c, Status::Skipped, "the engine is not running", json!({}));

    let mut idle_mean = None;
    if want("idle") || want("free_rev") {
        if running {
            let r = d.idle(limits);
            idle_mean = r.measured.get("mean_rpm").and_then(Value::as_f64);
            if want("idle") {
                out.push(r);
            }
        } else if want("idle") {
            out.push(skip("idle"));
        }
    }
    if want("free_rev") {
        out.push(if running { d.free_rev(limits, idle_mean) } else { skip("free_rev") });
    }
    let has_transmission = transmission(&car.snapshot()).is_some();
    for (c, f) in [("stall", Driver::stall as fn(&mut Driver, &Limits) -> CheckResult), ("pull", Driver::pull)] {
        if want(c) {
            out.push(if !running {
                skip(c)
            } else if !has_transmission {
                CheckResult::new(c, Status::Skipped, "no transmission is simulated behind this engine", json!({}))
            } else {
                f(&mut d, limits)
            });
        }
    }
    d.settle(Range::Park, 3.0);

    let mut pending = None;
    if want("diagnostics") || want("no_pending_codes") {
        let (r, p) = diagnostics(obd, car.network());
        pending = p;
        if want("diagnostics") {
            out.push(r);
        }
    }
    if want("no_pending_codes") {
        out.push(match pending {
            Some(p) if p.is_empty() => CheckResult::new("no_pending_codes", Status::Pass, "no pending trouble codes", json!({ "pending": [] })),
            Some(p) => CheckResult::new("no_pending_codes", Status::Fail, format!("pending: {}", p.join(", ")), json!({ "pending": p })),
            None => CheckResult::new("no_pending_codes", Status::Fail, "pending codes could not be read", json!({})),
        });
    }

    car.set_controls(saved_controls);
    car.drive(saved_drive);
    let count = |s: Status| out.iter().filter(|r| r.status == s).count();
    Report {
        car: format!("{}{}", car.rig().controller_name, car.snapshot().vehicle.map_or(String::new(), |v| format!(" in {v}"))),
        passed: count(Status::Pass),
        failed: count(Status::Fail),
        measured: count(Status::Measured),
        skipped: count(Status::Skipped),
        emulated_s: elapsed(car) - t0,
        results: out,
    }
}

/// Emulated seconds, counting across boots (a boot restarts the snapshot's clock).
fn elapsed(car: &Car) -> f64 {
    car.snapshot().ms / 1000.0
}

/// The transmission's gear, road speed and limp state, from the inside view.
fn transmission(s: &Snapshot) -> Option<Trans> {
    if let Some(g) = &s.gearbox {
        return Some(Trans { gear: g.gear, speed_kmh: g.speed_kmh, limp: false });
    }
    s.buses.iter().flat_map(|b| &b.nodes).filter(|n| n.connected).find_map(|n| n.drivetrain).map(|d| Trans {
        gear: d.gear,
        speed_kmh: d.speed_kmh.unwrap_or(0.0),
        limp: d.limp,
    })
}

/// Drives the car through its controls, in emulated time.
struct Driver {
    car: Arc<Car>,
}

/// A transmission's view for the checks: gear, road speed, limp.
#[derive(Debug, Clone, Copy)]
struct Trans {
    gear: u8,
    speed_kmh: f64,
    limp: bool,
}

impl Driver {
    fn controls(&self, f: impl FnOnce(&mut Controls)) {
        let mut c = self.car.controls();
        f(&mut c);
        self.car.set_controls(c);
    }

    fn range(&self, range: Range, brake: f64) {
        self.car.drive(Drive { range, brake, ..self.car.drive_state() });
    }

    /// Run `secs` of emulated time, calling `each` with every new snapshot. Stops early if
    /// the car loses power or `each` says so.
    fn run_for(&self, secs: f64, mut each: impl FnMut(&Snapshot) -> bool) {
        // A car just started has not published its first boot yet.
        let wait = Instant::now() + Duration::from_secs(30);
        while self.car.snapshot().boots == 0 && Instant::now() < wait && !self.car.ended() {
            std::thread::sleep(Duration::from_millis(5));
        }
        let first = self.car.snapshot();
        let (boot, end) = (first.boots, first.ms + secs * 1000.0);
        // Guard: an emulator far slower than real time still ends.
        let wall_end = Instant::now() + Duration::from_secs_f64(secs * 20.0 + 30.0);
        let mut last = first.ms;
        loop {
            let s = self.car.snapshot();
            if s.boots != boot || !matches!(s.power, Power::On) || s.ms >= end || Instant::now() > wall_end || self.car.ended() {
                return;
            }
            if s.ms > last {
                last = s.ms;
                if !each(&s) {
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn settle(&mut self, range: Range, secs: f64) {
        self.controls(|c| c.pedal = 0.0);
        self.range(range, 1.0);
        self.run_for(secs, |_| true);
        self.range(range, 0.0);
    }

    /// Pedal up, no load, in park.
    fn prepare(&mut self) {
        self.controls(|c| {
            c.pedal = 0.0;
            c.load_nm = 0.0;
        });
        self.range(Range::Park, 0.0);
        if self.car.snapshot().power != Power::On {
            self.car.key(true);
            let end = Instant::now() + Duration::from_secs(30);
            while self.car.snapshot().power != Power::On && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }

    /// Crank and let it settle: its speed.
    fn crank(&mut self) -> f64 {
        if self.car.snapshot().rpm < 300.0 {
            self.car.start_engine();
            self.run_for(6.0, |_| true);
        }
        self.run_for(2.0, |_| true);
        self.car.snapshot().rpm
    }

    /// Key off for `secs` of emulated time (the after-run, or powered down), then on again.
    fn key_cycle(&mut self, secs: f64) {
        let t0 = self.car.snapshot().ms;
        self.car.key(false);
        let end = Instant::now() + Duration::from_secs_f64(secs * 20.0 + 30.0);
        loop {
            let s = self.car.snapshot();
            if s.power == Power::Off || s.ms >= t0 + secs * 1000.0 || Instant::now() > end || self.car.ended() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        self.car.key(true);
        let end = Instant::now() + Duration::from_secs(30);
        while self.car.snapshot().power != Power::On && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The engine running: started if it is not, with a key cycle if cranking alone does
    /// not start it (as a technician would). Its speed after settling.
    fn ensure_running(&mut self) -> Result<f64, String> {
        if self.car.snapshot().power != Power::On {
            return Err("the controller has no power (key on did not bring it up)".into());
        }
        let was_running = self.car.snapshot().rpm >= 300.0;
        let rpm = self.crank();
        if rpm >= 300.0 {
            return Ok(rpm);
        }
        let s = self.car.snapshot();
        let first = format!("{:.0} rpm after cranking (combustions {}, misfires {})", s.rpm, s.combustions, s.misfires);
        self.key_cycle(2.0);
        let rpm = self.crank();
        if rpm >= 300.0 {
            return Err(format!("did not {}start until the key was cycled ({first})", if was_running { "" } else { "re" }));
        }
        Err(format!("did not start, even after a key cycle ({first}; then {rpm:.0} rpm)"))
    }

    /// Idle in park: mean, spread, no stall.
    fn idle(&mut self, limits: &Limits) -> CheckResult {
        self.settle(Range::Park, 2.0);
        let mut v = Vec::new();
        let mut plate = 0.0;
        self.run_for(8.0, |s| {
            v.push(s.rpm);
            plate = s.plate;
            true
        });
        if v.is_empty() {
            return CheckResult::new("idle", Status::Fail, "no samples", json!({}));
        }
        let mean = v.iter().sum::<f64>() / v.len() as f64;
        let (lo, hi) = v.iter().fold((f64::MAX, f64::MIN), |(a, b), &x| (a.min(x), b.max(x)));
        let sd = (v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / v.len() as f64).sqrt();
        let bad = (lo < 200.0).then(|| format!("stalled (down to {lo:.0} rpm)"));
        CheckResult::new(
            "idle",
            Status::Measured,
            format!("{mean:.0} rpm (range {lo:.0}–{hi:.0}, σ {sd:.0}), plate {:.1} %", plate * 100.0),
            json!({ "mean_rpm": mean, "min_rpm": lo, "max_rpm": hi, "sigma_rpm": sd, "plate": plate }),
        )
        .judge(limits, "idle_rpm", mean, "rpm")
        .bad(bad)
    }

    /// Neutral, full pedal, then off: how high it revs, and that it comes back.
    fn free_rev(&mut self, limits: &Limits, idle: Option<f64>) -> CheckResult {
        self.range(Range::Neutral, 0.0);
        self.run_for(1.0, |_| true);
        self.controls(|c| c.pedal = 1.0);
        let (mut max, mut plate_max, mut duty) = (0.0f64, 0.0f64, None);
        self.run_for(6.0, |s| {
            max = max.max(s.rpm);
            plate_max = plate_max.max(s.plate);
            duty = s.throttle_duty;
            true
        });
        self.controls(|c| c.pedal = 0.0);
        let mut low = f64::MAX;
        let mut back = 0.0;
        self.run_for(4.0, |s| {
            low = low.min(s.rpm);
            back = s.rpm;
            true
        });
        // An electronic throttle the controller does not drive rests near its spring position.
        let limp = duty.is_some() && plate_max < 0.15;
        let mut bad = Vec::new();
        if limp {
            bad.push(format!(
                "the throttle stayed at {:.0} % with the pedal down (the controller is not driving it: a limp mode? read its codes)",
                plate_max * 100.0
            ));
        }
        if low < 200.0 {
            bad.push("stalled after the pedal was released".to_string());
        }
        if let Some(i) = idle.filter(|i| back > (i * 1.5).max(i + 400.0)) {
            bad.push(format!("did not come back to idle ({back:.0} rpm, idle {i:.0})"));
        }
        let summary = format!("up to {max:.0} rpm, plate up to {:.0} %, back to {back:.0} rpm", plate_max * 100.0);
        CheckResult::new(
            "free_rev",
            Status::Measured,
            summary,
            json!({ "max_rpm": max, "plate_max": plate_max, "throttle_duty_end": duty, "rpm_after_release": back }),
        )
        .judge(limits, "free_rev_min_rpm", max, "rpm")
        .bad((!bad.is_empty()).then(|| bad.join("; ")))
    }

    /// Drive, brake held, full pedal: the converter's stall speed.
    fn stall(&mut self, limits: &Limits) -> CheckResult {
        self.range(Range::Drive, 1.0);
        self.run_for(1.5, |_| true);
        self.controls(|c| c.pedal = 1.0);
        let (mut max, mut speed, mut limp) = (0.0f64, 0.0f64, false);
        self.run_for(4.0, |s| {
            max = max.max(s.rpm);
            if let Some(t) = transmission(s) {
                speed = speed.max(t.speed_kmh);
                limp |= t.limp;
            }
            true
        });
        self.controls(|c| c.pedal = 0.0);
        let mut low = f64::MAX;
        self.run_for(3.0, |s| {
            low = low.min(s.rpm);
            true
        });
        self.range(Range::Neutral, 0.0);
        let mut bad = Vec::new();
        if low < 200.0 {
            bad.push(format!("the engine stalled when the pedal was released in drive with the brake held (down to {low:.0} rpm)"));
        }
        if speed > 5.0 {
            bad.push(format!("the car moved ({speed:.0} km/h) against the brake"));
        }
        if limp {
            bad.push("the transmission is in a limp mode".into());
        }
        CheckResult::new(
            "stall",
            Status::Measured,
            format!("{max:.0} rpm against the brake"),
            json!({ "stall_rpm": max, "speed_kmh": speed, "rpm_after_release_min": low }),
        )
        .judge(limits, "stall_rpm", max, "rpm")
        .bad((!bad.is_empty()).then(|| bad.join("; ")))
    }

    /// Drive, full pedal from rest for up to 30 s: the shifts, the speed reached.
    fn pull(&mut self, limits: &Limits) -> CheckResult {
        self.range(Range::Park, 0.0);
        let mut restart = None;
        if let Err(e) = self.ensure_running() {
            if self.car.snapshot().rpm < 300.0 {
                return CheckResult::new("pull", Status::Fail, format!("the engine would not run for the pull: {e}"), json!({}));
            }
            restart = Some(e);
        }
        self.range(Range::Drive, 1.0);
        self.run_for(1.0, |_| true);
        self.range(Range::Drive, 0.0);
        self.controls(|c| c.pedal = 1.0);
        let t0 = self.car.snapshot().ms;
        let mut shifts = Vec::new();
        let (mut gear, mut top_gear, mut speed, mut max_rpm, mut prev_rpm, mut limp, mut down) = (0u8, 0u8, 0.0f64, 0.0f64, 0.0f64, false, false);
        let mut t60 = None;
        self.run_for(30.0, |s| {
            if let Some(t) = transmission(s) {
                if gear != 0 && t.gear != gear && t.gear != 0 {
                    shifts.push(json!({ "t_s": (s.ms - t0) / 1000.0, "from": gear, "to": t.gear, "speed_kmh": t.speed_kmh, "rpm_before": prev_rpm }));
                    // Gear changes at rest (a garage shift, the controller settling) are not a
                    // downshift under power.
                    down |= t.gear < gear && t.speed_kmh > 10.0;
                }
                if t.gear != 0 {
                    gear = t.gear;
                }
                top_gear = top_gear.max(t.gear);
                speed = speed.max(t.speed_kmh);
                limp |= t.limp;
                if t60.is_none() && t.speed_kmh >= 60.0 {
                    t60 = Some((s.ms - t0) / 1000.0);
                }
            }
            max_rpm = max_rpm.max(s.rpm);
            prev_rpm = s.rpm;
            true
        });
        // Bring it to rest.
        self.controls(|c| c.pedal = 0.0);
        self.range(Range::Drive, 1.0);
        let mut stopped = false;
        self.run_for(40.0, |s| {
            stopped = transmission(s).is_none_or(|t| t.speed_kmh < 2.0);
            !stopped
        });
        self.range(Range::Park, 0.0);
        let mut bad = Vec::new();
        if max_rpm < 300.0 {
            bad.push("the engine was not running".to_string());
        } else if shifts.is_empty() {
            bad.push("no upshift in 30 s at full throttle".to_string());
        }
        if down {
            bad.push("a downshift during the pull".into());
        }
        if limp {
            bad.push("the transmission went into a limp mode".into());
        }
        let list: Vec<String> = shifts.iter().map(|s| format!("{}→{} at {:.0} km/h", s["from"], s["to"], s["speed_kmh"].as_f64().unwrap_or(0.0))).collect();
        let summary = format!(
            "{speed:.0} km/h in 30 s, top gear {top_gear}, up to {max_rpm:.0} rpm{}; shifts: {}",
            t60.map_or(String::new(), |t| format!(", 0–60 km/h {t:.1} s")),
            if list.is_empty() { "none".into() } else { list.join(", ") }
        );
        let measured = json!({ "speed_kmh": speed, "top_gear": top_gear, "max_rpm": max_rpm, "zero_to_60_kmh_s": t60, "shifts": shifts });
        let mut r = CheckResult::new("pull", Status::Measured, summary, measured)
            .judge(limits, "pull_min_kmh", speed, "km/h")
            .bad((!bad.is_empty()).then(|| bad.join("; ")));
        if let Some(l) = limits.get("pull_min_gear") {
            let (ok, text) = l.judge(f64::from(top_gear), "(gear)");
            if !ok {
                r.status = Status::Fail;
            } else if r.status == Status::Measured {
                r.status = Status::Pass;
            }
            r.limit = Some(r.limit.map_or(text.clone(), |x| format!("{x}; gear {text}")));
            r.limit_source = Some(r.limit_source.map_or_else(
                || limits.source("pull_min_gear").unwrap_or_default(),
                |x| format!("{x}; {}", limits.source("pull_min_gear").unwrap_or_default()),
            ));
        }
        if !stopped {
            r.summary += " (did not come to rest afterwards)";
        }
        if let Some(e) = restart {
            r.summary = format!("{}; before the pull the engine {e}", r.summary);
        }
        r
    }
}

/// The scan: every supported PID alone, a burst, a multi-PID request where the protocol has
/// them, codes, freeze frame, readiness, vehicle information. Returns the result and the
/// pending codes (None when they could not be read).
fn diagnostics(obd: &mut Obd, network: patina_transport::Network) -> (CheckResult, Option<Vec<String>>) {
    let mut problems: Vec<String> = Vec::new();
    let mut m = serde_json::Map::new();
    if let Ok(mods) = obd.detect_modules() {
        m.insert("modules".into(), json!(mods.iter().map(|x| x.request_text()).collect::<Vec<_>>()));
        obd.set_target(mods.first().copied());
    }
    let supported = match obd.supported_pids() {
        Ok(p) if !p.is_empty() => p,
        Ok(_) => {
            return (CheckResult::new("diagnostics", Status::Fail, "mode 01 PID 00 answered but lists no PIDs", Value::Object(m)), None);
        }
        Err(e) => {
            return (CheckResult::new("diagnostics", Status::Fail, format!("no answer to mode 01 PID 00: {e}"), Value::Object(m)), None);
        }
    };
    m.insert("supported_pids".into(), json!(supported.iter().map(|p| format!("{p:02X}")).collect::<Vec<_>>()));
    // Each alone.
    let mut unanswered = Vec::new();
    for &p in &supported {
        if let Err(e) = obd.read_pid(p) {
            unanswered.push(format!("{p:02X} ({e})"));
        }
    }
    if !unanswered.is_empty() {
        problems.push(format!("PIDs unanswered: {}", unanswered.join(", ")));
    }
    // A burst, as a scan tool's live view asks: six PIDs back to back, five times.
    let burst: Vec<u8> = supported.iter().copied().filter(|p| ![0x01, 0x02, 0x03, 0x12, 0x13, 0x1c, 0x1d, 0x1e].contains(p)).take(6).collect();
    let mut burst_missed = 0;
    for _ in 0..5 {
        for &p in &burst {
            if obd.read_pid(p).is_err() {
                burst_missed += 1;
            }
        }
    }
    if burst_missed > 0 {
        problems.push(format!("{burst_missed} of {} burst reads unanswered", burst.len() * 5));
    }
    m.insert("burst".into(), json!({ "pids": burst.iter().map(|p| format!("{p:02X}")).collect::<Vec<_>>(), "reads": burst.len() * 5, "missed": burst_missed }));
    // Several PIDs in one request: ISO 15765-4 (CAN) only.
    if network.family() == patina_transport::NetworkFamily::Can && burst.len() >= 2 {
        match obd.request(0x01, &burst) {
            Ok(payload) => {
                let echoed: Vec<u8> = burst.iter().copied().filter(|p| payload.contains(p)).collect();
                if echoed.len() < burst.len() {
                    problems.push(format!("a {}-PID request answered {} of them", burst.len(), echoed.len()));
                }
                m.insert("multi_pid_request".into(), json!({ "asked": burst.len(), "answered": echoed.len() }));
            }
            Err(e) => problems.push(format!("a multi-PID request: {e}")),
        }
    } else {
        m.insert("multi_pid_request".into(), json!("not on this network (SAE J1979: ISO 15765-4 only)"));
    }
    // Codes, with what the definitions say they mean.
    let lib = patina_defs::Library::load_default().unwrap_or_default();
    let mut pending = None;
    for (svc, name) in [(0x03u8, "stored"), (0x07, "pending"), (0x0a, "permanent")] {
        match obd.read_dtcs(svc) {
            Ok(codes) => {
                let list: Vec<String> = codes.iter().map(|c| c.code.clone()).collect();
                if svc == 0x07 {
                    pending = Some(list.clone());
                }
                m.insert(name.into(), json!(codes.iter().map(|c| json!({ "code": c.code, "description": lib.describe_dtc(&c.code) })).collect::<Vec<_>>()));
                let blank: Vec<&str> = codes.iter().filter(|c| lib.describe_dtc(&c.code).is_empty()).map(|c| c.code.as_str()).collect();
                if !blank.is_empty() {
                    m.insert(format!("{name}_without_description"), json!(blank));
                }
            }
            Err(e) => problems.push(format!("{name} codes (mode {svc:02X}): {e}")),
        }
    }
    match obd.freeze_frame(0) {
        Ok(f) => {
            m.insert("freeze_frame".into(), json!({ "dtc": f.dtc.map(|d| d.code), "pids": f.readings.len() }));
        }
        Err(e) => problems.push(format!("freeze frame (mode 02): {e}")),
    }
    match obd.readiness() {
        Ok(r) => {
            m.insert("readiness".into(), readiness_json(&r));
        }
        Err(e) => problems.push(format!("readiness (mode 01 PID 01): {e}")),
    }
    match obd.vehicle_info_supported() {
        Ok(_) => {
            let v = obd.vehicle_info();
            m.insert("vehicle_info".into(), json!({ "vin": v.vin, "cal_ids": v.cal_ids, "cvns": v.cvns, "ecu_name": v.ecu_name }));
        }
        Err(e) => {
            m.insert("vehicle_info".into(), json!(format!("mode 09 not answered: {e}")));
        }
    }
    let codes = |k: &str| m.get(k).and_then(Value::as_array).map_or(0, Vec::len);
    let summary = format!(
        "{} PIDs answer{}; codes stored {}, pending {}, permanent {}",
        supported.len(),
        if unanswered.is_empty() && burst_missed == 0 { " alone and in bursts".to_string() } else { String::new() },
        codes("stored"),
        codes("pending"),
        codes("permanent")
    );
    let r = if problems.is_empty() {
        CheckResult::new("diagnostics", Status::Pass, summary, Value::Object(m))
    } else {
        CheckResult::new("diagnostics", Status::Fail, format!("{}; {summary}", problems.join("; ")), Value::Object(m))
    };
    (r, pending)
}

fn readiness_json(r: &Readiness) -> Value {
    let incomplete: Vec<&str> = r.monitors.iter().filter(|m| m.supported && !m.complete).map(|m| m.name).collect();
    json!({ "mil": r.mil, "dtc_count": r.dtc_count, "supported": r.monitors.iter().filter(|m| m.supported).count(), "incomplete": incomplete })
}
