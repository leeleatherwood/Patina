//! The SH7058's on-chip flash memory, as its reprogramming code uses it: the flash control
//! registers, the download of the chip's own program / erase routines into RAM, and those
//! routines themselves, run natively when the code calls them.
//!
//! How the chip does it (180 nm SH7055 / SH7058 family) [W: Renesas hardware manual, as
//! fenugrec's npkern drives it, `pl_flash_705x_180nm.c`; [O] the 9GC4B's loader drives the
//! same registers the same way, 0x499E]:
//!
//! - The code selects a routine (FPCS bit 0: program, FECS bit 0: erase), the RAM address to
//!   put it at (FTDAR: 0xFFFF0000 + 0x800 × TDA), writes 0xA5 to FKEY and sets FCCS bit 0
//!   (SCO). The chip copies the routine there and writes its result into the first byte
//!   (DPFR: 0 = done; bit 1 FK = wrong key, bit 2 SS = no single routine selected).
//! - Each routine is called at its base + 32 to initialise (r4 = FPEFEQ, the CPU clock in
//!   10 kHz units; r5 = FUBRA, a user branch address or 0) and at base + 16 to work: the
//!   program routine with r4 = FMPDR (128 bytes of data in RAM) and r5 = FMPAR (the flash
//!   address, a multiple of 128), the erase routine with r4 = FEBS (an erase block number).
//!   Both need FKEY = 0x5A. The result comes back in r0 (FPFR: 0 = success).
//! - Programming only clears bits: a line written over cells not erased fails to verify.
//!
//! What is modelled is what a loader can observe: results, the flash contents, the time it
//! takes. The routines' failure bits beyond SF (bit 0) and FK (bit 1) are [I].

use std::collections::BTreeMap;

use crate::sh::emu::Device;

pub const FCCS: u32 = 0xffff_e800;
const FPCS: u32 = 0xffff_e801;
const FECS: u32 = 0xffff_e802;
const FKEY: u32 = 0xffff_e804;
const FMATS: u32 = 0xffff_e805;
const FTDAR: u32 = 0xffff_e806;
const END: u32 = 0xffff_e810;

/// The key that allows a download.
const KEY_DOWNLOAD: u8 = 0xa5;
/// The key that allows programming and erasing.
const KEY_PROGRAM: u8 = 0x5a;
/// One programming unit, bytes.
pub const LINE: usize = 128;

/// FPFR / DPFR bits: failed, wrong key [W]; a programming or erase error, an address error
/// [I].
pub const SF: u32 = 0x01;
pub const FK: u32 = 0x02;
const SS: u8 = 0x04;
pub const WD: u32 = 0x04;
pub const WA: u32 = 0x08;

/// The SH7058's erase blocks: eight of 4 KB, one of 96 KB, seven of 128 KB [W: npkern].
const SH7058_BLOCKS: [(u32, u32); 16] = [
    (0x0_0000, 0x0_1000),
    (0x0_1000, 0x0_2000),
    (0x0_2000, 0x0_3000),
    (0x0_3000, 0x0_4000),
    (0x0_4000, 0x0_5000),
    (0x0_5000, 0x0_6000),
    (0x0_6000, 0x0_7000),
    (0x0_7000, 0x0_8000),
    (0x0_8000, 0x2_0000),
    (0x2_0000, 0x4_0000),
    (0x4_0000, 0x6_0000),
    (0x6_0000, 0x8_0000),
    (0x8_0000, 0xa_0000),
    (0xa_0000, 0xc_0000),
    (0xc_0000, 0xe_0000),
    (0xe_0000, 0x10_0000),
];

/// Time one routine call takes, emulated ms: programming a line [I], erasing by the KB [W:
/// AllDogs' bench erased 0x8000–0xFFFFF of a 9CJ3A in 8.5 s]. The CPU takes interrupts
/// meanwhile.
pub const PROGRAM_MS: f64 = 0.5;
pub const ERASE_MS_PER_KB: f64 = 8.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Routine {
    Program,
    Erase,
}

/// What a routine call did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FlashOp {
    Init { routine: Routine, fpefeq: u32, result: u32 },
    Program { from: u32, to: u32, result: u32 },
    Erase { block: u32, result: u32 },
}

