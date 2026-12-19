//! The car's diagnostic wire: a channel picked by URI, carrying frames between the controller
//! and whatever is on the other end. Which kind of channel is the controller's network: a CAN
//! channel for a diagnostic CAN controller — Patina over `tcp:`, or a real bus through a
//! CANable (`slcan:COM5?mode=normal`) — or a J1850 channel for a J1850 data link (`vpw:`).
//! It is the car's only link to the outside world.

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use patina_core::CanFrame;
use patina_transport::{
    CanChannel, CanMode, ChannelUri, J1850Channel, Network, NetworkFamily, Registry,
    tcp::{ServerStatus, SlcanServer},
    vpw::VpwServer,
};
use patina_virtual::Car;

/// The default harness for a CAN controller: an SLCAN adapter served on a local socket, for
/// Patina to connect to.
pub const DEFAULT_URI: &str = "tcp:127.0.0.1:35000?serve&mode=normal";
/// For a J1850 data link: the bus's other end served on the same port.
pub const DEFAULT_J1850_URI: &str = "vpw:127.0.0.1:35000?serve&mode=normal";

/// The default wire for a controller on `network`.
pub fn default_uri(network: Network) -> &'static str {
    match network.family() {
        NetworkFamily::J1850 => DEFAULT_J1850_URI,
        _ => DEFAULT_URI,
    }
}

/// What the wire is doing.
#[derive(Debug, Clone, Default)]
pub struct WireView {
    /// The channel's own description: adapter, port, settings.
    pub describe: String,
    pub listen_only: bool,
    /// For a served `tcp:` wire: who is connected.
    pub server: Option<ServerStatus>,
    /// Frames into the controller from the wire, and out of it onto the wire.
    pub frames_in: u64,
    pub frames_out: u64,
    pub error: Option<String>,
}

/// One end of a CAN channel, with the served `tcp:` kept as itself for its status.
enum End {
    Served(SlcanServer),
    Other(Box<dyn CanChannel>),
}

impl End {
    fn ch(&mut self) -> &mut dyn CanChannel {
        match self {
            End::Served(s) => s,
            End::Other(c) => c.as_mut(),
        }
    }
}

/// One end of a J1850 channel, with the served `vpw:` kept as itself for its status.
enum End1850 {
    Served(VpwServer),
    Other(Box<dyn J1850Channel>),
}

impl End1850 {
    fn ch(&mut self) -> &mut dyn J1850Channel {
        match self {
            End1850::Served(s) => s,
            End1850::Other(c) => c.as_mut(),
        }
    }
}

