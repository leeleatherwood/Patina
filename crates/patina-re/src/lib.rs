//! Finding what a controller image holds when no definition describes it.
//!
//! Most controllers have no complete public definition. This crate gives an AI (or a person)
//! the means to build one from the image itself, the way a reverse engineer would:
//!
//! - [`sh`] and [`cpu32`]: decode the controller's code (Renesas SH-2 / SH-2A, Motorola
//!   CPU32), each into the same [`Effect`]s, and run it ([`sh::emu`], [`cpu32::emu`]): one
//!   routine from chosen registers and memory, to see what it does rather than infer it;
//! - [`analysis`]: what the code refers to and what a call is given ([`analysis::code`]), the
//!   routines that look tables up and every table they look up ([`analysis::maps`]), checksums
//!   found from the stored values alone ([`analysis::checksum`]), data flow, cross references,
//!   CAN messages, and carrying a definition to another software version ([`analysis::port`]);
//! - the boards that run a whole image: the SH7058 ([`sh::sh7058`]) and the MC68336
//!   ([`cpu32::mc68336`], [`cpu32::board`]), with the machine they drive ([`plant`]), one
//!   [`board::Board`] over both; [`rig`] builds them from the definitions and [`bringup`]
//!   watches an image come up.
//!
//! Everything here reads an image and guesses nothing silently: results say how they were
//! found, so a definition built from them can carry its evidence. Meaning (what a table is
//! for, which RAM value is engine speed) comes from these clues plus live data; it is the
//! definition's author who decides.

pub mod analysis;
pub mod board;
pub mod bringup;
pub mod cpu32;
pub(crate) mod mem;
pub mod plant;
pub mod rig;
pub mod sh;

use serde::Serialize;

/// A controller image and how to read it.
#[derive(Debug, Clone)]
pub struct Image {
    pub bytes: Vec<u8>,
    /// Where the image starts in the controller's address space (0 for a whole flash image).
    pub base: u64,
}

impl Image {
    pub fn new(bytes: Vec<u8>) -> Image {
        Image { bytes, base: 0 }
    }

    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// Whether an address lies in the image.
    pub fn holds(&self, addr: u64) -> bool {
        addr >= self.base && addr - self.base < self.bytes.len() as u64
    }

    fn at(&self, addr: u64, n: usize) -> Option<&[u8]> {
        let i = usize::try_from(addr.checked_sub(self.base)?).ok()?;
        self.bytes.get(i..i.checked_add(n)?)
    }

    pub fn u8(&self, addr: u64) -> Option<u8> {
        self.at(addr, 1).map(|b| b[0])
    }

    /// Big-endian 16-bit value (the CPU families here are big endian).
    pub fn u16(&self, addr: u64) -> Option<u16> {
        self.at(addr, 2).map(|b| u16::from_be_bytes([b[0], b[1]]))
    }

