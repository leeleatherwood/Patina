//! A running [`Car`]'s diagnostic connector as a channel, in this process: CAN for a
//! controller on CAN, J1850 for one on a J1850 data link. For checks and scripts that run a car
//! without a wire; a car on the bench is reached over its wire instead. One reader at a time:
//! frames the controller sends are taken by whoever reads them.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use patina_core::CanFrame;
use patina_transport::{
    CanChannel, CanConfig, ChannelInfo, J1850Channel, Network, Received, Result, TransportError,
    j1850::{J1850Config, J1850Variant},
};

use crate::Car;

fn info(car: &Car, network: Network, settings: String) -> ChannelInfo {
    ChannelInfo { adapter: "virtual", port: car.rig().controller_name.clone(), network, settings, firmware: Some("Patina virtual car, in process".into()) }
}

/// A car's diagnostic CAN, as a CAN channel.
pub struct CarCan {
    car: Arc<Car>,
    info: ChannelInfo,
    config: CanConfig,
    open: bool,
}

impl CarCan {
    pub fn new(car: Arc<Car>) -> Self {
        let config = CanConfig::normal(500_000);
        let info = info(&car, Network::HsCan, patina_transport::can::describe(&config));
        CarCan { car, info, config, open: true }
    }

    /// The car, its channel described as `info` and configured as `config`.
    pub fn with(car: Arc<Car>, info: ChannelInfo, config: CanConfig) -> Self {
        CarCan { car, info, config, open: true }
    }

    pub fn car(&self) -> &Car {
        &self.car
    }
}

impl CanChannel for CarCan {
    fn info(&self) -> &ChannelInfo {
        &self.info
    }

    fn config(&self) -> CanConfig {
        self.config
    }

    fn send(&mut self, frame: &CanFrame) -> Result<()> {
        if !self.open {
            return Err(TransportError::Closed);
        }
        let id = u16::try_from(frame.id)
            .ok()
            .filter(|_| !frame.extended)
            .ok_or_else(|| TransportError::Unsupported("a virtual car's bus takes standard 11-bit ids".into()))?;
        self.car.to_ecm(id, frame.payload().to_vec());
        Ok(())
    }

    fn recv(&mut self, timeout: Duration) -> Result<Option<Received>> {
        if !self.open {
            return Err(TransportError::Closed);
        }
        match self.car.from_ecm(timeout) {
            Some((id, data)) => Ok(Some(Received { frame: CanFrame::new(u32::from(id), &data), at: Instant::now(), device_timestamp_ms: None })),
            None if self.car.ended() => Err(TransportError::Closed),
            None => Ok(None),
        }
    }

    fn close(&mut self) -> Result<()> {
        self.open = false;
        Ok(())
    }
}

/// A car's J1850 VPW data link, as a J1850 channel.
pub struct CarJ1850 {
    car: Arc<Car>,
    info: ChannelInfo,
    open: bool,
}

impl CarJ1850 {
    pub fn new(car: Arc<Car>) -> Self {
        let info = info(&car, Network::J1850Vpw, "VPW 10.4 kbit/s, normal".into());
        CarJ1850 { car, info, open: true }
    }
}

impl J1850Channel for CarJ1850 {
    fn info(&self) -> &ChannelInfo {
        &self.info
    }

    fn config(&self) -> J1850Config {
        J1850Config { variant: J1850Variant::Vpw, high_speed: false, listen_only: false }
    }

    fn send(&mut self, message: &[u8]) -> Result<()> {
        if !self.open {
            return Err(TransportError::Closed);
        }
        self.car.to_ecm_j1850(message.to_vec());
        Ok(())
    }

    fn recv(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>> {
        if !self.open {
            return Err(TransportError::Closed);
        }
        match self.car.from_ecm_j1850(timeout) {
            Some(f) => Ok(Some(f)),
            None if self.car.ended() => Err(TransportError::Closed),
            None => Ok(None),
        }
    }

    fn close(&mut self) -> Result<()> {
        self.open = false;
        Ok(())
    }
}
