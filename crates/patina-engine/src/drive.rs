//! `drive:` — a simulated drive (`patina-sim`: the controllers' behaviours and the drivetrain
//! from the definitions) as a listen-only CAN channel, so every bus tool can be exercised
//! without a vehicle: `patina monitor drive:jr913e`. The behaviours are the vendors' the
//! program installed (`patina_vendor::install`).
//!
//! URI: `drive:<transmission>?vehicle=<id>&gears=true|virtual&cap=N&speed=1&plausibility`
//! - target: transmission id (default: the vehicle's own)
//! - `vehicle`: vehicle definition (default `nissan-armada-2011`)
//! - `gears` / `cap`: how the TCU reports gears (default: decided from the ECM's profile)
//! - `speed`: playback speed relative to real time (default 1; 0 = as fast as possible)
//!
//! The drive (full-throttle launch, cruise, stop) runs once; afterwards the truck idles and
//! both controllers keep talking.

use std::{
    collections::VecDeque,
    thread,
    time::{Duration, Instant},
};

use patina_core::{CanFrame, GearReport};
use patina_defs::Library;
use patina_sim::{SimSetup, Simulation, scenario::LaunchAndCruise};
use patina_transport::{
    AdapterKind, AdapterStatus, CanChannel, CanConfig, CanMode, ChannelInfo, ChannelUri, Network, Received, Result, TransportError, can::describe,
};

pub fn kind() -> AdapterKind {
    AdapterKind {
        scheme: "drive",
        name: "Simulated drive (controllers and drivetrain from the definitions)",
        networks: &[Network::HsCan],
        status: AdapterStatus::Available,
        example: "drive:jr913e?vehicle=nissan-armada-2011&speed=1",
        notes: "Listen-only. Runs the launch-and-cruise drive in real time, then idles.",
        open_can: Some(open),
        open_kline: None,
        open_j1850: None,
        network_of: None,
    }
}

fn open(uri: &ChannelUri) -> Result<Box<dyn CanChannel>> {
    let bad = TransportError::InvalidUri;
    let config = uri.can_config()?;
    if config.mode != CanMode::ListenOnly {
        return Err(TransportError::Unsupported("the simulated drive is listen-only".into()));
    }
    let mut setup = SimSetup { vehicle: uri.param("vehicle").map(String::from), ..SimSetup::default() };
    if !uri.target.is_empty() {
        setup.transmission = Some(uri.target.clone());
    }
    let cap = match uri.param("cap") {
        Some(c) => Some(c.parse::<u8>().map_err(|_| bad(format!("cap '{c}'")))?),
        None => None,
    };
    setup.gear_report = match (uri.param("gears"), cap) {
        (Some("true"), _) => Some(GearReport::True),
        (Some("virtual"), c) => Some(GearReport::Virtual { cap: c.unwrap_or(5) }),
        (None, Some(c)) => Some(GearReport::Virtual { cap: c }),
        (None, None) => None,
        (Some(other), _) => return Err(bad(format!("gears '{other}': use true or virtual"))),
    };
    if uri.params.contains_key("plausibility") {
        setup.ratio_plausibility = Some(true);
    }
    let speed = match uri.param("speed") {
        Some(s) => s.parse::<f64>().ok().filter(|s| *s >= 0.0).ok_or_else(|| bad(format!("speed '{s}'")))?,
        None => 1.0,
    };

    let lib = Library::load_default().map_err(|e| TransportError::Protocol(e.to_string()))?;
    let sim = Simulation::build(&lib, &patina_vendor::behaviors(patina_vendor::installed()), &setup).map_err(TransportError::Protocol)?.with_trace();
    let settings = format!("{}; {}x speed, {}", sim.description, speed, describe(&config));
    Ok(Box::new(DriveChannel {
        sim,
        driver: LaunchAndCruise::new(),
        started: None,
        speed,
        queue: VecDeque::new(),
        config,
        open: true,
        info: ChannelInfo {
            adapter: "drive",
            port: if uri.target.is_empty() { "default".into() } else { uri.target.clone() },
            network: Network::HsCan,
            settings,
            firmware: None,
        },
    }))
}

pub struct DriveChannel {
    sim: Simulation,
    driver: LaunchAndCruise,
    started: Option<Instant>,
    speed: f64,
    queue: VecDeque<CanFrame>,
    config: CanConfig,
    open: bool,
    info: ChannelInfo,
}

impl CanChannel for DriveChannel {
    fn info(&self) -> &ChannelInfo {
        &self.info
    }

    fn config(&self) -> CanConfig {
        self.config
    }

    fn send(&mut self, _frame: &CanFrame) -> Result<()> {
        Err(TransportError::Unsupported("the simulated drive is listen-only".into()))
    }

    fn recv(&mut self, timeout: Duration) -> Result<Option<Received>> {
        if !self.open {
            return Err(TransportError::Closed);
        }
        let deadline = Instant::now() + timeout;
        let started = *self.started.get_or_insert_with(Instant::now);
        loop {
            if let Some(frame) = self.queue.pop_front() {
                return Ok(Some(Received { frame, at: Instant::now(), device_timestamp_ms: Some((self.sim.now % 60_000) as u16) }));
            }
            if self.speed > 0.0 {
                // Keep simulated time in step with wall-clock time.
                let due = started + Duration::from_secs_f64(self.sim.now as f64 / 1000.0 / self.speed);
                let now = Instant::now();
                if due > now {
                    let wake = due.min(deadline);
                    if wake > now {
                        thread::sleep(wake - now);
                    }
                    if due > Instant::now() {
                        return Ok(None);
                    }
                }
            }
            if !self.driver.update(&mut self.sim) {
                self.sim.set_pedal(0.0);
                self.sim.set_brake(0.0);
            }
            self.sim.step();
            self.queue.extend(self.sim.bus.drain_trace().into_iter().map(|e| e.frame));
        }
    }

    fn close(&mut self) -> Result<()> {
        self.open = false;
        Ok(())
    }
}
