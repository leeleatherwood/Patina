//! The discovery tools for any CPU the code tools read: each tool first settles which CPU the
//! image is for (the `cpu` argument; else the controller definition that identifies the image;
//! else its vector table) and then reads it the way that CPU needs. SH-2 and SH-2A images go
//! to [`crate::discover`] as before; CPU32 images (GM's P01 / P59 family) are read here, from
//! the code reached by following it from the vector table ([`patina_re::analysis::arch::Code32`]).
//!
//! Tools that read SH-2 code only (the CAN tools, porting a definition, comparing images'
//! tables) refuse a CPU32 image and say why, instead of returning nonsense.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use patina_defs::Library;
use patina_re::{
    Image,
    analysis::arch::{self, Arch, Code32, Use},
    analysis::code::Value as Val,
    cpu32::emu,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::args::{Addr, hex, load_image, parse};
use crate::discover;

// ---------------------------------------------------------------- arguments

/// inspect_image's arguments.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InspectArgs {
    pub image: String,
    pub min_length: Option<usize>,
}

/// disassemble's arguments.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DisassembleArgs {
    pub image: String,
    pub address: Addr,
    pub count: Option<usize>,
    /// "sh2" (SH-2 / SH-2E), "sh2a" (SH7254R …) or "cpu32"; default: settled from the image.
    pub cpu: Option<String>,
}

/// find_tables' arguments.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FindTablesArgs {
    pub image: String,
    pub cpu: Option<String>,
    /// Only tables whose data lies in this range.
    pub address: Option<Addr>,
    pub size: Option<u64>,
}

/// Memory run_routine sets before the run.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MemoryArg {
    pub address: Addr,
    /// Bytes as hex text ("0a1b..."), or a value of `size` bytes.
    pub bytes: Option<String>,
    pub value: Option<Addr>,
    pub size: Option<u8>,
    pub float: Option<f32>,
}

impl MemoryArg {
    /// Where, and the bytes to put there.
    pub fn bytes(&self) -> Result<(u32, Vec<u8>), String> {
        let at = self.address.u32()?;
        let bytes: Vec<u8> = match (&self.bytes, &self.value, self.float) {
            (Some(h), None, None) => {
                let h: String = h.chars().filter(|c| !c.is_whitespace()).collect();
                if !h.len().is_multiple_of(2) {
                    return Err(format!("memory at {at:#x}: odd number of hex digits"));
                }
                (0..h.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&h[i..i + 2], 16))
                    .collect::<Result<_, _>>()
                    .map_err(|_| format!("memory at {at:#x}: bytes are hex text"))?
            }
            (None, Some(v), None) => {
                let size = self.size.unwrap_or(1);
                if ![1, 2, 4].contains(&size) {
                    return Err("size is 1, 2 or 4".into());
                }
                let v = v.get()?;
                if v >> (8 * size) != 0 {
                    return Err(format!("memory at {at:#x}: {v:#x} does not fit in {size} bytes"));
                }
                (0..size).rev().map(|i| (v >> (8 * i)) as u8).collect()
            }
            (None, None, Some(f)) => f.to_bits().to_be_bytes().to_vec(),
            _ => return Err(format!("memory at {at:#x}: give one of bytes, value (with size) or float")),
        };
        Ok((at, bytes))
    }
}

/// A called address run_routine does not run.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StubArg {
    pub address: Addr,
    /// The value returned (d0 on CPU32).
    pub r0: Option<Addr>,
    /// CPU32 only: the value returned, by its own register's name.
    pub d0: Option<Addr>,
}

/// run_routine's arguments.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RunArgs {
    pub image: String,
    pub cpu: Option<String>,
    pub start: Addr,
    pub registers: Option<BTreeMap<String, Addr>>,
    pub memory: Option<Vec<MemoryArg>>,
    pub stubs: Option<Vec<StubArg>>,
    pub stop_at: Option<Vec<Addr>>,
    pub max_steps: Option<u64>,
    pub trace: Option<usize>,
    pub fill: Option<u8>,
}

/// trace_variable's arguments.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TraceArgs {
    pub image: String,
    pub cpu: Option<String>,
    pub address: Addr,
    pub size: Option<u8>,
    pub depth: Option<u8>,
    /// Show what each reader does with this bit (0 = lowest) of the variable.
    pub bit: Option<u8>,
}

// ---------------------------------------------------------------- the CPU