    pub fn u32(&self, addr: u64) -> Option<u32> {
        self.at(addr, 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// Values of `size` bytes (1, 2 or 4) from `addr`.
    pub fn values(&self, addr: u64, count: usize, size: u8) -> Option<Vec<u32>> {
        (0..count as u64)
            .map(|i| {
                let a = addr + i * size as u64;
                match size {
                    1 => self.u8(a).map(u32::from),
                    2 => self.u16(a).map(u32::from),
                    4 => self.u32(a),
                    _ => None,
                }
            })
            .collect()
    }

    /// Runs of printable text at least `min` long: IDs, part numbers, loader versions.
    pub fn strings(&self, min: usize) -> Vec<(u64, String)> {
        let mut out = Vec::new();
        let mut start = None;
        for (i, &b) in self.bytes.iter().chain(std::iter::once(&0)).enumerate() {
            let printable = (0x20..0x7f).contains(&b);
            match (printable, start) {
                (true, None) => start = Some(i),
                (false, Some(s)) => {
                    if i - s >= min {
                        let text = String::from_utf8_lossy(&self.bytes[s..i]).into_owned();
                        out.push((self.base + s as u64, text));
                    }
                    start = None;
                }
                _ => {}
            }
        }
        out
    }
}

/// A CPU register (general registers 0–15; [`OTHER`] for a system register).
pub type Reg = u8;

/// A register outside the general ones (PR, MACL, SR…), never tracked.
pub const OTHER: Reg = 16;

/// An arithmetic or logic operation (see [`Effect::Alu`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AluOp {
    And,
    Or,
    Xor,
    Add,
    Sub,
    /// `dst` = !`src`.
    Not,
    /// `dst` = -`src`.
    Neg,
    /// `dst` shifted right arithmetically by `src` (the sign copied in).
    Sar,
    /// Anything else that combines `dst` and `src` (swap, xtrct, add with carry…).
    Other,
}

/// What an instruction does, as far as finding tables and following values needs to know.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Effect {
    /// `reg` = a constant (an immediate, or a value read from the code's literal pool).
    Const { reg: Reg, value: u32, pool: Option<u64> },
    /// `reg` = memory at `base` register + `disp` (`size` bytes, sign-extended if `signed`);
    /// `post`: `base` is incremented by `size` afterwards.
    Load { reg: Reg, base: Reg, disp: i32, size: u8, signed: bool, post: bool },
    /// Memory at `base` + `disp` = `reg` (`push`: `base` is decremented first).
    Store { reg: Reg, base: Reg, disp: i32, size: u8, push: bool },
    /// `dst` = `src`, maybe narrowed (`extu.b` keeps 1 byte).
    Move { dst: Reg, src: Reg, keep: Option<u8> },
    /// `reg` shifted right (positive) or left (negative) by `by` bits.
    Shift { reg: Reg, by: i8 },
    /// `reg` += `imm`.
    AddImm { reg: Reg, imm: i32 },
    /// A call to an address, or to the address in a register.
    Call { target: Option<u64>, via: Option<Reg> },
    /// A jump, branch or return: straight-line code ends (after a delay slot, if `delayed`).
    End { target: Option<u64>, delayed: bool },
    /// A conditional branch.
    Branch { target: u64 },
    /// `dst` = `dst` op `src` (or op the immediate `imm`); for `Not` and `Neg`, op `src` alone.
    Alu { dst: Reg, src: Option<Reg>, imm: Option<i32>, op: AluOp },
    /// `reg` = memory at r0 + `base` (`size` bytes, sign-extended if `signed`).
    LoadIdx { reg: Reg, base: Reg, size: u8, signed: bool },
    /// Memory at r0 + `base` = `reg`.
    StoreIdx { reg: Reg, base: Reg, size: u8 },
    /// MACL = `a` × `b`.
    Mul { a: Reg, b: Reg },
    /// `reg` = MACL.
    FromMacl { reg: Reg },
    /// `reg` compared with another register or an immediate (sets the T flag).
    Compare { reg: Reg, with: Option<Reg>, imm: Option<i32> },
    /// GBR (the global base register) = `reg`.
    SetGbr { reg: Reg },
    /// `reg` = GBR.
    GetGbr { reg: Reg },
    /// r0 = memory at GBR + `disp`.
    LoadGbr { disp: i32, size: u8, signed: bool },
    /// Memory at GBR + `disp` = r0.
    StoreGbr { disp: i32, size: u8 },
    /// The byte at GBR + r0 tested against `imm` (`op` None, sets T) or changed by `op` with it.
    ByteGbr { imm: u8, op: Option<AluOp> },
    /// Writes `reg` in a way not tracked here.
    Clobber { reg: Reg },
    /// Nothing tracked.
    Other,
}

/// One decoded instruction.
#[derive(Debug, Clone, Serialize)]
pub struct Insn {
    pub addr: u64,
    pub size: u8,
    pub text: String,
    pub effect: Effect,
    /// Executes the next instruction before taking effect (SH-2 delayed branches).
    pub delayed: bool,
}

/// A rising sequence of values (a candidate axis).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Rising {
    pub addr: u64,
    /// Bytes per value.
    pub size: u8,
    pub values: Vec<u32>,
}

/// The longest strictly rising run starting at `addr`, read as bytes or as 16-bit values,
/// whichever fits better. A 16-bit axis seldom rises read byte by byte (its high bytes repeat),
/// while a byte axis also rises read in pairs; so a long byte run means bytes.
pub fn rising(image: &Image, addr: u64, max: usize) -> Option<Rising> {
    let run = |size: u8| {
        let mut v: Vec<u32> = Vec::new();
        for i in 0..max as u64 {
            let x = match size {
                1 => image.u8(addr + i).map(u32::from),
                _ => image.u16(addr + 2 * i).map(u32::from),
            };
            match x {
                Some(x) if v.last().is_none_or(|&l| x > l) => v.push(x),
                _ => break,
            }
        }
        v
    };
    let (b, w) = (run(1), run(2));
    let pick = match (b.len() >= 3, w.len() >= 3) {
        (true, true) if b.len() >= 6 && b.len() > w.len() => (1, b),
        (true, true) | (false, true) => (2, w),
        (true, false) => (1, b),
        (false, false) => return None,
    };
    Some(Rising { addr, size: pick.0, values: pick.1 })
}
