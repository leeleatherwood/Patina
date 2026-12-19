//! What each analog input of a controller is, learned by running the image on its rig and
//! asking it: one input at a time is set low and high (every position of the board's analog
//! multiplexer at once, then each position alone where the board has one), and the OBD-II
//! mode 01 PIDs whose answers follow are what the controller reads there; each is then read
//! across the input's range, its curve as the controller sees it. The controller as the
//! instrument for its own wiring: generic over CPUs and buses, like [`crate::pidmap`].

use std::collections::BTreeSet;

use patina_transport::Network;

use crate::UnpacedCar;
use crate::pidmap::{Asker, STATUS, supported_pids};

/// Emulated ms an input is held before the PIDs are asked: the controller's filtering of its
/// readings settles.
const SETTLE_MS: f64 = 500.0;
/// The two levels an input is set at to see what follows it, volts.
const PROBE_V: [f64; 2] = [1.0, 4.0];
/// The levels a followed input is read at, volts.
const CURVE_V: [f64; 9] = [0.25, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 4.0, 4.75];

/// A 10-bit reading of `volts` on a 5 V converter.
fn reading(volts: f64) -> u16 {
    (volts / 5.0 * 1023.0).round().clamp(0.0, 1023.0) as u16
}

/// An analog input: a channel, at a position of the board's multiplexer or plain.
pub type At = (usize, Option<u32>);

#[derive(Debug, Clone)]
pub struct InputMap {
    pub network: Network,
    pub supported: BTreeSet<u8>,
    /// The analog inputs behind the board's multiplexer, and its positions.
    pub multiplexed: Vec<usize>,
    pub positions: u32,
    /// The PIDs asked at each level.
    pub asked: Vec<u8>,
    /// PIDs whose answer wanders with nothing set, and how far (its first two bytes): each
    /// follows an input only when the input moves it four times as far.
    pub unsteady: Vec<(u8, i64)>,
    /// The inputs some PID follows.
    pub inputs: Vec<Input>,
    /// The inputs no PID follows.
    pub quiet: Vec<At>,
    /// Inputs the board wires back from a port output (they read the port): not set.
    pub looped: Vec<usize>,
    /// Fresh cars started because the controller stopped answering.
    pub restarts: usize,
}

#[derive(Debug, Clone)]
pub struct Input {
    pub channel: usize,
    pub position: Option<u32>,
    pub pids: Vec<Follows>,
}

/// A PID that follows an input: its answer at each level, (volts, answer bytes).
#[derive(Debug, Clone)]
pub struct Follows {
    pub pid: u8,
    pub points: Vec<(f64, Vec<u8>)>,
}