/// The CPU `image` is for, and how that was settled.
pub fn arch_of(lib: &Library, image: &Image, cpu: Option<&str>) -> Result<(Arch, String), String> {
    if let Some(c) = cpu {
        return Arch::parse(c)
            .map(|a| (a, "given".to_string()))
            .ok_or_else(|| format!("cpu '{c}': \"sh2\", \"sh2a\" or \"cpu32\" (or a part: sh7058, sh7254r, mc68336)"));
    }
    for f in patina_re::rig::identify(lib, &image.bytes) {
        let chip = lib.controller(&f.controller).and_then(|c| c.sim.as_ref()).and_then(|s| s.get("cpu")).and_then(|v| v.as_str().map(String::from));
        if let Some(a) = chip.as_deref().and_then(Arch::parse) {
            return Ok((a, format!("controller definition {} ({}) identifies the image; its chip is {}", f.controller, f.software, chip.unwrap_or_default())));
        }
    }
    for c in patina_cal::identify(lib, &image.bytes) {
        let chip = c.sim.as_ref().and_then(|s| s.get("cpu")).and_then(|v| v.as_str().map(String::from)).or_else(|| c.identity.cpu.clone());
        if let Some(a) = chip.as_deref().and_then(Arch::parse) {
            return Ok((a, format!("controller definition {} identifies the image; its chip is {}", c.id, chip.unwrap_or_default())));
        }
    }
    if let Some((a, why)) = arch::detect(image) {
        return Ok((a, why));
    }
    Ok((Arch::Sh2, "not identified (no definition matches and the vector table is not conclusive): SH-2 assumed; give cpu to choose".into()))
}

/// The image a tool names, loaded once, and its CPU with how that was settled.
fn image_and_cpu(lib: &Library, path: &str, cpu: Option<&str>) -> Result<(Image, Arch, String), String> {
    let image = load_image(path)?;
    let (a, why) = arch_of(lib, &image, cpu)?;
    Ok((image, a, why))
}

fn coverage(c: &Code32) -> Value {
    let (bytes, routines) = c.coverage();
    json!({ "code_bytes": bytes, "routines": routines, "computed_calls_and_jumps": c.computed.len() })
}

const COVERAGE_NOTE: &str = "CPU32 code is found by following it from the vector table and from tables of code \
     pointers; code reached only through a computed jump is not read (coverage says how much was).";

// ---------------------------------------------------------------- tools

pub fn inspect_image(lib: &Library, args: &Value) -> Result<Value, String> {
    let x: InspectArgs = parse(args)?;
    let image = load_image(&x.image)?;
    let mut v = discover::inspect_image(&image, &x);
    let (a, why) = arch_of(lib, &image, None)?;
    v["cpu"] = json!(a.name());
    v["cpu_reason"] = json!(why);
    v["note"] = json!(
        "IDs are often stored twice (a calibration ID near the start of the calibration area, and in a header). \
         The code tools read SH-2, SH-2A and CPU32 code; each settles the CPU as cpu_reason says, or takes a cpu argument."
    );
    Ok(v)
}

pub fn disassemble(lib: &Library, args: &Value) -> Result<Value, String> {
    let x: DisassembleArgs = parse(args)?;
    let (image, a, why) = image_and_cpu(lib, &x.image, x.cpu.as_deref())?;
    if a != Arch::Cpu32 {
        let mut v = discover::disassemble(&image, &x, a)?;
        v["cpu_reason"] = json!(why);
        return Ok(v);
    }
    let at = x.address.get()? & !1;
    let lines: Vec<String> = a
        .disassemble(&image, at, x.count.unwrap_or(40).clamp(1, 400))
        .into_iter()
        .map(|i| {
            let words: String = (0..u64::from(i.size) / 2).map(|k| format!("{:04x}", image.u16(i.addr + 2 * k).unwrap_or(0))).collect();
            format!("{:#08x}  {words:<20}  {}", i.addr, i.text)
        })
        .collect();
    Ok(json!({ "cpu": a.name(), "cpu_reason": why, "lines": lines }))
}