/// The flash control registers and the routines downloaded so far.
#[derive(Debug, Clone)]
pub struct FlashCtl {
    regs: [u8; 16],
    /// The FWE pin (flash write enable): high on a board that can be reprogrammed [I].
    fwe: bool,
    /// A download asked for (SCO set), for the board to carry out before the code reads its
    /// result: the RAM address and the DPFR byte to leave there, and the routine.
    pub requested: Option<(u32, u8, Option<Routine>)>,
    /// Routines in RAM: base address → routine.
    pub loaded: BTreeMap<u32, Routine>,
    /// Initialised routines (their base + 32 called and succeeded).
    pub ready: BTreeMap<u32, Routine>,
    pub ops: Vec<FlashOp>,
    pub blocks: Vec<(u32, u32)>,
}

impl Default for FlashCtl {
    fn default() -> Self {
        FlashCtl { regs: [0; 16], fwe: true, requested: None, loaded: BTreeMap::new(), ready: BTreeMap::new(), ops: Vec::new(), blocks: SH7058_BLOCKS.to_vec() }
    }
}

impl FlashCtl {
    fn reg(&self, addr: u32) -> u8 {
        self.regs[(addr - FCCS) as usize]
    }

    /// The routine whose entry point `pc` is, with its base: (base, routine, init?).
    pub fn entry(&self, pc: u32) -> Option<(u32, Routine, bool)> {
        let (base, init) = match pc.checked_sub(32).filter(|b| self.loaded.contains_key(b)) {
            Some(b) => (b, true),
            None => (pc.checked_sub(16).filter(|b| self.loaded.contains_key(b))?, false),
        };
        Some((base, self.loaded[&base], init))
    }

    /// The download base FTDAR names, when it names one inside on-chip RAM.
    fn download_base(&self) -> Option<u32> {
        let tda = u32::from(self.reg(FTDAR) & 0x7f);
        let base = 0xffff_0000 + tda * 0x800;
        (base + 0x800 <= 0xffff_c000).then_some(base)
    }

    /// Whether programming / erasing is allowed now (key and the user MAT selected).
    pub fn unlocked(&self) -> bool {
        self.reg(FKEY) == KEY_PROGRAM && self.reg(FMATS) != 0xaa && self.fwe
    }

    /// The erase block `n`'s span.
    pub fn block(&self, n: u32) -> Option<(u32, u32)> {
        self.blocks.get(n as usize).copied()
    }
}

impl Device for FlashCtl {
    fn holds(&self, addr: u32) -> bool {
        (FCCS..END).contains(&addr)
    }

    /// It never interrupts.
    fn interrupt_until(&self, _cycle: u64) -> u64 {
        u64::MAX
    }

    fn read(&mut self, addr: u32, size: u8, _cycle: u64) -> u32 {
        (0..u32::from(size)).fold(0, |v, i| {
            let a = addr + i;
            let b = match a {
                FCCS => (u8::from(self.fwe) << 7) | (self.reg(FCCS) & 0x10),
                _ if a < END => self.reg(a),
                _ => 0,
            };
            (v << 8) | u32::from(b)
        })
    }

    fn write(&mut self, addr: u32, size: u8, value: u32, _cycle: u64) {
        for i in 0..u32::from(size) {
            let a = addr + i;
            if a >= END {
                break;
            }
            let b = (value >> (8 * (u32::from(size) - 1 - i))) as u8;
            if a == FCCS {
                if b & 1 != 0 {
                    let routine = match (self.reg(FPCS) & 1, self.reg(FECS) & 1) {
                        (1, 0) => Some(Routine::Program),
                        (0, 1) => Some(Routine::Erase),
                        _ => None,
                    };
                    match self.download_base() {
                        Some(base) => {
                            let dpfr = if self.reg(FKEY) != KEY_DOWNLOAD {
                                FK as u8
                            } else if routine.is_none() {
                                SS
                            } else {
                                0
                            };
                            self.requested = Some((base, dpfr, routine.filter(|_| dpfr == 0)));
                            self.regs[6] &= 0x7f;
                        }
                        // TDER: the address is out of range; nothing is downloaded.
                        None => self.regs[6] |= 0x80,
                    }
                }
                self.regs[0] = b & 0x10;
            } else {
                self.regs[(a - FCCS) as usize] = b;
            }
        }
    }
}
