//! The virtual vehicle: a real controller image running on the simulated engine, presented
//! to the rest of Patina as an ordinary [`CanChannel`]. A scan tool (or anything else) talks
//! to it exactly as it would to a CANable on a real car — it sends and receives raw CAN
//! frames and nothing more. The firmware does all the OBD-II work itself; there is no
//! sim-side shortcut.
//!
//! The emulator (`patina_re::sh::sh7058::board::Sim`) is not `Send` (it holds `Rc`s), so it lives entirely
//! inside one background thread. The channel talks to that thread over two `mpsc` queues:
//! frames to deliver to the firmware, and frames the firmware has sent. The thread paces the
//! emulated clock to wall-clock time, so data streams at the rate a real ECM would answer.

pub mod car;
pub mod channel;
pub mod check;
pub mod lockstep;
pub mod inputmap;
pub mod pidmap;
pub mod responder;
pub mod session;
pub mod vehicle;

use std::time::Duration;

use patina_core::CanFrame;
use patina_re::plant::engine::Controls;
use patina_transport::{
    AdapterKind, AdapterStatus, CanChannel, CanConfig, ChannelInfo, ChannelUri, J1850Channel, J1850Config, Network, Received, Result, TransportError,
};

pub use car::{Car, CarSpec, Evap, GearboxView, Power, RamValue, Record, Shift, Snapshot, Solenoid, UnpacedCar, recording_csv, snapshot_json};
pub use lockstep::Lockstep;

/// Open a virtual vehicle from a URI, e.g. `sim:/path/to/rom.bin`. The target is the path to
/// a controller image. Lets the virtual vehicle be opened through the transport registry,
/// exactly like `slcan:COM5`.
pub fn open(uri: &ChannelUri) -> Result<Box<dyn CanChannel>> {
    if uri.target.is_empty() {
        return Err(TransportError::InvalidUri("virtual vehicle needs an image path, e.g. sim:/path/to/rom.bin".into()));
    }
    let rom = std::fs::read(&uri.target)?;
    let label = std::path::Path::new(&uri.target).file_stem().and_then(|s| s.to_str()).unwrap_or("virtual").to_string();
    Ok(Box::new(SimChannel::start(rom, label, uri.can_config()?)))
}

/// The network a `sim:` URI's image answers on: its rig's diagnostic link (CAN or J1850 VPW).
/// An image no rig fits is CAN, where opening it says why it cannot run.
fn network_of(uri: &ChannelUri) -> Result<Network> {
    let image = std::fs::read(&uri.target)?;
    let rig = patina_defs::Library::load_default().map_err(|e| e.to_string()).and_then(|lib| patina_re::rig::for_image(&lib, &image));
    Ok(rig.map_or(Network::HsCan, |r| car::network(&r)))
}

/// Open a virtual vehicle whose controller talks J1850 VPW: its image runs on its rig, the
/// engine cranked warm and left to idle, as on CAN. It returns once the controller is on the
/// bus (its first frame, the start-up announcement), as a tester finds a car that is on: a
/// request while it powers up goes unheard.
fn open_j1850(uri: &ChannelUri) -> Result<Box<dyn J1850Channel>> {
    let image = std::fs::read(&uri.target)?;
    let lib = patina_defs::Library::load_default().map_err(|e| TransportError::Protocol(e.to_string()))?;
    let rig = patina_re::rig::for_image(&lib, &image).map_err(TransportError::Protocol)?;
    if car::network(&rig).family() != patina_transport::NetworkFamily::J1850 {
        return Err(TransportError::Unsupported(format!("{}'s diagnostic link is {}, not J1850", rig.controller_name, car::network(&rig).name())));
    }
    let car = std::sync::Arc::new(Car::start(CarSpec {
        image,
        rig,
        state_dir: None,
        auto_start: true,
        controls: Controls::warm(),
        vehicle: None,
        buses: Vec::new(),
    }));
    let mut sim = SimJ1850 { link: channel::CarJ1850::new(car.clone()), car };
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while sim.recv(Duration::from_millis(50))?.is_none() {
        if std::time::Instant::now() > end {
            return Err(TransportError::Protocol(format!("{} put nothing on the bus in 10 s", sim.link.info().port)));
        }
    }
    Ok(Box::new(sim))
}

/// A virtual vehicle on J1850: the car's link, and the car, stopped when the channel closes.
struct SimJ1850 {
    link: channel::CarJ1850,
    car: std::sync::Arc<Car>,
}

