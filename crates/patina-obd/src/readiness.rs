//! I/M readiness monitors: decoding the bit-packed monitor-status PID (mode 01 PID 01) into
//! the MIL state, the stored-code count, and which emissions monitors are supported and have
//! completed since codes were last cleared — the "readiness" screen an emissions test checks.

/// One emissions monitor's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Monitor {
    pub name: &'static str,
    pub supported: bool,
    /// Has run to completion since codes were cleared (ready). Meaningless when unsupported.
    pub complete: bool,
}

/// The decoded monitor-status PID.
#[derive(Debug, Clone, Default)]
pub struct Readiness {
    /// Malfunction indicator lamp commanded on.
    pub mil: bool,
    /// Number of confirmed emissions-related trouble codes.
    pub dtc_count: u8,
    pub monitors: Vec<Monitor>,
}

/// The non-continuous monitors, by bit, for a spark-ignition engine (bytes C/D).
const SPARK: [&str; 8] =
    ["Catalyst", "Heated catalyst", "Evaporative system", "Secondary air system", "A/C refrigerant", "Oxygen sensor", "Oxygen sensor heater", "EGR/VVT system"];

/// The non-continuous monitors for a compression-ignition (diesel) engine.
const COMPRESSION: [&str; 8] = ["NMHC catalyst", "NOx/SCR aftertreatment", "", "Boost pressure", "", "Exhaust gas sensor", "PM filter", "EGR/VVT system"];

/// Decode the four monitor-status bytes (A B C D) of PID 01 or 41.
pub fn decode(d: &[u8]) -> Readiness {
    let a = d.first().copied().unwrap_or(0);
    let b = d.get(1).copied().unwrap_or(0);
    let c = d.get(2).copied().unwrap_or(0);
    let dd = d.get(3).copied().unwrap_or(0);

    let mut monitors = Vec::new();
    // Continuous monitors live in byte B: bits 0–2 supported, bits 4–6 incomplete (1 = not
    // complete). Bit 3 selects the ignition type for bytes C/D.
    for (i, name) in ["Misfire", "Fuel system", "Components"].into_iter().enumerate() {
        monitors.push(Monitor { name, supported: b & (1 << i) != 0, complete: b & (1 << (i + 4)) == 0 });
    }
    // Non-continuous monitors: byte C supported, byte D incomplete (1 = not complete).
    let spark = b & 0x08 == 0;
    let set = if spark { SPARK } else { COMPRESSION };
    for (i, name) in set.into_iter().enumerate() {
        if name.is_empty() {
            continue;
        }
        monitors.push(Monitor { name, supported: c & (1 << i) != 0, complete: dd & (1 << i) == 0 });
    }

    Readiness { mil: a & 0x80 != 0, dtc_count: a & 0x7f, monitors }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_monitor_status() {
        // MIL on, 2 DTCs; B=0x27: misfire+fuel+components supported, fuel not complete.
        let r = decode(&[0x82, 0x27, 0x00, 0x00]);
        assert!(r.mil);
        assert_eq!(r.dtc_count, 2);
        let fuel = r.monitors.iter().find(|m| m.name == "Fuel system").unwrap();
        assert!(fuel.supported && !fuel.complete);
        let misfire = r.monitors.iter().find(|m| m.name == "Misfire").unwrap();
        assert!(misfire.supported && misfire.complete);
        // Spark-ignition set is used when B bit 3 is clear.
        assert!(r.monitors.iter().any(|m| m.name == "Catalyst"));
    }
}
