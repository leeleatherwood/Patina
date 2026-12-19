//! A crank wheel turning past a CPU32 board's crank decoder, seen as the firmware sees it: the
//! decoder's registers and interrupt, and the TPU channel that times the teeth.
//!
//! On the GM P59 the crank signal is decoded outside the CPU (the ASIC on chip select 1): every
//! few teeth it raises an interrupt (the cylinder reference) and holds the last tooth's period
//! in a register, while a TPU channel keeps the time and period of each tooth in its parameter
//! RAM. This model produces those, from an engine speed, without modelling the decoder's
//! insides; where the registers are and what clocks them is data ([`CrankSpec`]).

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use crate::cpu32::mc68336::{Mc68336, PortPin, QspiDevice, Registers};
use crate::sh::emu::{Device, Irq};

/// A register the decoder holds a tooth period in, counting at `hz`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PeriodRegister {
    pub address: u32,
    pub hz: f64,
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub note: String,
}

/// The reference interrupt: its level (an autovector unless `vector` is given) and the write
/// that acknowledges it (any of `ack_mask`'s bits written to `ack_address`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reference {
    /// Teeth between references.
    pub every: u32,
    /// The tooth (counted from tooth 0, at crank angle 0) the first reference comes on.
    #[serde(default)]
    pub tooth: u32,
    pub level: u8,
    #[serde(default)]
    pub vector: u8,
    pub ack_address: u32,
    ack_mask: u16,
    /// A TPU channel the reference also reaches: its interrupt flag is raised at each.
    #[serde(default)]
    pub tpu_channel: Option<usize>,
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub note: String,
}

/// A TPU channel the teeth are timed on: the parameter words given the time (TCR1) of the
/// last tooth and its period in TCR1 ticks.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToothChannel {
    pub channel: usize,
    pub time_word: usize,
    period_word: usize,
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub note: String,
}

/// A register bit that reads the cam's level.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LevelRegister {
    pub address: u32,
    pub mask: u16,
    /// Teeth late: the level as it was this many teeth ago (a latch). Several bits of one
    /// register can each have their own.
    #[serde(default)]
    pub lag: u32,
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub note: String,
}

/// A 16-bit register that counts the cam's edges of one direction (an input-capture
/// channel's edge counter).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EdgeCounter {
    pub address: u32,
    /// Rising edges (else falling).
    pub rising: bool,
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub note: String,
}

/// A TPU channel the cam is wired to: its pin level shows in `level_mask` of parameter word
/// `level_word`, and it interrupts on the cam's first rising edge.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CamChannel {
    pub channel: usize,
    level_word: usize,
    level_mask: u16,
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub note: String,
}

/// The cam: one turn per two of the crank, high for `high` teeth from tooth `rise` of the
/// two-turn cycle (crank teeth counted from 0 at the start of the first turn). With an engine
/// definition both come from its cam wheel ([`crate::cpu32::board::Board32::fit_engine`]).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CamSpec {
    #[serde(default)]
    pub rise: u32,
    #[serde(default)]
    pub high: u32,
    #[serde(default)]
    pub levels: Vec<LevelRegister>,
    /// Registers counting its edges.
    #[serde(default)]
    pub counters: Vec<EdgeCounter>,
    #[serde(default)]
    pub tpu: Option<CamChannel>,
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub note: String,
}

/// A serial (QSPI) chip that knows the crank's tooth within the turn: asked `command`, it
/// answers the tooth (0 to teeth − 1) shifted left by `shift`; anything else (a transfer of
/// another length than `bits`, if given) it answers 0.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PositionChip {
    /// The QSPI chip select pattern (PCS3–0) it answers to.
    pub pcs: u8,
    /// Its chip select pin on port C, if it has one.
    #[serde(default)]
    pub port_c: Option<PortPin>,
    pub command: u16,
    pub shift: u8,
    /// The length of the question, bits.
    #[serde(default)]
    pub bits: Option<u8>,
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub note: String,
}