pub fn find_tables(lib: &Library, args: &Value) -> Result<Value, String> {
    let x: FindTablesArgs = parse(args)?;
    let (image, a, why) = image_and_cpu(lib, &x.image, x.cpu.as_deref())?;
    if a != Arch::Cpu32 {
        let mut v = discover::find_tables(&image, &x)?;
        v["cpu"] = json!(a.name());
        return Ok(v);
    }
    let from = x.address.as_ref().map(Addr::get).transpose()?.unwrap_or(0);
    let to = x.size.map_or(u64::MAX, |n| from.saturating_add(n));
    let c = Code32::reach(&image);
    let (lookups, found) = c.find_tables(&image);
    let tables: Vec<Value> = found
        .iter()
        .filter(|f| f.data >= from && f.data < to)
        .map(|f| {
            json!({
                "data": hex(f.data),
                "looked_up_by": f.how,
                "looked_up_at": f.sites.iter().take(12).map(|s| hex(*s)).collect::<Vec<_>>(),
                "uses": f.sites.len(),
                "routines": f.sites.iter().filter_map(|s| c.routine_of(*s)).collect::<BTreeSet<_>>().into_iter().take(8).map(hex).collect::<Vec<_>>(),
                "constant_arguments": f.constants,
                "inputs": f.inputs,
                "axes": f.axes.iter().map(|(r, x)| json!({ "register": r, "at": hex(x.addr), "element_bytes": x.size, "values": x.values })).collect::<Vec<_>>(),
                "element_bytes": f.element,
            })
        })
        .collect();
    Ok(json!({
        "cpu": a.name(),
        "cpu_reason": why,
        "lookup_routines": lookups.iter().map(|l| json!({ "routine": hex(l.routine), "table_register": l.register, "calls_with_a_table": l.with_table, "calls": l.calls })).collect::<Vec<_>>(),
        "tables": tables,
        "coverage": coverage(&c),
        "note": format!("Tables found two ways: routines most of whose calls pass a pointer into the image's data in the same register (lookup routines), each distinct pointer a table, with the call's other constants (often a row length or a scale) and the RAM values passed (the values looked up); and tbl instructions reading a table in memory (element size from the instruction). Controllers of this family often store no axis: the routine scales the input into an index, so read the routine (disassemble) for the axis and the layout. A pointer to a rising run among the arguments is listed as an axis. {COVERAGE_NOTE}"),
    }))
}

pub fn run_routine(lib: &Library, args: &Value) -> Result<Value, String> {
    let x: RunArgs = parse(args)?;
    let (image, a, why) = image_and_cpu(lib, &x.image, x.cpu.as_deref())?;
    if a != Arch::Cpu32 {
        let mut v = discover::run_routine(&image, x)?;
        v["cpu"] = json!(a.name());
        return Ok(v);
    }
    let mut m = emu::Machine::new(&image);
    m.fill = x.fill.unwrap_or(0);
    m.trace_limit = x.trace.unwrap_or(0).min(5000);
    for (name, v) in x.registers.unwrap_or_default() {
        let v = v.u32()?;
        let k = name.trim().to_ascii_lowercase();
        let bad = || format!("no register {name} (d0-d7, a0-a7, sp, sr, vbr)");
        match k.as_str() {
            "sp" => m.a[7] = v,
            "sr" => m.sr = v as u16,
            "vbr" => m.vbr = v,
            _ => {
                let (bank, n) = k.split_at(1.min(k.len()));
                let i: usize = n.parse().map_err(|_| bad())?;
                match bank {
                    "d" if i < 8 => m.d[i] = v,
                    "a" if i < 8 => m.a[i] = v,
                    _ => return Err(bad()),
                }
            }
        }
    }
    for e in x.memory.unwrap_or_default() {
        let (at, bytes) = e.bytes()?;
        m.set_memory(at, &bytes);
    }
    for s in x.stubs.unwrap_or_default() {
        m.stubs.insert(s.address.u32()? & patina_re::cpu32::ADDR_MASK, s.d0.or(s.r0).as_ref().map(Addr::u32).transpose()?.unwrap_or(0));
    }
    for s in x.stop_at.unwrap_or_default() {
        m.stop_at.insert(s.u32()? & patina_re::cpu32::ADDR_MASK);
    }
    m.call(x.start.u32()?);
    let stop = m.run(x.max_steps.unwrap_or(200_000).clamp(1, 50_000_000));
    let h32 = |v: u32| format!("{v:#x}");
    let access = |x: &patina_re::sh::emu::Access| json!({ "pc": h32(x.pc), "address": h32(x.addr), "size": x.size, "value": h32(x.value) });
    let mut regs = serde_json::Map::new();
    for (i, d) in m.d.iter().enumerate() {
        regs.insert(format!("d{i}"), json!(h32(*d)));
    }
    for (i, a) in m.a.iter().enumerate() {
        regs.insert(format!("a{i}"), json!(h32(*a)));
    }
    regs.insert("sr".into(), json!(format!("{:#06x}", m.sr)));
    const SHOW: usize = 2000;
    let written: Vec<Value> = m.written().iter().map(|(ad, (size, v))| json!({ "address": h32(*ad), "size": size, "value": h32(*v) })).collect();
    Ok(json!({
        "cpu": a.name(),
        "cpu_reason": why,
        "stop": stop,
        "steps": m.cycle,
        "registers": regs,
        "memory_written": written,
        "inputs": m.inputs.iter().take(SHOW).map(access).collect::<Vec<_>>(),
        "inputs_total": m.inputs.len(),
        "writes_in_order": m.writes.iter().take(SHOW).map(access).collect::<Vec<_>>(),
        "writes_total": m.writes.len(),
        "flash_writes": m.rom_writes.iter().take(SHOW).map(access).collect::<Vec<_>>(),
        "calls": m.calls.iter().take(SHOW).map(|c| json!({ "at": h32(c.at), "target": h32(c.target), "depth": c.depth, "stubbed": c.stubbed })).collect::<Vec<_>>(),
        "calls_total": m.calls.len(),
        "trace": m.trace,
        "note": "The routine ran in a CPU32 interpreter on a copy of the image (the file is not changed; memory inside the image's range is a patch to the copy), called as by jsr: reaching its rts is 'returned'. Addresses are 24-bit. Memory nothing set reads as fill (default 0) and each such read is listed under inputs: set them (memory) and run again. Calls run in full unless stubbed (a stub returns at once with d0 set). The chip's modules are not modelled: their registers read as given, so a loop waiting on hardware ends at max_steps.",
    }))
}

