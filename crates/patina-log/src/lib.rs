//! Patina's logs: ASAM MDF 4 files of CAN frames and decoded signals, written as they happen.
//!
//! The CAN frames follow the ASAM bus-logging layout (`CAN_DataFrame`, `CAN_RemoteFrame`), so
//! asammdf, python-can, CANape and the MATLAB Vehicle Network Toolbox read them as CAN
//! traffic. Decoded signals are channel groups of their own, each a time channel and the
//! values sampled together.
//!
//! Each channel group has a data group of its own (a *sorted* file, which every reader
//! reads). The writer keeps each group's records in memory and, every second of log time,
//! appends them as a data block chained to the group's earlier ones through a data list; the
//! links and counts are updated only once the new data is in the file. So the file is a whole,
//! valid MDF file after every flush, and a log cut short by a crash reads to its last second.
//!
//! [`read_signals`] reads the numeric channels back, from Patina's logs or any other tool's
//! sorted MDF 4 files.

mod mdf;
mod read;

pub use read::{Series, read_signals};

use std::io::{self, Seek, SeekFrom, Write};
use std::time::{SystemTime, UNIX_EPOCH};

use mdf::{Block, Fields, Link};
use patina_core::{CanFrame, Quantity};

/// Log time between flushes, in seconds.
const FLUSH_EVERY: f64 = 1.0;

/// What a log holds, fixed when it is created.
#[derive(Clone, Debug, Default)]
pub struct Layout {
    /// Whether the log holds CAN frames.
    pub can: bool,
    /// The groups of signals sampled together, in the order [`Writer::record`] numbers them.
    pub groups: Vec<Group>,
}

/// Signals sampled at the same instants: a scan tool's PID, a bus message's signals, a
/// simulation's step.
#[derive(Clone, Debug)]
pub struct Group {
    pub name: String,
    pub signals: Vec<Signal>,
}

/// One logged value.
#[derive(Clone, Debug)]
pub struct Signal {
    name: String,
    unit: String,
    quantity: Option<Quantity>,
}

impl Signal {
    /// A signal measuring `quantity`, logged in its canonical unit.
    pub fn of(name: &str, quantity: Quantity) -> Self {
        Self { name: name.into(), unit: quantity.canonical().symbol.into(), quantity: Some(quantity) }
    }

    /// A signal in a unit Patina does not model as a quantity.
    pub fn in_unit(name: &str, unit: &str) -> Self {
        Self { name: name.into(), unit: unit.into(), quantity: None }
    }
}

/// Which way a frame went, seen from the logger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Rx,
    Tx,
}

/// Size of a CAN data-frame record: Timestamp, BusChannel, ID, IDE, DLC, DataLength,
/// DataBytes (8), Dir.
const DATA_FRAME: usize = 25;
/// Size of a CAN remote-frame record: as a data frame, without DataBytes.
const REMOTE_FRAME: usize = 17;

/// A channel group's place in the file and the records not yet written.
struct Cg {
    /// Address of `cg_cycle_count`.
    count_at: u64,
    /// Address of the link the next data list goes in: the data group's `dg_data`, then the
    /// last data list's `dl_dl_next`.
    next_at: u64,
    /// Records in the file.
    count: u64,
    /// Bytes of records in the file.
    written: u64,
    size: usize,
    pending: Vec<u8>,
}

impl Cg {
    /// A new channel group, its data group at `dg` and itself at `cg`.
    fn at(dg: u64, cg: u64, size: usize) -> Self {
        Self { count_at: cg + mdf::HEADER + 6 * 8 + 8, next_at: dg + mdf::HEADER + 2 * 8, count: 0, written: 0, size, pending: Vec::new() }
    }
}

/// Writes a log to `W` as records arrive.
pub struct Writer<W: Write + Seek> {
    out: W,
    cgs: Vec<Cg>,
    /// Whether channel groups 0 and 1 are the CAN data and remote frames.
    can: bool,
    /// The end of the file.
    end: u64,
    /// Address of the link the next data group goes in: the last data group's `dg_dg_next`.
    next_dg_at: u64,
    /// Address of the text block "s", every time channel's unit.
    unit_s_at: u64,
    last_flush: f64,
}

impl<W: Write + Seek> Writer<W> {
    /// Start a log at `out`, its times counted in seconds from `start`.
    pub fn new(mut out: W, start: SystemTime, layout: &Layout) -> io::Result<Self> {
        let start_ns = start.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
        let (blocks, places, unit_s) = blocks(start_ns, layout);
        let (addr, bytes) = mdf::layout(&blocks, mdf::ID_SIZE);
        out.write_all(&mdf::identification())?;
        out.write_all(&bytes)?;
        // The header's first-data-group link, or the last data group's next.
        let next_dg_at = places.last().map_or(mdf::ID_SIZE, |&(dg, _, _)| addr[dg]) + mdf::HEADER;
        let cgs = places.into_iter().map(|(dg, cg, size)| Cg::at(addr[dg], addr[cg], size)).collect();
        let end = mdf::ID_SIZE + bytes.len() as u64;
        Ok(Self { out, cgs, can: layout.can, end, next_dg_at, unit_s_at: addr[unit_s], last_flush: 0.0 })
    }