/// What the board fires at each reference, from an external chip's registers: the injector
/// pulse of the cylinder whose reference it is and its spark. Which cylinder that is, and
/// where its top dead centre lies, is the engine's ([`Crank::firing_order`], [`Crank::tdc`]).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputsSpec {
    /// The external chip holding the registers.
    pub chip: String,
    /// Injector pulse widths, one word per cylinder index (0 = the first in the firing
    /// order), in ticks of `injector_hz`.
    pub injectors: u32,
    injector_hz: f64,
    /// A register the chip adds to every pulse it fires, in the same ticks (the controller's
    /// injector offset for the supply voltage). Absent: the words are the whole pulse.
    #[serde(default)]
    injector_offset: Option<u32>,
    /// The spark: a word, the angle after the reference in 1/256 of a tooth, plus
    /// `spark_offset`.
    pub spark: u32,
    #[serde(default)]
    spark_offset: i32,
    /// When the injector fires: the end of injection, crank degrees before the cylinder's
    /// next compression TDC (0–720), its word read then — the firmware's latest pulse for
    /// it. Without it the pulse read at the reference goes into the port at once, for the
    /// next cycle (a whole cycle late in a transient).
    #[serde(default)]
    pub injection_btdc: Option<f64>,
    /// The end of injection as the controller sets it on the chip, in place of
    /// `injection_btdc` once it is written: whole and 1/256 parts in two registers, in units
    /// of `degrees`, before the cylinder's top dead centre.
    #[serde(default)]
    injection_end: Option<InjectionEnd>,
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub note: String,
}

/// Where the controller writes its end-of-injection angle ([`OutputsSpec::injection_end`]).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct InjectionEnd {
    /// The register holding the whole units (its low byte).
    pub whole: u32,
    /// The register holding the 1/256 parts (its low byte).
    pub fraction: u32,
    /// Crank degrees in a unit.
    pub degrees: f64,
}

/// The pulse the chip fires for cylinder `index`, ticks: its word, plus the offset when there
/// is one (no pulse stays none).
fn pulse_ticks(o: &OutputsSpec, chip: &Registers, index: u8) -> f64 {
    let width = chip.word(o.injectors + 2 * u32::from(index));
    if width == 0 {
        return 0.0;
    }
    f64::from(width) + o.injector_offset.map_or(0.0, |r| f64::from(chip.word(r)))
}

/// One cylinder's event as the board fires it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Firing {
    /// Emulated seconds.
    pub at: f64,
    /// The cylinder index (firing order position) and its number.
    pub index: u8,
    pub cylinder: u8,
    /// The injector pulse, ms (0: none).
    pub injector_ms: f64,
    /// The spark: crank degrees after the reference, and so before top dead centre.
    pub spark_after: f64,
    pub spark_btdc: f64,
}

/// The crank decoder as the board's data describes it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrankSpec {
    /// Teeth on the wheel, evenly spaced on the edge the decoder times (with an engine
    /// definition, its crank wheel's).
    #[serde(default)]
    pub teeth: u32,
    pub period: PeriodRegister,
    pub reference: Reference,
    #[serde(default)]
    pub tpu: Option<ToothChannel>,
    #[serde(default)]
    pub cam: Option<CamSpec>,
    #[serde(default)]
    pub position: Option<PositionChip>,
    #[serde(default)]
    pub outputs: Option<OutputsSpec>,
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub note: String,
}

/// The position chip on the QSPI: answers from the crank's tooth, shared with [`Crank`].
pub struct PositionSpi {
    pub spec: PositionChip,
    tooth: Rc<Cell<u32>>,
    /// Questions asked, and answered with the tooth.
    pub asked: u64,
}

impl QspiDevice for PositionSpi {
    fn selected(&self, pcs: u8, port_c: u8) -> bool {
        pcs & 15 == self.spec.pcs & 15 && self.spec.port_c.is_none_or(|p| p.selects(port_c))
    }

