//! The torque converter between an engine and a gearbox's turbine, from the transmission
//! definition's `[converter]` (`patina_defs::Converter`, or the simulator's generic one) [I].
//!
//! Every model that couples an engine to an automatic gearbox uses these: the emulated
//! controller's drivetrain (`patina-re`), the virtual car's transmission node
//! (`patina-virtual`) and this crate's [`crate::Simulation`].

use patina_defs::Converter;

/// The converter alone between the engine (`engine_rpm`) and the turbine: (torque on the
/// engine, torque on the turbine), N·m, negative when the turbine drives the engine. Its
/// capacity, (rpm / K)², holds up to the coupling point and falls to nothing as the turbine
/// catches the engine.
pub fn torque(c: &Converter, engine_rpm: f64, turbine_rpm: f64) -> (f64, f64) {
    let ne = engine_rpm.max(0.0);
    let n = ne.max(turbine_rpm);
    if n < 1.0 {
        return (0.0, 0.0);
    }
    let sr = if ne > 1.0 { turbine_rpm / ne } else { 2.0 };
    let cp = c.coupling_speed_ratio;
    let pump = (n / c.k_factor).powi(2) * ((1.0 - sr) / (1.0 - cp)).clamp(-1.0, 1.0);
    let tr = if sr < cp { c.stall_torque_ratio - (c.stall_torque_ratio - 1.0) * sr / cp } else { 1.0 };
    (pump, if pump > 0.0 { pump * tr } else { pump })
}

/// The lock-up clutch applied by `apply` (0–1): the torque it carries across a slip of
/// `engine_rpm − turbine_rpm`, N·m.
pub fn lockup(c: &Converter, engine_rpm: f64, turbine_rpm: f64, apply: f64) -> f64 {
    let cap = c.lockup_max_nm * apply.clamp(0.0, 1.0);
    (c.lockup_nm_per_rpm * (engine_rpm - turbine_rpm)).clamp(-cap, cap)
}

/// Where an engine making `engine_nm` settles against the open converter with the turbine at
/// `turbine_rpm`: (engine rpm, torque on the turbine, N·m). For a model that takes the engine
/// speed as following the load (no crank inertia). An engine making no torque, or the turbine
/// driving it, turns with the turbine.
pub fn balance(c: &Converter, engine_nm: f64, turbine_rpm: f64) -> (f64, f64) {
    let turbine_rpm = turbine_rpm.max(0.0);
    if engine_nm <= 0.0 {
        return (turbine_rpm, engine_nm);
    }
    // The pump's torque rises with engine speed at a given turbine speed: bisect for the
    // speed at which it takes the engine's.
    // Past the coupling point and its capacity, the pump takes more than the engine makes.
    let (mut lo, mut hi) = (turbine_rpm, (turbine_rpm / c.coupling_speed_ratio).max(c.k_factor * engine_nm.sqrt()) * 1.5 + 1.0);
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        if torque(c, mid, turbine_rpm).0 < engine_nm {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let ne = 0.5 * (lo + hi);
    (ne, torque(c, ne, turbine_rpm).1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stalled_converter_takes_its_capacity_and_multiplies_it() {
        let c = Converter::default();
        // Stalled (turbine still): (n / K)² at full capacity, times the stall ratio.
        let (pump, turbine) = torque(&c, 2.0 * c.k_factor, 0.0);
        assert!((pump - 4.0).abs() < 1e-9 && (turbine - 4.0 * c.stall_torque_ratio).abs() < 1e-9);
        // At the coupling point it still takes all of its capacity, and no longer multiplies.
        let ne = 2000.0;
        let (pump, turbine) = torque(&c, ne, ne * c.coupling_speed_ratio);
        assert!((pump - (ne / c.k_factor).powi(2)).abs() < 1e-9 && (turbine - pump).abs() < 1e-9);
        // Turbine and engine together: nothing.
        assert_eq!(torque(&c, ne, ne).0, 0.0);
    }

    #[test]
    fn the_balance_takes_the_engines_torque_above_the_turbine() {
        let c = Converter::default();
        let (ne, turbine_nm) = balance(&c, 250.0, 0.0);
        assert!((torque(&c, ne, 0.0).0 - 250.0).abs() < 0.01);
        assert!((turbine_nm - 250.0 * c.stall_torque_ratio).abs() < 0.1);
        assert!(ne > 2000.0 && ne < 2500.0, "stall {ne}");
        let (ne, _) = balance(&c, 100.0, 1500.0);
        assert!(ne > 1500.0);
        assert_eq!(balance(&c, -20.0, 1500.0), (1500.0, -20.0));
    }

    #[test]
    fn lockup_is_limited_by_its_apply() {
        let c = Converter::default();
        assert_eq!(lockup(&c, 2000.0, 1990.0, 1.0), c.lockup_nm_per_rpm * 10.0);
        assert_eq!(lockup(&c, 3000.0, 1000.0, 0.5), c.lockup_max_nm * 0.5);
        assert_eq!(lockup(&c, 3000.0, 1000.0, 0.0), 0.0);
    }
}
