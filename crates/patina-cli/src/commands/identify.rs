//! `patina identify`: which modules are on a vehicle, and the software each says it runs.

use patina_engine::Args;
use std::process::ExitCode;

use patina_obd::{Addressing, Obd, VehicleInfo};

use crate::{fail, registry, usage_error};

pub(crate) fn cmd_identify(args: &[String]) -> ExitCode {
    let (mut uri, mut vin) = (None, false);
    let mut args = Args::new(args);
    while let Some(a) = args.next() {
        match a {
            "--vin" => vin = true,
            u if uri.is_none() && !u.starts_with("--") => uri = Some(u),
            other => return usage_error(&format!("unexpected '{other}'")),
        }
    }
    let Some(uri) = uri else { return usage_error("give the channel: e.g. slcan:COM5?mode=normal") };
    let mut obd = match registry().open_can(uri) {
        Ok(ch) => Obd::new(ch),
        Err(e) => return fail(format!("could not open {uri}: {e}")),
    };
    let code = match obd.detect_modules() {
        Ok(found) if found.is_empty() => fail("no module answers OBD-II on this channel (is the key on?)"),
        Ok(found) => {
            if obd.addressing() == Addressing::Extended {
                println!("29-bit addressing");
            }
            for m in found {
                obd.set_target(Some(m));
                print!("{}", describe(&m.to_string(), &obd.identity(vin)));
            }
            ExitCode::SUCCESS
        }
        Err(e) => fail(e),
    };
    let _ = obd.close();
    code
}

/// One module's lines. The calibration IDs and verification numbers are listed in the order the
/// module gives them, not paired: a module may give fewer of one than of the other.
fn describe(module: &str, v: &VehicleInfo) -> String {
    let name = if v.ecu_name.is_empty() { "(no name)" } else { &v.ecu_name };
    let mut out = format!("{module}  {name}\n");
    let mut line = |what: &str, value: &str| {
        if !value.is_empty() {
            out.push_str(&format!("     {what:<22}{value}\n"));
        }
    };
    line("VIN", &v.vin);
    line("calibration IDs", &v.cal_ids.join(", "));
    line("verification numbers", &v.cvns.join(", "));
    if v.ecu_name.is_empty() && v.vin.is_empty() && v.cal_ids.is_empty() && v.cvns.is_empty() {
        out.push_str("     answers OBD-II, but gives no identification (mode 09)\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_module_is_described_by_what_it_gives() {
        let v = VehicleInfo { cal_ids: vec!["A1".into(), "B2".into()], cvns: vec!["0000BEEF".into()], ecu_name: "ECM".into(), ..Default::default() };
        let t = describe("7E8", &v);
        assert!(t.contains("7E8  ECM") && t.contains("A1, B2") && t.contains("0000BEEF") && !t.contains("VIN"), "{t}");
        assert!(describe("7E9", &VehicleInfo::default()).contains("gives no identification"));
    }
}