    fn transfer(&mut self, tx: u16, bits: u8, _cycle: u64) -> u16 {
        let mask = if bits >= 16 { 0xffff } else { (1u16 << bits) - 1 };
        if tx & mask == self.spec.command & mask && self.spec.bits.is_none_or(|b| b == bits) {
            self.asked += 1;
            (self.tooth.get() as u16) << self.spec.shift
        } else {
            0
        }
    }
}

/// The crank turning at a set speed (as on a motoring dyno), and the decoder's state.
pub struct Crank {
    pub spec: CrankSpec,
    chip: Rc<RefCell<Mc68336>>,
    ips: f64,
    /// Engine speed, rpm; set it between runs. 0 stops the wheel.
    pub rpm: f64,
    /// Teeth passed since start.
    pub teeth: u64,
    /// References raised.
    pub references: u64,
    /// The cycle of the next tooth (None: stopped).
    next: Option<f64>,
    period: u16,
    pending: bool,
    /// The speed `next` was scheduled at.
    scheduled_rpm: f64,
    /// The tooth within the turn, for the position chip.
    tooth: Rc<Cell<u32>>,
    /// The cam's level, and whether its first rising edge has come.
    cam_high: bool,
    cam_seen: bool,
    /// The cam's rising and falling edges so far.
    cam_rises: u16,
    cam_falls: u16,
    /// The chip the outputs are read from ([`OutputsSpec::chip`]), attached by the board.
    pub outputs_chip: Option<Rc<RefCell<Registers>>>,
    /// The engine's cylinders in firing order and cylinder `firing_order[0]`'s compression
    /// top dead centre, crank degrees from tooth 0 (0..720): which cylinder a reference is
    /// for. Empty: no firings are read.
    pub firing_order: Vec<u8>,
    pub tdc: f64,
    /// The last `MAX_FIRINGS` events fired, and how many there have been.
    pub firings: VecDeque<Firing>,
    pub fired: u64,
}

/// How many firings a crank keeps.
const MAX_FIRINGS: usize = 20_000;

impl Crank {
    pub fn new(spec: CrankSpec, chip: Rc<RefCell<Mc68336>>, ips: f64) -> Crank {
        Crank {
            spec,
            chip,
            ips,
            rpm: 0.0,
            teeth: 0,
            references: 0,
            next: None,
            period: 0xffff,
            pending: false,
            scheduled_rpm: 0.0,
            tooth: Rc::new(Cell::new(0)),
            cam_high: false,
            cam_seen: false,
            cam_rises: 0,
            cam_falls: 0,
            outputs_chip: None,
            firing_order: Vec::new(),
            tdc: 0.0,
            firings: VecDeque::new(),
            fired: 0,
        }
    }

    /// The position chip, if the board has one: add it to the chip's QSPI.
    pub fn position_spi(&self) -> Option<PositionSpi> {
        self.spec.position.clone().map(|spec| PositionSpi { spec, tooth: self.tooth.clone(), asked: 0 })
    }

    /// The outputs at a reference: the cylinder whose reference it is (by the wheel and cam,
    /// as the firmware places it) gets its injector pulse and its spark.
    fn fire(&mut self, at: f64) {
        let (Some(o), Some(chip)) = (&self.spec.outputs, &self.outputs_chip) else {
            return;
        };
        let n = self.firing_order.len();
        if n == 0 {
            return;
        }
        let cycle = 2 * u64::from(self.spec.teeth);
        let t = (self.teeth + cycle - u64::from(self.spec.reference.tooth)) % cycle;
        let index = ((t / u64::from(self.spec.reference.every.max(1))) % n as u64) as u8;
        // The cylinder whose compression TDC comes next after the reference's angle.
        let tooth_deg = 360.0 / f64::from(self.spec.teeth);
        let a = (self.teeth % cycle) as f64 * tooth_deg;
        let (k, to_tdc) =
            (0..n).map(|k| (k, (self.tdc + 720.0 * k as f64 / n as f64 - a).rem_euclid(720.0))).min_by(|x, y| x.1.total_cmp(&y.1)).unwrap_or((0, 0.0));
        let c = chip.borrow();
        let width = pulse_ticks(o, &c, index);
        let after = (f64::from(c.word(o.spark)) + f64::from(o.spark_offset)) / 256.0 * tooth_deg;
        if self.firings.len() == MAX_FIRINGS {
            self.firings.pop_front();
        }
        self.fired += 1;
        self.firings.push_back(Firing {
            at,
            index,
            cylinder: self.firing_order[k],
            injector_ms: width / o.injector_hz * 1000.0,
            spark_after: after,
            spark_btdc: to_tdc - after,
        });
    }