impl J1850Channel for SimJ1850 {
    fn info(&self) -> &ChannelInfo {
        self.link.info()
    }

    fn config(&self) -> J1850Config {
        self.link.config()
    }

    fn send(&mut self, message: &[u8]) -> Result<()> {
        self.link.send(message)
    }

    fn recv(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>> {
        self.link.recv(timeout)
    }

    fn close(&mut self) -> Result<()> {
        self.car.stop();
        self.link.close()
    }
}

impl Drop for SimJ1850 {
    fn drop(&mut self) {
        self.car.stop();
    }
}

/// The adapter entry, for registering the virtual vehicle with a [`patina_transport::Registry`]
/// so it appears in the channel picker next to the real adapters.
pub fn adapter_kind() -> AdapterKind {
    AdapterKind {
        scheme: "sim",
        name: "Virtual vehicle (emulated controller image)",
        networks: &[Network::HsCan, Network::J1850Vpw],
        status: AdapterStatus::Available,
        example: "sim:/path/to/rom.bin?mode=normal",
        notes: "Runs the controller image on the simulated engine and answers on its own diagnostic link like a real ECU: CAN or J1850 VPW, as its definition says.",
        open_can: Some(open),
        open_kline: None,
        open_j1850: Some(open_j1850),
        network_of: Some(network_of),
    }
}

/// A running virtual vehicle, seen as a CAN channel.
pub struct SimChannel {
    info: ChannelInfo,
    config: CanConfig,
    /// The car's CAN, or why there is no car.
    can: std::result::Result<channel::CarCan, String>,
    open: bool,
}

impl SimChannel {
    /// Start a virtual vehicle from a controller image in memory, on the rig whose software
    /// signature it holds (`defs/`). `label` names it (e.g. the image's file name), shown in
    /// place of a port. The engine is cranked warm and left to idle; nothing is kept between
    /// runs. When no rig fits, the channel opens and every send / receive reports why.
    pub fn start(image: Vec<u8>, label: impl Into<String>, config: CanConfig) -> Self {
        let rig = patina_defs::Library::load_default().map_err(|e| e.to_string()).and_then(|lib| patina_re::rig::for_image(&lib, &image));
        Self::on_rig(image, rig, label, config)
    }

    /// As [`SimChannel::start`], but the key on and the engine left stopped: the state a
    /// controller is reprogrammed in (a Nissan ECM refuses its programming session while the
    /// engine runs).
    pub fn key_on(image: Vec<u8>, label: impl Into<String>, config: CanConfig) -> Self {
        let rig = patina_defs::Library::load_default().map_err(|e| e.to_string()).and_then(|lib| patina_re::rig::for_image(&lib, &image));
        Self::build(image, rig, label, config, false)
    }

    /// As [`SimChannel::start`], on a given rig.
    pub fn on_rig(image: Vec<u8>, rig: std::result::Result<patina_re::rig::Rig, String>, label: impl Into<String>, config: CanConfig) -> Self {
        Self::build(image, rig, label, config, true)
    }

    fn build(image: Vec<u8>, rig: std::result::Result<patina_re::rig::Rig, String>, label: impl Into<String>, config: CanConfig, auto_start: bool) -> Self {
        // A controller whose diagnostic link is not CAN is not a CAN channel's to reach.
        let rig = rig.and_then(|r| match car::network(&r) {
            Network::HsCan => Ok(r),
            n => Err(format!("{}'s diagnostic link is {}, not CAN: run it on patina-bench and connect over its wire", r.controller_name, n.name())),
        });
        let car = rig.map(|rig| {
            std::sync::Arc::new(Car::start(CarSpec { image, rig, state_dir: None, auto_start, controls: Controls::warm(), vehicle: None, buses: Vec::new() }))
        });
        let info = ChannelInfo {
            adapter: "virtual",
            port: label.into(),
            network: Network::HsCan,
            settings: patina_transport::can::describe(&config),
            firmware: Some("Patina virtual vehicle".into()),
        };
        let can = car.map(|car| channel::CarCan::with(car, info.clone(), config));
        SimChannel { info, config, can, open: true }
    }

    fn can(&mut self) -> Result<&mut channel::CarCan> {
        if !self.open {
            return Err(TransportError::Closed);
        }
        self.can.as_mut().map_err(|e| TransportError::Protocol(format!("virtual vehicle: {e}")))
    }
}

impl CanChannel for SimChannel {
    fn info(&self) -> &ChannelInfo {
        &self.info
    }