    /// Add a signal group to the log while it runs, for signals first seen after it started
    /// (a message the bus had not sent yet); its index for [`Writer::record`], after the
    /// layout's groups and those added before it. Its blocks go at the end of the file and are
    /// linked in after the last group once they are there.
    pub fn add_group(&mut self, group: &Group) -> io::Result<usize> {
        let mut b = Vec::new();
        let (dg, cg, size) = signal_group(&mut b, group, Link::At(self.unit_s_at));
        let (addr, bytes) = mdf::layout(&b, self.end);
        self.out.seek(SeekFrom::Start(self.end))?;
        self.out.write_all(&bytes)?;
        self.end += bytes.len() as u64;
        self.out.seek(SeekFrom::Start(self.next_dg_at))?;
        self.out.write_all(&addr[dg].to_le_bytes())?;
        self.next_dg_at = addr[dg] + mdf::HEADER;
        self.out.seek(SeekFrom::Start(self.end))?;
        self.cgs.push(Cg::at(addr[dg], addr[cg], size));
        Ok(self.cgs.len() - 1 - if self.can { 2 } else { 0 })
    }

    /// Log a CAN frame seen at `time` seconds on bus channel `bus`.
    pub fn frame(&mut self, time: f64, bus: u8, frame: &CanFrame, dir: Dir) -> io::Result<()> {
        if !self.can {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "this log was created without CAN frames"));
        }
        let cg = if frame.rtr { 1 } else { 0 };
        let r = &mut self.cgs[cg].pending;
        r.extend_from_slice(&time.to_le_bytes());
        r.push(bus);
        r.extend_from_slice(&frame.id.to_le_bytes());
        r.push(frame.extended as u8);
        r.push(frame.len);
        r.push(frame.len);
        if !frame.rtr {
            r.extend_from_slice(&frame.data);
        }
        r.push(match dir {
            Dir::Rx => 0,
            Dir::Tx => 1,
        });
        self.put(cg, time)
    }

    /// Log the values of signal group `group` (its index in [`Layout::groups`]) at `time`
    /// seconds, one per signal in its order.
    pub fn record(&mut self, group: usize, time: f64, values: &[f64]) -> io::Result<()> {
        let cg = group + if self.can { 2 } else { 0 };
        let Some(c) = self.cgs.get_mut(cg) else {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("no signal group {group}")));
        };
        if values.len() * 8 + 8 != c.size {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("signal group {group} has {} signals, got {} values", (c.size - 8) / 8, values.len()),
            ));
        }
        c.pending.extend_from_slice(&time.to_le_bytes());
        for v in values {
            c.pending.extend_from_slice(&v.to_le_bytes());
        }
        self.put(cg, time)
    }

    fn put(&mut self, cg: usize, time: f64) -> io::Result<()> {
        debug_assert_eq!(self.cgs[cg].pending.len() % self.cgs[cg].size, 0);
        if time - self.last_flush >= FLUSH_EVERY {
            self.last_flush = time;
            self.flush()?;
        }
        Ok(())
    }

    /// Write the records held in memory. Each group's go in a data block and a data list
    /// appended to the file; then the links to them and the counts are updated. The writer
    /// flushes every second of log time on its own.
    pub fn flush(&mut self) -> io::Result<()> {
        for c in &mut self.cgs {
            if c.pending.is_empty() {
                continue;
            }
            let dt_at = self.end;
            let dt_len = mdf::HEADER + c.pending.len() as u64;
            self.out.seek(SeekFrom::Start(dt_at))?;
            self.out.write_all(&header(b"##DT", dt_len, 0))?;
            self.out.write_all(&c.pending)?;
            self.out.write_all(&[0; 8][..(mdf::pad8(dt_len) - dt_len) as usize])?;
            let dl_at = dt_at + mdf::pad8(dt_len);
            // A data list of one block: next (none), the block; flags 0, count 1, its offset
            // in the group's records.
            let dl = Fields(header(b"##DL", mdf::HEADER + 2 * 8 + 16, 2).to_vec()).u64(0).u64(dt_at).u8(0).zeros(3).u32(1).u64(c.written);
            self.out.write_all(&dl.0)?;
            self.end = dl_at + dl.0.len() as u64;

            c.count += (c.pending.len() / c.size) as u64;
            c.written += c.pending.len() as u64;
            c.pending.clear();
            self.out.seek(SeekFrom::Start(c.next_at))?;
            self.out.write_all(&dl_at.to_le_bytes())?;
            c.next_at = dl_at + mdf::HEADER;
            self.out.seek(SeekFrom::Start(c.count_at))?;
            self.out.write_all(&c.count.to_le_bytes())?;
        }
        self.out.seek(SeekFrom::Start(self.end))?;
        self.out.flush()
    }

    /// Write what is left and hand back the output.
    pub fn finish(mut self) -> io::Result<W> {
        self.flush()?;
        Ok(self.out)
    }
}