    /// When the injectors fire, the end of injection in crank degrees before the cylinder's
    /// next top dead centre: the angle the controller wrote to the chip (once it has), else
    /// the outputs' fixed one; none when the pulse goes in at the reference.
    pub fn injection_btdc(&self) -> Option<f64> {
        let o = self.spec.outputs.as_ref()?;
        if let (Some(end), Some(chip)) = (&o.injection_end, &self.outputs_chip) {
            let c = chip.borrow();
            let (whole, part) = (c.word(end.whole) & 0xff, c.word(end.fraction) & 0xff);
            if whole > 0 || part > 0 {
                return Some((f64::from(whole) + f64::from(part) / 256.0) * end.degrees);
            }
        }
        o.injection_btdc
    }

    /// The injector pulse the chip holds now for cylinder `index` (firing order position), ms.
    pub fn injector_ms(&self, index: u8) -> f64 {
        let (Some(o), Some(chip)) = (&self.spec.outputs, &self.outputs_chip) else {
            return 0.0;
        };
        pulse_ticks(o, &chip.borrow(), index) / o.injector_hz * 1000.0
    }

    /// Change the speed at `cycle`: the wheel up to then turned at the old one, and the tooth
    /// under way finishes at the new.
    pub fn set_rpm(&mut self, rpm: f64, cycle: u64) {
        self.advance(cycle);
        let rpm = rpm.max(0.0);
        match self.next {
            Some(n) if self.rpm > 0.0 && rpm > 0.0 => {
                let c = cycle as f64;
                self.next = Some(c + (n - c).max(0.0) * self.rpm / rpm);
                self.scheduled_rpm = rpm;
            }
            Some(_) if rpm == 0.0 => {
                self.next = None;
                self.scheduled_rpm = 0.0;
            }
            _ => {}
        }
        self.rpm = rpm;
    }

    /// The cam's level at tooth `t` of the two-turn cycle.
    fn cam_at(&self, t: u64) -> bool {
        self.spec.cam.as_ref().is_some_and(|c| {
            let cycle = 2 * u64::from(self.spec.teeth);
            (t + cycle - u64::from(c.rise) % cycle) % cycle < u64::from(c.high)
        })
    }

    /// Crank degrees turned (tooth resolution).
    pub fn angle(&self) -> f64 {
        (self.teeth % u64::from(self.spec.teeth)) as f64 * 360.0 / f64::from(self.spec.teeth)
    }

    fn tooth_cycles(&self) -> Option<f64> {
        (self.rpm > 0.0).then(|| self.ips * 60.0 / (self.rpm * f64::from(self.spec.teeth)))
    }