pub fn trace_variable(lib: &Library, args: &Value) -> Result<Value, String> {
    let x: TraceArgs = parse(args)?;
    let (image, a, why) = image_and_cpu(lib, &x.image, x.cpu.as_deref())?;
    if a != Arch::Cpu32 {
        let mut v = discover::trace_variable(&image, &x)?;
        v["cpu"] = json!(a.name());
        return Ok(v);
    }
    let size = x.size.unwrap_or(2);
    if ![1, 2, 4].contains(&size) {
        return Err("size is 1, 2 or 4".into());
    }
    if x.bit.is_some_and(|b| u32::from(b) >= 8 * u32::from(size)) {
        return Err("bit is past the variable's width".into());
    }
    let depth = x.depth.unwrap_or(1).clamp(1, 4);
    let c = Code32::reach(&image);
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    let mut queue = VecDeque::from([((x.address.u32()?) & patina_re::cpu32::ADDR_MASK, size, 1u8)]);
    while let Some((addr, size, level)) = queue.pop_front() {
        if !seen.insert(addr) || out.len() >= 40 {
            continue;
        }
        let refs = c.references(&image, addr, size);
        let written: Vec<Value> = refs
            .iter()
            .filter(|r| matches!(r.how, Use::Write | Use::Modify))
            .take(60)
            .map(|r| {
                if level < depth
                    && let Some(Val::Mem { addr: s, size: n, .. }) = r.stored
                    && !image.holds(u64::from(s))
                {
                    queue.push_back((s, n, level + 1));
                }
                json!({
                    "at": hex(r.at),
                    "routine": r.routine.map(hex),
                    "instruction": r.text,
                    "how": r.how,
                    "value": r.stored.map(|v| {
                        let d = v.describe();
                        match v { Val::Mem { addr, .. } if image.holds(u64::from(addr)) => format!("{d} (calibration)"), _ => d }
                    }),
                })
            })
            .collect();
        let read: Vec<Value> = refs
            .iter()
            .filter(|r| r.how == Use::Read)
            .filter(|r| match x.bit {
                // With a bit, a bit test of another bit says nothing about it.
                Some(b) if r.text.starts_with("btst") => r.text.starts_with(&format!("btst #{}", b % 8)) || r.text.starts_with(&format!("btst #{b},")),
                _ => true,
            })
            .take(60)
            .map(|r| json!({ "at": hex(r.at), "routine": r.routine.map(hex), "instruction": r.text, "then": c.after(r.at, 3) }))
            .collect();
        let other: Vec<Value> = refs
            .iter()
            .filter(|r| r.how == Use::Address)
            .take(20)
            .map(|r| json!({ "at": hex(r.at), "routine": r.routine.map(hex), "instruction": r.text, "mode": r.mode }))
            .collect();
        out.push(json!({
            "address": hex(u64::from(addr)),
            "size": size,
            "level": level,
            "written": written,
            "read": read,
            "address_taken": other,
            "readers_total": refs.iter().filter(|r| r.how == Use::Read).count(),
        }));
    }
    Ok(json!({
        "cpu": a.name(),
        "cpu_reason": why,
        "variables": out,
        "coverage": coverage(&c),
        "note": format!("Every instruction writing the variable (with the value a plain store puts there when the straight-line code before it shows: mem16[a] another variable, read further with depth; calibration addresses marked) and reading it (with the instructions that follow: the test or arithmetic made with it). For CPU32 code this is instruction by instruction, not the SH-2 data-flow expressions: disassemble a writer to see the arithmetic, or run it (run_routine). {COVERAGE_NOTE}"),
    }))
}

/// Refuse a tool that reads SH-2 code when an image it reads (`image`, from the file `path`)
/// is another CPU's.
pub(crate) fn sh_only(lib: &Library, tool: &str, path: &str, image: &Image) -> Result<(), String> {
    let (a, why) = arch_of(lib, image, None)?;
    if a == Arch::Cpu32 {
        return Err(format!(
            "{tool} reads SH-2 code (its CAN tables, lookups and data flow); {path} is {} code ({why}). For CPU32 images use find_tables, find_references, trace_variable, disassemble and run_routine.",
            a.name()
        ));
    }
    Ok(())
}