/// A block header: id, reserved, length, link count.
fn header(id: &[u8; 4], len: u64, links: u64) -> [u8; mdf::HEADER as usize] {
    let mut h = [0; mdf::HEADER as usize];
    h[0..4].copy_from_slice(id);
    h[8..16].copy_from_slice(&len.to_le_bytes());
    h[16..24].copy_from_slice(&links.to_le_bytes());
    h
}

/// A channel before it is laid out.
struct Chan {
    name: &'static str,
    /// `cn_type`: 0 value, 2 master.
    kind: u8,
    /// `cn_data_type`: 0 unsigned LE, 4 float LE, 10 byte array.
    dtype: u8,
    byte: u32,
    bits: u32,
    /// Bus event channel (`cn_flags` bit 10).
    bus: bool,
    children: Vec<Chan>,
}

fn chan(name: &'static str, dtype: u8, byte: u32, bytes: u32) -> Chan {
    Chan { name, kind: 0, dtype, byte, bits: bytes * 8, bus: true, children: Vec::new() }
}

fn timestamp() -> Chan {
    Chan { name: "Timestamp", kind: 2, dtype: 4, byte: 0, bits: 64, bus: false, children: Vec::new() }
}

/// The CAN data-frame structure, after the timestamp.
fn data_frame() -> Chan {
    let mut c = chan("CAN_DataFrame", 10, 8, (DATA_FRAME - 8) as u32);
    c.children = vec![
        chan("CAN_DataFrame.BusChannel", 0, 8, 1),
        chan("CAN_DataFrame.ID", 0, 9, 4),
        chan("CAN_DataFrame.IDE", 0, 13, 1),
        chan("CAN_DataFrame.DLC", 0, 14, 1),
        chan("CAN_DataFrame.DataLength", 0, 15, 1),
        chan("CAN_DataFrame.DataBytes", 10, 16, 8),
        chan("CAN_DataFrame.Dir", 0, 24, 1),
    ];
    c
}

fn remote_frame() -> Chan {
    let mut c = chan("CAN_RemoteFrame", 10, 8, (REMOTE_FRAME - 8) as u32);
    c.children = vec![
        chan("CAN_RemoteFrame.BusChannel", 0, 8, 1),
        chan("CAN_RemoteFrame.ID", 0, 9, 4),
        chan("CAN_RemoteFrame.IDE", 0, 13, 1),
        chan("CAN_RemoteFrame.DLC", 0, 14, 1),
        chan("CAN_RemoteFrame.DataLength", 0, 15, 1),
        chan("CAN_RemoteFrame.Dir", 0, 16, 1),
    ];
    c
}

fn push(b: &mut Vec<Block>, block: Block) -> usize {
    b.push(block);
    b.len() - 1
}

/// A channel block: `links` are next, composition, name, source, conversion, data, unit,
/// comment.
fn cn(kind: u8, dtype: u8, byte: u32, bits: u32, bus: bool, links: Vec<Link>) -> Block {
    let data = Fields::default()
        .u8(kind)
        .u8(if kind == 2 { 1 } else { 0 })
        .u8(dtype)
        .u8(0)
        .u32(byte)
        .u32(bits)
        .u32(if bus { 1 << 10 } else { 0 })
        .u32(0)
        .u8(0)
        .u8(0)
        .u16(0)
        .zeros(6 * 8);
    Block::new(b"##CN", links, data.0)
}

/// Lay out `chans` as a linked list; a link to the first.
fn channels(b: &mut Vec<Block>, chans: &[Chan], unit_s: Link) -> Link {
    let mut first = Link::None;
    let mut prev: Option<usize> = None;
    for c in chans {
        let composition = channels(b, &c.children, unit_s);
        let name = push(b, mdf::text(c.name));
        let unit = if c.kind == 2 { unit_s } else { Link::None };
        let links = vec![Link::None, composition, Link::Block(name), Link::None, Link::None, Link::None, unit, Link::None];
        let i = push(b, cn(c.kind, c.dtype, c.byte, c.bits, c.bus, links));
        match prev {
            Some(p) => b[p].links[0] = Link::Block(i),
            None => first = Link::Block(i),
        }
        prev = Some(i);
    }
    first
}