    fn config(&self) -> CanConfig {
        self.config
    }

    fn send(&mut self, frame: &CanFrame) -> Result<()> {
        self.can()?.send(frame)
    }

    fn recv(&mut self, timeout: Duration) -> Result<Option<Received>> {
        self.can()?.recv(timeout)
    }

    fn close(&mut self) -> Result<()> {
        if !self.open {
            return Ok(());
        }
        self.open = false;
        if let Ok(can) = self.can.as_mut() {
            can.car().stop();
            can.close()?;
        }
        Ok(())
    }
}

impl Drop for SimChannel {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny image whose reset vector jumps to an endless `bra .` loop, so the emulator runs
    /// harmlessly: enough to exercise the channel plumbing without a real ROM.
    fn idle_image() -> Vec<u8> {
        let mut rom = vec![0u8; 0x80000];
        rom[0..4].copy_from_slice(&0x0000_0100u32.to_be_bytes()); // reset PC
        rom[4..8].copy_from_slice(&0xffff_bffcu32.to_be_bytes()); // reset SP
        rom[0x100..0x104].copy_from_slice(&[0xaf, 0xfe, 0x00, 0x09]); // bra 0x100; nop
        rom
    }

    /// The VK56DE ECM's rig, from the definitions.
    fn rig() -> std::result::Result<patina_re::rig::Rig, String> {
        let lib = patina_defs::Library::load_default().map_err(|e| e.to_string())?;
        patina_re::rig::Rig::load(&lib, "nissan-ecm-vk56de-armada-2011", None)
    }

    #[test]
    fn the_channel_opens_sends_times_out_quietly_and_closes() {
        let mut ch = SimChannel::on_rig(idle_image(), rig(), "test", CanConfig::normal(500_000));
        // A send goes through without error (the firmware just ignores it here).
        ch.send(&CanFrame::new(0x7df, &[0x02, 0x01, 0x0c, 0, 0, 0, 0, 0])).unwrap();
        // Nothing answers, so recv times out rather than blocking forever or erroring.
        assert!(matches!(ch.recv(Duration::from_millis(50)), Ok(None)));
        ch.close().unwrap();
        // After close, the channel refuses further traffic.
        assert!(ch.send(&CanFrame::new(0x7df, &[0])).is_err());
        assert!(ch.recv(Duration::from_millis(10)).is_err());
    }

    #[test]
    fn an_extended_id_is_rejected_the_vehicle_bus_is_standard() {
        let mut ch = SimChannel::on_rig(idle_image(), rig(), "test", CanConfig::normal(500_000));
        let e = ch.send(&CanFrame::new_extended(0x1884_0000, &[0])).unwrap_err();
        assert!(e.to_string().contains("11-bit"), "{e}");
    }

    #[test]
    fn an_image_no_definition_identifies_says_so() {
        let mut ch = SimChannel::start(idle_image(), "test", CanConfig::normal(500_000));
        let e = ch.send(&CanFrame::new(0x7df, &[0])).unwrap_err();
        assert!(e.to_string().contains("no definition identifies this image"), "{e}");
    }

    #[test]
    fn a_car_keeps_its_state_through_a_key_cycle() {
        let dir = std::env::temp_dir().join(format!("patina-car-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let car = Car::start(CarSpec {
            image: idle_image(),
            rig: rig().unwrap(),
            state_dir: Some(dir.clone()),
            auto_start: false,
            controls: Controls::default(),
            vehicle: None,
            buses: Vec::new(),
        });
        let wait = |what: &dyn Fn(&Snapshot) -> bool| {
            let end = std::time::Instant::now() + Duration::from_secs(10);
            loop {
                let s = car.snapshot();
                if what(&s) {
                    return s;
                }
                assert!(std::time::Instant::now() < end, "timed out: {s:?}");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        let s = wait(&|s| s.ms > 100.0);
        assert_eq!(s.power, Power::On);
        assert_eq!(s.boots, 1);
        // The idle image never holds its power relay: key off powers it down at once, and
        // its state is saved.
        car.key(false);
        wait(&|s| s.power == Power::Off);
        assert!(dir.join("ram.bin").is_file() && dir.join("eeprom.bin").is_file());
        car.key(true);
        // It boots again; the emulator measures how fast it can run.
        wait(&|s| s.power == Power::On && s.boots == 2 && s.capacity > 0.0);
        car.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