/// A running wire.
pub struct Wire {
    pub view: Arc<Mutex<WireView>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Wire {
    /// Open `uri` and carry frames between it and `car`.
    pub fn open(uri: &str, car: Arc<Car>) -> Result<Wire, String> {
        let parsed = ChannelUri::parse(uri).map_err(|e| e.to_string())?;
        if car.network().family() == NetworkFamily::J1850 {
            return Self::open_j1850(uri, &parsed, car);
        }
        let mut end = if parsed.scheme == "tcp" && parsed.param("serve").is_some() {
            End::Served(SlcanServer::serve(&parsed.target, parsed.can_config().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?)
        } else {
            End::Other(Registry::with_builtin().open_can(uri).map_err(|e| e.to_string())?)
        };
        let info = end.ch().info().clone();
        let listen_only = end.ch().config().mode == CanMode::ListenOnly;
        let view =
            Arc::new(Mutex::new(WireView { describe: format!("{} {} ({})", info.adapter, info.port, info.settings), listen_only, ..WireView::default() }));
        let stop = Arc::new(AtomicBool::new(false));
        let handle = {
            let (view, stop) = (view.clone(), stop.clone());
            thread::Builder::new().name("patina-bench-wire".into()).spawn(move || carry(end, car, view, stop)).map_err(|e| e.to_string())?
        };
        Ok(Wire { view, stop, handle: Some(handle) })
    }

    /// A J1850 wire for a controller's J1850 data link.
    fn open_j1850(uri: &str, parsed: &ChannelUri, car: Arc<Car>) -> Result<Wire, String> {
        let config = parsed.j1850_config().map_err(|e| e.to_string())?;
        let mut end = if parsed.scheme == "vpw" && parsed.param("serve").is_some() {
            End1850::Served(VpwServer::serve(&parsed.target, config).map_err(|e| e.to_string())?)
        } else {
            End1850::Other(Registry::with_builtin().open_j1850(uri).map_err(|e| format!("{e} (this controller's data link is J1850 VPW: a vpw: wire)"))?)
        };
        let info = end.ch().info().clone();
        let view = Arc::new(Mutex::new(WireView {
            describe: format!("{} {} ({})", info.adapter, info.port, info.settings),
            listen_only: config.listen_only,
            ..WireView::default()
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let handle = {
            let (view, stop) = (view.clone(), stop.clone());
            thread::Builder::new().name("patina-bench-wire".into()).spawn(move || carry_j1850(end, car, view, stop)).map_err(|e| e.to_string())?
        };
        Ok(Wire { view, stop, handle: Some(handle) })
    }

    pub fn view(&self) -> WireView {
        self.view.lock().map(|v| v.clone()).unwrap_or_default()
    }

    pub fn close(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for Wire {
    fn drop(&mut self) {
        self.close();
    }
}

fn carry(mut end: End, car: Arc<Car>, view: Arc<Mutex<WireView>>, stop: Arc<AtomicBool>) {
    let (mut frames_in, mut frames_out, mut error) = (0u64, 0u64, None::<String>);
    let mut tick = 0u32;
    while !stop.load(Ordering::Relaxed) {
        // From the wire to the controller (standard identifiers: the car's bus is 11-bit).
        match end.ch().recv(Duration::from_millis(1)) {
            Ok(Some(r)) if !r.frame.extended && !r.frame.rtr => {
                car.to_ecm(r.frame.id as u16, r.frame.payload().to_vec());
                frames_in += 1;
            }
            Ok(_) => {}
            Err(e) => {
                error = Some(e.to_string());
                thread::sleep(Duration::from_millis(50));
            }
        }
        // From the controller onto the wire.
        while let Some((id, data)) = car.from_ecm(Duration::ZERO) {
            match end.ch().send(&CanFrame::new(u32::from(id), &data)) {
                Ok(()) => frames_out += 1,
                Err(e) => error = Some(e.to_string()),
            }
        }
        tick = tick.wrapping_add(1);
        if tick % 50 == 0 {
            if let Ok(mut v) = view.lock() {
                v.frames_in = frames_in;
                v.frames_out = frames_out;
                v.error.clone_from(&error);
                if let End::Served(s) = &end {
                    v.server = Some(s.status());
                }
            }
        }
    }
    let _ = end.ch().close();
}

fn carry_j1850(mut end: End1850, car: Arc<Car>, view: Arc<Mutex<WireView>>, stop: Arc<AtomicBool>) {
    let (mut frames_in, mut frames_out, mut error) = (0u64, 0u64, None::<String>);
    let mut tick = 0u32;
    while !stop.load(Ordering::Relaxed) {
        match end.ch().recv(Duration::from_millis(1)) {
            Ok(Some(f)) => {
                car.to_ecm_j1850(f);
                frames_in += 1;
            }
            Ok(None) => {}
            Err(e) => {
                error = Some(e.to_string());
                thread::sleep(Duration::from_millis(50));
            }
        }
        while let Some(f) = car.from_ecm_j1850(Duration::ZERO) {
            match end.ch().send(&f) {
                Ok(()) => frames_out += 1,
                Err(e) => error = Some(e.to_string()),
            }
        }
        tick = tick.wrapping_add(1);
        if tick % 50 == 0 {
            if let Ok(mut v) = view.lock() {
                v.frames_in = frames_in;
                v.frames_out = frames_out;
                v.error.clone_from(&error);
                if let End1850::Served(s) = &end {
                    v.server = Some(s.status());
                }
            }
        }
    }
    let _ = end.ch().close();
}