/// A data group and its one channel group; `links` are the channel group's: next, first
/// channel, acquisition name, source, sample reduction, comment. The data group's and channel
/// group's indices.
fn group(b: &mut Vec<Block>, flags: u16, size: usize, links: Vec<Link>) -> (usize, usize) {
    let data = Fields::default().u64(0).u64(0).u16(flags).u16(b'.' as u16).zeros(4).u32(size as u32).u32(0);
    let cg = push(b, Block::new(b"##CG", links, data.0));
    // Links: next, first channel group, data, comment; no record ids.
    let dg = push(b, Block::new(b"##DG", vec![Link::None, Link::Block(cg), Link::None, Link::None], Fields::default().zeros(8).0));
    (dg, cg)
}

/// A signal group's blocks: a time channel and a float channel per signal, with names, units
/// and quantities. Its data group, channel group and record size.
fn signal_group(b: &mut Vec<Block>, g: &Group, unit_s: Link) -> (usize, usize, usize) {
    let time = channels(b, &[timestamp()], unit_s);
    let Link::Block(mut prev) = time else { unreachable!("a group has its time channel") };
    for (k, s) in g.signals.iter().enumerate() {
        let name = push(b, mdf::text(&s.name));
        let unit = push(b, mdf::text(&s.unit));
        let comment = s.quantity.map(|q| {
            push(
                b,
                mdf::xml(&format!(
                    "<CNcomment xmlns=\"http://www.asam.net/mdf/v4\"><TX/><common_properties>\
                     <e name=\"quantity\">{}</e></common_properties></CNcomment>",
                    mdf::escape(q.name())
                )),
            )
        });
        let links =
            vec![Link::None, Link::None, Link::Block(name), Link::None, Link::None, Link::None, Link::Block(unit), comment.map_or(Link::None, Link::Block)];
        let i = push(b, cn(0, 4, 8 + 8 * k as u32, 64, false, links));
        b[prev].links[0] = Link::Block(i);
        prev = i;
    }
    let name = push(b, mdf::text(&g.name));
    let size = 8 + 8 * g.signals.len();
    let (dg, cg) = group(b, 0, size, vec![Link::None, time, Link::Block(name), Link::None, Link::None, Link::None]);
    (dg, cg, size)
}

/// Every block of a log's header, in file order; each channel group's data group, channel
/// group and record size; and the time channels' unit block.
fn blocks(start_ns: u64, layout: &Layout) -> (Vec<Block>, Vec<(usize, usize, usize)>, usize) {
    let mut b = Vec::new();
    // Links: first data group, file history, channel hierarchy, attachment, event, comment.
    let hd = push(&mut b, Block::new(b"##HD", vec![Link::None; 6], Fields::default().u64(start_ns).zeros(8).f64(0.0).f64(0.0).0));
    let fh_md = push(
        &mut b,
        mdf::xml(&format!(
            "<FHcomment xmlns=\"http://www.asam.net/mdf/v4\"><TX>created</TX><tool_id>Patina</tool_id>\
             <tool_vendor>Patina</tool_vendor><tool_version>{}</tool_version></FHcomment>",
            env!("CARGO_PKG_VERSION")
        )),
    );
    let fh = push(&mut b, Block::new(b"##FH", vec![Link::None, Link::Block(fh_md)], Fields::default().u64(start_ns).zeros(8).0));
    b[hd].links[1] = Link::Block(fh);
    let unit_s = push(&mut b, mdf::text("s"));

    let mut places: Vec<(usize, usize, usize)> = Vec::new();
    let chain = |b: &mut Vec<Block>, places: &mut Vec<(usize, usize, usize)>, place: (usize, usize, usize)| {
        match places.last() {
            Some(&(p, _, _)) => b[p].links[0] = Link::Block(place.0),
            None => b[hd].links[0] = Link::Block(place.0),
        }
        places.push(place);
    };

    if layout.can {
        let bus_name = push(&mut b, mdf::text("CAN"));
        // Source: a bus (2), CAN (2).
        let si = push(&mut b, Block::new(b"##SI", vec![Link::Block(bus_name), Link::None, Link::None], Fields::default().u8(2).u8(2).zeros(6).0));
        for (frame, size) in [(data_frame(), DATA_FRAME), (remote_frame(), REMOTE_FRAME)] {
            let first = channels(&mut b, &[timestamp(), frame], Link::Block(unit_s));
            let name = push(&mut b, mdf::text("CAN"));
            // Flags: bus event (bit 1), plain bus event (bit 2).
            let links = vec![Link::None, first, Link::Block(name), Link::Block(si), Link::None, Link::None];
            let (dg, cg) = group(&mut b, 0b110, size, links);
            chain(&mut b, &mut places, (dg, cg, size));
        }
    }

    for g in &layout.groups {
        let place = signal_group(&mut b, g, Link::Block(unit_s));
        chain(&mut b, &mut places, place);
    }
    (b, places, unit_s)
}

#[cfg(test)]
mod tests;