    /// Bring the wheel up to `cycle`: each tooth passed sets the period register and the TPU
    /// channel's words, and every `reference.every` teeth raises the reference.
    fn advance(&mut self, cycle: u64) {
        if self.rpm == self.scheduled_rpm && self.next.is_none_or(|n| (cycle as f64) < n) && (self.rpm > 0.0) == self.next.is_some() {
            return;
        }
        self.scheduled_rpm = self.rpm;
        let Some(per) = self.tooth_cycles() else {
            self.next = None;
            return;
        };
        let mut next = self.next.unwrap_or(cycle as f64 + per);
        while next <= cycle as f64 {
            self.teeth += 1;
            self.tooth.set((self.teeth % u64::from(self.spec.teeth)) as u32);
            let high = self.cam_at(self.teeth);
            if let Some(cam) = &self.spec.cam {
                if let Some(t) = &cam.tpu {
                    let mut c = self.chip.borrow_mut();
                    if let Some(w) = c.tpu.params.get_mut(t.channel) {
                        let v = &mut w[t.level_word & 7];
                        *v = if high { *v | t.level_mask } else { *v & !t.level_mask };
                    }
                    // A rising edge: low on the tooth before (not merely high when the wheel starts).
                    if high && !self.cam_at(self.teeth - 1) && !self.cam_seen {
                        self.cam_seen = true;
                        c.tpu.regs[0x10] |= 1 << (t.channel & 15);
                    }
                }
            }
            if self.teeth > 1 && high != self.cam_at(self.teeth - 1) {
                if high {
                    self.cam_rises = self.cam_rises.wrapping_add(1);
                } else {
                    self.cam_falls = self.cam_falls.wrapping_add(1);
                }
            }
            self.cam_high = high;
            let secs = per / self.ips;
            self.period = (secs * self.spec.period.hz).round().min(65535.0) as u16;
            if let Some(t) = &self.spec.tpu {
                let mut c = self.chip.borrow_mut();
                let tcr1 = c.tcr1_at(next as u64);
                let ticks = (per / c.cycles_per_tcr1()).round().min(65535.0) as u16;
                if let Some(w) = c.tpu.params.get_mut(t.channel) {
                    w[t.time_word & 7] = tcr1;
                    w[t.period_word & 7] = ticks;
                }
            }
            let r = &self.spec.reference;
            if r.every > 0 && (self.teeth + u64::from(r.every) - u64::from(r.tooth % r.every)) % u64::from(r.every) == 0 {
                self.pending = true;
                self.references += 1;
                if let Some(ch) = r.tpu_channel {
                    self.chip.borrow_mut().tpu.regs[0x10] |= 1 << (ch & 15);
                }
                self.fire(next / self.ips);
            }
            next += per;
        }
        self.next = Some(next);
    }
}

impl Device for Crank {
    fn holds(&self, addr: u32) -> bool {
        let w = addr & !1;
        w == self.spec.period.address
            || w == self.spec.reference.ack_address
            || self.spec.cam.as_ref().is_some_and(|c| c.levels.iter().any(|l| l.address == w) || c.counters.iter().any(|k| k.address == w))
    }

    fn read(&mut self, addr: u32, size: u8, cycle: u64) -> u32 {
        self.advance(cycle);
        let a = addr & !1;
        let level = self.spec.cam.as_ref().filter(|c| c.levels.iter().any(|l| l.address == a)).map(|c| {
            c.levels.iter().filter(|l| l.address == a && self.teeth > 0 && self.cam_at(self.teeth.saturating_sub(u64::from(l.lag)))).fold(0, |m, l| m | l.mask)
        });
        let counter =
            self.spec.cam.as_ref().and_then(|c| c.counters.iter().find(|k| k.address == a)).map(|k| if k.rising { self.cam_rises } else { self.cam_falls });
        let w = if a == self.spec.period.address {
            self.period
        } else if let Some(n) = counter {
            n
        } else if let Some(l) = level {
            l
        } else if self.pending {
            self.spec.reference.ack_mask
        } else {
            0
        };
        match (size, addr & 1) {
            (1, 0) => u32::from(w >> 8),
            (1, _) => u32::from(w & 0xff),
            _ => u32::from(w),
        }
    }

    fn write(&mut self, addr: u32, size: u8, value: u32, cycle: u64) {
        self.advance(cycle);
        if addr & !1 == self.spec.reference.ack_address {
            let v = if size == 1 && addr & 1 == 0 { (value as u16) << 8 } else { value as u16 };
            if v & self.spec.reference.ack_mask != 0 {
                self.pending = false;
            }
        }
    }

    fn interrupt(&mut self, cycle: u64) -> Option<Irq> {
        self.advance(cycle);
        self.pending.then_some(Irq { vector: self.spec.reference.vector, level: self.spec.reference.level })
    }