/// Sweep `channels` (default every analog input the chip has), asking `pids` (default every
/// supported one but the support maps and the status PIDs).
pub fn map<'a>(make: impl Fn() -> Result<UnpacedCar, String> + 'a, channels: Option<Vec<usize>>, pids: Option<Vec<u8>>) -> Result<InputMap, String> {
    let bench = make()?;
    let network = bench.network();
    let j1850 = network == Network::J1850Vpw;
    if !j1850 && network != Network::HsCan {
        return Err(format!("PIDs are asked over CAN or J1850 VPW; this controller is on {network:?}"));
    }
    let mut k = Asker { bench, j1850, make: Box::new(make), restarts: 0 };
    let supported = supported_pids(&mut k)?;
    let wanted: Vec<u8> = pids.unwrap_or_else(|| supported.iter().copied().filter(|p| p % 0x20 != 0 && !STATUS.contains(p)).collect());
    let (inputs, multiplexed) = k.bench.board().map_or((0, Vec::new()), |b| (b.analog_inputs(), b.mux_channels()));
    let positions = multiplexed.first().and_then(|&c| k.bench.board().map(|b| b.mux_positions(c))).unwrap_or(0);
    // How far each answer wanders by itself on a fresh controller over the time one level
    // test takes (a filtered temperature still converging, a counter, a toggling status):
    // such a PID follows an input only when the input moves it four times as far.
    let mut samples = vec![ask_all(&mut k, &wanted)];
    for _ in 0..3 {
        k.bench.run_for(SETTLE_MS);
        samples.push(ask_all(&mut k, &wanted));
    }
    let spread: Vec<Option<i64>> = (0..wanted.len())
        .map(|i| {
            let v: Option<Vec<i64>> = samples.iter().map(|s| s[i].as_deref().map(raw)).collect();
            v.map(|v| v.iter().max().unwrap_or(&0) - v.iter().min().unwrap_or(&0))
        })
        .collect();
    let asked: Vec<u8> = wanted.iter().zip(&spread).filter(|(_, s)| s.is_some()).map(|(p, _)| *p).collect();
    let spread: Vec<i64> = spread.into_iter().flatten().collect();
    let unsteady: Vec<(u8, i64)> = asked.iter().zip(&spread).filter(|(_, s)| **s > 0).map(|(p, s)| (*p, *s)).collect();
    let mut out = InputMap { network, supported, multiplexed: multiplexed.clone(), positions, asked: asked.clone(), unsteady, inputs: Vec::new(), quiet: Vec::new(), looped: Vec::new(), restarts: 0 };
    for ch in channels.unwrap_or_else(|| (0..inputs).collect()) {
        if ch >= inputs {
            return Err(format!("analog input {ch}: the chip has {inputs} (0-{})", inputs.saturating_sub(1)));
        }
        if k.bench.board().is_some_and(|b| b.analog_looped(ch)) {
            out.looped.push(ch);
            continue;
        }
        // A fresh controller for every input, every position and every curve: a fault an
        // earlier setting's extremes set (a sensor out of range, two that disagree) changes
        // what it reports for the rest of the run, in limp-home values that follow nothing.
        k.bench = (k.make)()?;
        // The whole channel, whatever the multiplexer selects.
        let positions = if multiplexed.contains(&ch) { positions } else { 0 };
        let whole: Vec<At> = std::iter::once(None).chain((0..positions).map(Some)).map(|p| (ch, p)).collect();
        let (low, high) = levels(&mut k, &whole, &asked);
        let moved: Vec<usize> = (0..asked.len())
            .filter(|&i| match (&low[i], &high[i]) {
                (Some(l), Some(h)) if spread[i] == 0 => l != h,
                (Some(l), Some(h)) => (raw(h) - raw(l)).abs() > 4 * spread[i],
                _ => false,
            })
            .collect();
        if moved.is_empty() {
            out.quiet.push((ch, None));
            continue;
        }
        // Behind a multiplexer, a reading is at the position that, set alone, moves it as far
        // as the whole channel does; set alone, any other position changes only the samples
        // taken there, an input the controller reads plain only now and then.
        let mut plain: Vec<usize> = moved;
        for p in 0..positions {
            let at = [(ch, Some(p))];
            let pids: Vec<u8> = plain.iter().map(|&i| asked[i]).collect();
            k.bench = (k.make)()?;
            let (pl, ph) = levels(&mut k, &at, &pids);
            let here: Vec<usize> = plain
                .iter()
                .enumerate()
                .filter(|&(j, &i)| match (&pl[j], &ph[j], &low[i], &high[i]) {
                    (Some(a), Some(b), Some(l), Some(h)) if spread[i] == 0 => a == l && b == h,
                    (Some(a), Some(b), Some(l), Some(h)) => {
                        let (d, whole) = (raw(b) - raw(a), raw(h) - raw(l));
                        d.signum() == whole.signum() && (d - whole).abs() * 4 <= whole.abs()
                    }
                    _ => false,
                })
                .map(|(_, &i)| i)
                .collect();
            if !here.is_empty() {
                plain.retain(|i| !here.contains(i));
                let pids: Vec<u8> = here.iter().map(|&i| asked[i]).collect();
                k.bench = (k.make)()?;
                out.inputs.push(Input { channel: ch, position: Some(p), pids: curves(&mut k, &at, &pids) });
            }
        }
        if !plain.is_empty() {
            let pids: Vec<u8> = plain.iter().map(|&i| asked[i]).collect();
            k.bench = (k.make)()?;
            out.inputs.push(Input { channel: ch, position: None, pids: curves(&mut k, &whole, &pids) });
        }
    }
    out.restarts = k.restarts;
    Ok(out)
}

/// An answer's first two bytes as a number: what moves when the quantity does.
fn raw(a: &[u8]) -> i64 {
    a.iter().take(2).fold(0i64, |v, b| v << 8 | i64::from(*b))
}

fn ask_all(k: &mut Asker<'_>, pids: &[u8]) -> Vec<Option<Vec<u8>>> {
    pids.iter().map(|p| k.ask(*p)).collect()
}

/// Set `inputs` to `volts`, let the controller settle, and ask `pids`.
fn at_level(k: &mut Asker<'_>, inputs: &[At], volts: f64, pids: &[u8]) -> Vec<Option<Vec<u8>>> {
    for (ch, p) in inputs {
        k.bench.set_analog(*ch, *p, Some(reading(volts)));
    }
    k.bench.run_for(SETTLE_MS);
    ask_all(k, pids)
}

fn release(k: &mut Asker<'_>, inputs: &[At]) {
    for (ch, p) in inputs {
        k.bench.set_analog(*ch, *p, None);
    }
    k.bench.run_for(SETTLE_MS);
}

/// The answers to `pids` with `inputs` low, then high.
#[allow(clippy::type_complexity)]
fn levels(k: &mut Asker<'_>, inputs: &[At], pids: &[u8]) -> (Vec<Option<Vec<u8>>>, Vec<Option<Vec<u8>>>) {
    let low = at_level(k, inputs, PROBE_V[0], pids);
    let high = at_level(k, inputs, PROBE_V[1], pids);
    release(k, inputs);
    (low, high)
}

/// Each of `pids` read with `inputs` across their range.
fn curves(k: &mut Asker<'_>, inputs: &[At], pids: &[u8]) -> Vec<Follows> {
    let mut out: Vec<Follows> = pids.iter().map(|p| Follows { pid: *p, points: Vec::new() }).collect();
    for v in CURVE_V {
        for (f, a) in out.iter_mut().zip(at_level(k, inputs, v, pids)) {
            if let Some(a) = a {
                f.points.push((v, a));
            }
        }
    }
    release(k, inputs);
    out
}
