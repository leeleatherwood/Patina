//! The physical vehicle networks Patina knows about.
//!
//! Pin assignments follow the SAE J1962 diagnostic connector as commonly documented; a given
//! vehicle may differ, so confirm against its factory wiring diagram [I].

use std::fmt;

/// How a network carries data; decides which channel trait applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NetworkFamily {
    Can,
    KLine,
    J1850,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Network {
    /// High-speed CAN (ISO 11898-2), usually 500 kbit/s. Every 2008+ US vehicle; Nissan's
    /// powertrain bus.
    HsCan,
    /// Ford medium-speed CAN, 125 kbit/s, on pins 3 / 11.
    MsCan,
    /// GM single-wire CAN (GMLAN low speed, SAE J2411), 33.3 kbit/s, pin 1.
    SwCan,
    /// K-line (ISO 9141-2 / ISO 14230 KWP2000), 10.4 kbit/s, pin 7 (L-line pin 15).
    KLine,
    /// SAE J1850 VPW (GM Class 2), 10.4 kbit/s, pin 2.
    J1850Vpw,
    /// SAE J1850 PWM (Ford SCP), 41.6 kbit/s, pins 2 / 10.
    J1850Pwm,
}

impl Network {
    pub const ALL: [Network; 6] = [Network::HsCan, Network::MsCan, Network::SwCan, Network::KLine, Network::J1850Vpw, Network::J1850Pwm];

    pub fn family(self) -> NetworkFamily {
        match self {
            Network::HsCan | Network::MsCan | Network::SwCan => NetworkFamily::Can,
            Network::KLine => NetworkFamily::KLine,
            Network::J1850Vpw | Network::J1850Pwm => NetworkFamily::J1850,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Network::HsCan => "HS-CAN",
            Network::MsCan => "MS-CAN",
            Network::SwCan => "SW-CAN",
            Network::KLine => "K-line",
            Network::J1850Vpw => "J1850 VPW",
            Network::J1850Pwm => "J1850 PWM",
        }
    }

    /// OBD-II connector pins (signal pins only; grounds are 4 / 5, battery 16).
    pub fn obd_pins(self) -> &'static [u8] {
        match self {
            Network::HsCan => &[6, 14],
            Network::MsCan => &[3, 11],
            Network::SwCan => &[1],
            Network::KLine => &[7, 15],
            Network::J1850Vpw => &[2],
            Network::J1850Pwm => &[2, 10],
        }
    }

    /// Typical bit rate, bit/s.
    pub fn nominal_bitrate(self) -> u32 {
        match self {
            Network::HsCan => 500_000,
            Network::MsCan => 125_000,
            Network::SwCan => 33_333,
            Network::KLine | Network::J1850Vpw => 10_400,
            Network::J1850Pwm => 41_600,
        }
    }

    /// Where the network is typically found.
    pub fn typical_use(self) -> &'static str {
        match self {
            Network::HsCan => "OBD and powertrain on all 2008+ US vehicles (Nissan, GM, Ford, …)",
            Network::MsCan => "Ford body / comfort modules",
            Network::SwCan => "GM body modules (GMLAN low speed)",
            Network::KLine => "Pre-CAN diagnostics: Nissan, European and Asian makes; some later modules",
            Network::J1850Vpw => "GM (and Chrysler) diagnostics before CAN",
            Network::J1850Pwm => "Ford diagnostics before CAN",
        }
    }
}

impl fmt::Display for Network {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}