    fn next_event(&self, _cycle: u64) -> Option<u64> {
        self.next.map(|n| n.ceil() as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu32::mc68336::NoTpu;

    fn spec() -> CrankSpec {
        CrankSpec {
            teeth: 24,
            period: PeriodRegister { address: 0xffe1cc, hz: 400_000.0, evidence: String::new(), note: String::new() },
            reference: Reference {
                every: 6,
                tooth: 0,
                level: 3,
                vector: 0,
                ack_address: 0xffe2f4,
                ack_mask: 0x1000,
                tpu_channel: None,
                evidence: String::new(),
                note: String::new(),
            },
            tpu: Some(ToothChannel { channel: 1, time_word: 1, period_word: 3, evidence: String::new(), note: String::new() }),
            cam: None,
            position: None,
            outputs: None,
            evidence: String::new(),
            note: String::new(),
        }
    }

    #[test]
    fn teeth_set_the_period_and_every_sixth_raises_the_reference() {
        let mut chip = Mc68336::new(Box::new(NoTpu));
        chip.tpu.regs[0] = 0x0010; // TCR1 = fsys / 2
        let ips = chip.ips;
        let chip = Rc::new(RefCell::new(chip));
        let mut c = Crank::new(spec(), chip.clone(), ips);
        assert_eq!(c.interrupt(1000), None);
        c.rpm = 1000.0; // a tooth every 2.5 ms
        let tooth = (ips * 0.0025) as u64;
        assert_eq!(c.interrupt(0), None);
        // Five teeth: no reference yet; the period register holds one tooth at 400 kHz.
        assert_eq!(c.interrupt(5 * tooth + 10), None);
        assert_eq!(c.read(0xffe1cc, 2, 5 * tooth + 10), 1000);
        // The TPU channel's words: one tooth in TCR1 ticks (fsys / 2).
        let ticks = (0.0025 * chip.borrow().fsys / 2.0).round() as u16;
        assert_eq!(chip.borrow().tpu.params[1][3], ticks);
        // The sixth raises the level-3 autovector until it is acknowledged.
        assert_eq!(c.interrupt(6 * tooth + 10), Some(Irq { vector: 0, level: 3 }));
        assert_eq!(c.interrupt(6 * tooth + 20), Some(Irq { vector: 0, level: 3 }));
        c.write(0xffe2f4, 2, 0x1000, 6 * tooth + 30);
        assert_eq!(c.interrupt(6 * tooth + 40), None);
        assert_eq!(c.references, 1);
        // Stopped: nothing more.
        c.rpm = 0.0;
        assert_eq!(c.interrupt(100 * tooth), None);
        assert_eq!(c.teeth, 6);
    }

    #[test]
    fn a_new_speed_finishes_the_tooth_under_way_at_it() {
        let mut chip = Mc68336::new(Box::new(NoTpu));
        chip.tpu.regs[0] = 0x0010;
        let ips = chip.ips;
        let chip = Rc::new(RefCell::new(chip));
        let mut c = Crank::new(spec(), chip, ips);
        let tooth = (ips * 0.0025) as u64; // 1000 rpm
        c.set_rpm(1000.0, 0);
        c.interrupt(1);
        // Half way through the first tooth, twice the speed: it ends a quarter tooth later.
        c.set_rpm(2000.0, tooth / 2);
        c.interrupt(tooth / 2 + tooth / 4 - 10);
        assert_eq!(c.teeth, 0);
        c.interrupt(tooth / 2 + tooth / 4 + 10);
        assert_eq!(c.teeth, 1);
        // Stopped, it stays; started again, the next tooth comes a whole tooth on.
        c.set_rpm(0.0, tooth);
        c.interrupt(100 * tooth);
        assert_eq!(c.teeth, 1);
        c.set_rpm(1000.0, 100 * tooth);
        c.interrupt(100 * tooth + 1);
        c.interrupt(101 * tooth + 10);
        assert_eq!(c.teeth, 2);
    }
}
