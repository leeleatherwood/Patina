//! The standard (SAE J1979) mode-01 PID catalog: how to turn the raw bytes the ECU returns
//! into a number with a unit. Manufacturer-enhanced PIDs (Nissan mode 22) are added on top of
//! this later.

use patina_core::Quantity;

/// One mode-01 PID: its number, name, how many data bytes it returns, how to read them, and
/// the unit of the result.
#[derive(Clone, Copy)]
pub struct Pid {
    pub id: u8,
    pub name: &'static str,
    pub bytes: u8,
    pub unit: &'static str,
    pub decode: fn(&[u8]) -> f64,
}

fn a(d: &[u8]) -> f64 {
    d.first().copied().unwrap_or(0) as f64
}
fn b(d: &[u8]) -> f64 {
    d.get(1).copied().unwrap_or(0) as f64
}
fn ab(d: &[u8]) -> f64 {
    a(d) * 256.0 + b(d)
}

/// Percent from a single byte (0–100 % over 0–255).
fn pct(d: &[u8]) -> f64 {
    a(d) * 100.0 / 255.0
}
/// Fuel-trim percent (−100 % to +99.2 %).
fn trim(d: &[u8]) -> f64 {
    a(d) / 1.28 - 100.0
}
/// O2 sensor voltage (0–1.275 V).
fn o2v(d: &[u8]) -> f64 {
    a(d) / 200.0
}
/// Catalyst temperature (°C).
fn cat(d: &[u8]) -> f64 {
    ab(d) / 10.0 - 40.0
}

/// The catalog, in PID order. Standard SAE J1979 mode-01 PIDs.
pub static PIDS: &[Pid] = &[
    Pid { id: 0x01, name: "Stored DTCs", bytes: 4, unit: "", decode: |d| f64::from(a(d) as u32 & 0x7f) },
    Pid { id: 0x03, name: "Fuel system status", bytes: 2, unit: "", decode: a },
    Pid { id: 0x04, name: "Calculated load", bytes: 1, unit: "%", decode: pct },
    Pid { id: 0x05, name: "Coolant temp", bytes: 1, unit: "°C", decode: |d| a(d) - 40.0 },
    Pid { id: 0x06, name: "Short fuel trim B1", bytes: 1, unit: "%", decode: trim },
    Pid { id: 0x07, name: "Long fuel trim B1", bytes: 1, unit: "%", decode: trim },
    Pid { id: 0x08, name: "Short fuel trim B2", bytes: 1, unit: "%", decode: trim },
    Pid { id: 0x09, name: "Long fuel trim B2", bytes: 1, unit: "%", decode: trim },
    Pid { id: 0x0a, name: "Fuel pressure", bytes: 1, unit: "kPa", decode: |d| a(d) * 3.0 },
    Pid { id: 0x0b, name: "Intake MAP", bytes: 1, unit: "kPa", decode: a },
    Pid { id: 0x0c, name: "Engine speed", bytes: 2, unit: "rpm", decode: |d| ab(d) / 4.0 },
    Pid { id: 0x0d, name: "Vehicle speed", bytes: 1, unit: "km/h", decode: a },
    Pid { id: 0x0e, name: "Timing advance", bytes: 1, unit: "°", decode: |d| a(d) / 2.0 - 64.0 },
    Pid { id: 0x0f, name: "Intake air temp", bytes: 1, unit: "°C", decode: |d| a(d) - 40.0 },
    Pid { id: 0x10, name: "MAF rate", bytes: 2, unit: "g/s", decode: |d| ab(d) / 100.0 },
    Pid { id: 0x11, name: "Throttle position", bytes: 1, unit: "%", decode: pct },
    Pid { id: 0x14, name: "O2 B1S1 voltage", bytes: 2, unit: "V", decode: o2v },
    Pid { id: 0x15, name: "O2 B1S2 voltage", bytes: 2, unit: "V", decode: o2v },
    Pid { id: 0x16, name: "O2 B1S3 voltage", bytes: 2, unit: "V", decode: o2v },
    Pid { id: 0x17, name: "O2 B1S4 voltage", bytes: 2, unit: "V", decode: o2v },
    Pid { id: 0x18, name: "O2 B2S1 voltage", bytes: 2, unit: "V", decode: o2v },
    Pid { id: 0x19, name: "O2 B2S2 voltage", bytes: 2, unit: "V", decode: o2v },
    Pid { id: 0x1a, name: "O2 B2S3 voltage", bytes: 2, unit: "V", decode: o2v },
    Pid { id: 0x1b, name: "O2 B2S4 voltage", bytes: 2, unit: "V", decode: o2v },
    Pid { id: 0x1f, name: "Run time", bytes: 2, unit: "s", decode: ab },
    Pid { id: 0x21, name: "Distance with MIL", bytes: 2, unit: "km", decode: ab },
    Pid { id: 0x22, name: "Fuel rail pressure (rel)", bytes: 2, unit: "kPa", decode: |d| ab(d) * 0.079 },
    Pid { id: 0x23, name: "Fuel rail pressure", bytes: 2, unit: "kPa", decode: |d| ab(d) * 10.0 },
    Pid { id: 0x24, name: "O2 B1S1 λ", bytes: 4, unit: "", decode: |d| ab(d) * 2.0 / 65536.0 },
    Pid { id: 0x28, name: "O2 B2S1 λ", bytes: 4, unit: "", decode: |d| ab(d) * 2.0 / 65536.0 },
    Pid { id: 0x2c, name: "Commanded EGR", bytes: 1, unit: "%", decode: pct },
    Pid { id: 0x2d, name: "EGR error", bytes: 1, unit: "%", decode: |d| a(d) / 1.28 - 100.0 },
    Pid { id: 0x2e, name: "Commanded evap purge", bytes: 1, unit: "%", decode: pct },
    Pid { id: 0x2f, name: "Fuel level", bytes: 1, unit: "%", decode: pct },
    Pid { id: 0x30, name: "Warm-ups since clear", bytes: 1, unit: "", decode: a },
    Pid { id: 0x31, name: "Distance since clear", bytes: 2, unit: "km", decode: ab },
    Pid {
        id: 0x32,
        name: "Evap vapor pressure",
        bytes: 2,
        unit: "Pa",
        decode: |d| {
            let v = ((a(d) as i32) << 8 | b(d) as i32) as i16;
            f64::from(v) / 4.0
        },
    },
    Pid { id: 0x33, name: "Barometric pressure", bytes: 1, unit: "kPa", decode: a },
    Pid { id: 0x3c, name: "Cat temp B1S1", bytes: 2, unit: "°C", decode: cat },
    Pid { id: 0x3d, name: "Cat temp B2S1", bytes: 2, unit: "°C", decode: cat },
    Pid { id: 0x3e, name: "Cat temp B1S2", bytes: 2, unit: "°C", decode: cat },
    Pid { id: 0x3f, name: "Cat temp B2S2", bytes: 2, unit: "°C", decode: cat },
    Pid { id: 0x42, name: "Module voltage", bytes: 2, unit: "V", decode: |d| ab(d) / 1000.0 },
    Pid { id: 0x43, name: "Absolute load", bytes: 2, unit: "%", decode: |d| ab(d) * 100.0 / 255.0 },
    Pid { id: 0x44, name: "Commanded λ", bytes: 2, unit: "", decode: |d| ab(d) / 32768.0 },
    Pid { id: 0x45, name: "Rel. throttle", bytes: 1, unit: "%", decode: pct },
    Pid { id: 0x46, name: "Ambient air temp", bytes: 1, unit: "°C", decode: |d| a(d) - 40.0 },
    Pid { id: 0x47, name: "Abs throttle B", bytes: 1, unit: "%", decode: pct },
    Pid { id: 0x48, name: "Abs throttle C", bytes: 1, unit: "%", decode: pct },
    Pid { id: 0x49, name: "Accel pedal D", bytes: 1, unit: "%", decode: pct },
    Pid { id: 0x4a, name: "Accel pedal E", bytes: 1, unit: "%", decode: pct },
    Pid { id: 0x4b, name: "Accel pedal F", bytes: 1, unit: "%", decode: pct },
    Pid { id: 0x4c, name: "Commanded throttle", bytes: 1, unit: "%", decode: pct },
    Pid { id: 0x4d, name: "Time with MIL", bytes: 2, unit: "min", decode: ab },
    Pid { id: 0x4e, name: "Time since clear", bytes: 2, unit: "min", decode: ab },
    Pid { id: 0x51, name: "Fuel type", bytes: 1, unit: "", decode: a },
    Pid { id: 0x5c, name: "Oil temp", bytes: 1, unit: "°C", decode: |d| a(d) - 40.0 },
];

/// Look up a PID's definition.
pub fn lookup(id: u8) -> Option<&'static Pid> {
    PIDS.iter().find(|p| p.id == id)
}

/// What a PID measures, for the PIDs whose decoded value is one of Patina's quantities in
/// that quantity's canonical unit: how a table axis that names its quantity (`engine_speed`)
/// finds the live reading that indexes it. One PID per quantity; where J1979 has several
/// (three pedal sensors, two temperatures), none or the first.
pub fn quantity(id: u8) -> Option<Quantity> {
    Some(match id {
        0x04 => Quantity::EngineLoad,
        0x0b => Quantity::ManifoldPressure,
        0x0c => Quantity::EngineSpeed,
        0x0d => Quantity::VehicleSpeed,
        0x0e => Quantity::SparkAdvance,
        0x10 => Quantity::AirFlow,
        0x11 => Quantity::ThrottleAngle,
        0x42 => Quantity::Voltage,
        0x44 => Quantity::Lambda,
        0x49 => Quantity::PedalPosition,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tagged PID decodes into its quantity's canonical unit (the symbols differ only where
    /// J1979 writes the unit differently: "°" for spark advance, none for λ).
    #[test]
    fn tagged_pids_read_in_the_canonical_unit() {
        for id in 0..=0xff {
            let Some(q) = quantity(id) else { continue };
            let pid = lookup(id).unwrap_or_else(|| panic!("PID {id:02X} is tagged but not in the catalog"));
            let symbol = q.canonical().symbol;
            assert!(pid.unit == symbol || matches!(id, 0x0e | 0x44), "PID {id:02X}: {} is not {symbol}", pid.unit);
        }
    }
}
