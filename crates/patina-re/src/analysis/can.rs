//! CAN identifier tables in a controller's image.
//!
//! A controller's CAN setup keeps the identifiers of the messages it sends and receives in a
//! table: one entry per message, the identifier at a fixed place in each entry, stored plainly
//! (an 11-bit number) or already shifted into a CAN controller's register layout (Renesas HCAN:
//! bits 15..5 of a 16-bit word). Tables are found from identifiers already known (a message
//! set's): a table is reported where at least three known identifiers sit at a common spacing.
//!
//! The rest of each entry is learned from what is known about those messages: a byte that
//! equals every known message's length is the length field; a byte with one value for every
//! known message this controller sends and another for every one it receives is the direction.
//! Those fields then say, for the identifiers nobody has described yet, how long they are and
//! which way they go.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::Image;

/// How identifiers are stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Encoding {
    /// The identifier as a 16-bit number.
    Plain,
    /// Shifted left by 5 (Renesas HCAN message-box layout).
    Hcan,
}

impl Encoding {
    fn decode(self, w: u16) -> Option<u16> {
        let id = match self {
            Encoding::Plain => w,
            Encoding::Hcan if w & 0x1f == 0 => w >> 5,
            Encoding::Hcan => return None,
        };
        (0x010..=0x7ff).contains(&id).then_some(id)
    }

    fn encode(self, id: u16) -> u16 {
        match self {
            Encoding::Plain => id,
            Encoding::Hcan => id << 5,
        }
    }
}

/// What is known about a message beforehand.
#[derive(Debug, Clone, Copy)]
pub struct Known {
    pub id: u16,
    /// Whether the controller being studied sends it (`Some(false)`: it receives it).
    pub sent: Option<bool>,
    pub dlc: Option<u8>,
}

/// A field of the entries, learned from the known messages. `offset` counts from the
/// identifier's first byte.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Field {
    pub offset: i8,
    /// A length or a direction.
    pub kind: FieldKind,
    /// For a direction: the value for messages this controller sends, and for those it
    /// receives.
    pub sent: Option<u8>,
    pub received: Option<u8>,
    /// Known messages the field was checked against.
    pub checked: usize,
    /// Known messages it disagrees with (for a length: the image's length differs from the
    /// message set's, so one of them is wrong for this controller).
    pub disagree: Vec<u16>,
}

/// What a field of the entries holds. Ordered as the fields are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    /// Whether the controller sends the message or receives it.
    Direction,
    /// The message's length (its DLC).
    Length,
}

/// One entry of a table.
#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub at: u64,
    pub id: u16,
    pub known: bool,
    /// From the learned fields.
    pub dlc: Option<u8>,
    pub sent: Option<bool>,
    /// The direction field's value, when it is neither the "sent" nor the "received" one.
    pub other: Option<u8>,
}

/// A table of identifiers.
#[derive(Debug, Clone, Serialize)]
pub struct IdTable {
    pub at: u64,
    /// Bytes from one entry to the next.
    pub stride: u8,
    pub encoding: Encoding,
    pub entries: Vec<Entry>,
    /// Empty slots between entries (identifier 0 or all ones).
    pub empty: usize,
    pub known: usize,
    pub fields: Vec<Field>,
}

const STRIDES: [u8; 11] = [2, 4, 6, 8, 10, 12, 14, 16, 20, 24, 32];
/// Fewest entries in a table.
const MIN_ENTRIES: usize = 3;
/// Fewest known identifiers in a table.
const MIN_KNOWN: usize = 3;
/// Empty slots in a row a table may have.
const MAX_GAP: usize = 4;

/// Tables holding at least three of the `known` identifiers at a common spacing, with the fields
/// of their entries learned from what is known.
pub fn find(image: &Image, known: &[Known]) -> Vec<IdTable> {
    let by_id: BTreeMap<u16, Known> = known.iter().map(|k| (k.id, *k)).collect();
    let mut found: BTreeMap<(Encoding, u8, u64), IdTable> = BTreeMap::new();
    for enc in [Encoding::Plain, Encoding::Hcan] {
        for &k in by_id.keys() {
            let needle = enc.encode(k).to_be_bytes();
            let hits: Vec<u64> = image.bytes.windows(2).enumerate().filter(|(i, w)| i % 2 == 0 && *w == needle).map(|(i, _)| image.base + i as u64).collect();
            for hit in hits {
                for &s in &STRIDES {
                    if let Some(t) = table_at(image, enc, s, hit, &by_id) {
                        found.entry((enc, s, t.at)).or_insert(t);
                    }
                }
            }
        }
    }
    // The same table read at another stride or from another start: keep the reading with the
    // most known identifiers, then the densest.
    let mut tables: Vec<IdTable> = found.into_values().collect();
    tables.sort_by(|a, b| b.known.cmp(&a.known).then(a.stride.cmp(&b.stride)).then(a.at.cmp(&b.at)));
    let mut out: Vec<IdTable> = Vec::new();
    for t in tables {
        let shared = |o: &IdTable| t.entries.iter().filter(|e| o.entries.iter().any(|f| f.at == e.at)).count();
        if !out.iter().any(|o| shared(o) * 2 >= t.known.max(2)) {
            out.push(t);
        }
    }
    out.sort_by_key(|t| t.at);
    out
}

/// The table read at stride `s` through `hit`, if it looks like one.
fn table_at(image: &Image, enc: Encoding, s: u8, hit: u64, by_id: &BTreeMap<u16, Known>) -> Option<IdTable> {
    let step = u64::from(s);
    let raw = |a: u64| image.u16(a);
    let empty = |a: u64| matches!(raw(a), Some(0) | Some(0xffff));
    let id = |a: u64| raw(a).and_then(|w| enc.decode(w));
    // Walk out each way over identifiers, allowing short runs of empty slots.
    let walk = |from: u64, back: bool| -> Vec<u64> {
        let mut at = Vec::new();
        let mut gap = 0;
        let mut a = from;
        loop {
            let next = if back { a.checked_sub(step).filter(|&x| x >= image.base) } else { Some(a + step) };
            let Some(n) = next else { break };
            a = n;
            if id(a).is_some() {
                at.push(a);
                gap = 0;
            } else if empty(a) && gap < MAX_GAP {
                gap += 1;
            } else {
                break;
            }
            if at.len() > 256 {
                break;
            }
        }
        at
    };
    let mut addrs = walk(hit, true);
    addrs.reverse();
    addrs.push(hit);
    addrs.extend(walk(hit, false));
    let ids: Vec<u16> = addrs.iter().filter_map(|&a| id(a)).collect();
    let distinct: BTreeSet<u16> = ids.iter().copied().collect();
    // Distinct known identifiers: a calibration value that happens to equal one (0x280 = 640)
    // repeated down a table is still one.
    let n_known = distinct.iter().filter(|i| by_id.contains_key(i)).count();
    let round = ids.iter().filter(|&&i| i % 0x10 == 0).count();
    let steps: BTreeSet<i32> = ids.windows(2).map(|w| i32::from(w[1]) - i32::from(w[0])).collect();
    let rising = ids.windows(2).all(|w| w[1] > w[0]);
    if ids.len() < MIN_ENTRIES
        || n_known < MIN_KNOWN
        || n_known * 10 < ids.len()                 // a few known values in a heap of data
        || (enc == Encoding::Plain && n_known * 5 < ids.len()) // small numbers are everywhere
        || distinct.len() * 5 < ids.len() * 4       // one value over and over
        || steps.len() == 1                         // counting numbers
        || (round * 5 >= ids.len() * 3 && n_known * 2 < ids.len()) // an axis of round numbers
        || (rising && ids.len() >= 8 && n_known * 2 < ids.len())
    {
        return None;
    }
    let empty_slots = (addrs[0]..=*addrs.last()?).step_by(s as usize).filter(|&a| empty(a)).count();
    let fields = learn(image, &addrs, s, &ids, by_id);
    let byte = |a: u64, d: i8| image.u8((a as i64 + i64::from(d)) as u64);
    let dlc_at = fields.iter().find(|f| f.kind == FieldKind::Length).map(|f| f.offset);
    let dir = fields.iter().find(|f| f.kind == FieldKind::Direction);
    let entries = addrs
        .iter()
        .zip(&ids)
        .map(|(&a, &i)| Entry {
            at: a,
            id: i,
            known: by_id.contains_key(&i),
            dlc: dlc_at.and_then(|d| byte(a, d)).filter(|&v| v <= 8),
            other: dir.and_then(|f| byte(a, f.offset).filter(|v| Some(*v) != f.sent && Some(*v) != f.received)),
            sent: dir.and_then(|f| {
                let v = byte(a, f.offset)?;
                if Some(v) == f.sent {
                    Some(true)
                } else if Some(v) == f.received {
                    Some(false)
                } else {
                    None
                }
            }),
        })
        .collect();
    Some(IdTable { at: addrs[0], stride: s, encoding: enc, entries, empty: empty_slots, known: n_known, fields })
}

/// Fields of the entries that agree with every known message: length and direction.
fn learn(image: &Image, addrs: &[u64], s: u8, ids: &[u16], by_id: &BTreeMap<u16, Known>) -> Vec<Field> {
    let mut out = Vec::new();
    let span = i16::from(s) - 2;
    let byte = |a: u64, d: i16| image.u8((a as i64 + i64::from(d)) as u64);
    for d in -span..=span + 1 {
        if d == 0 || d == 1 {
            continue;
        }
        // Length: equal to most of the known lengths (at least three, of two different lengths), every
        // value a possible length.
        let lens: Vec<(u16, u8, u8)> = addrs.iter().zip(ids).filter_map(|(&a, i)| Some((*i, byte(a, d)?, by_id.get(i)?.dlc?))).collect();
        let agree: Vec<_> = lens.iter().filter(|(_, v, l)| v == l).collect();
        let all_small = addrs.iter().all(|&a| byte(a, d).is_some_and(|v| v <= 8));
        if all_small && agree.len() >= 3 && agree.len() * 2 > lens.len() && agree.iter().map(|x| x.2).collect::<BTreeSet<_>>().len() >= 2 {
            let disagree = lens.iter().filter(|(_, v, l)| v != l).map(|x| x.0).collect();
            out.push(Field { offset: d as i8, kind: FieldKind::Length, sent: None, received: None, checked: lens.len(), disagree });
        }
        // Direction: one value for every known sent message, another for every received one.
        let mut sent = BTreeSet::new();
        let mut recv = BTreeSet::new();
        for (&a, i) in addrs.iter().zip(ids) {
            if let (Some(v), Some(k)) = (byte(a, d), by_id.get(i)) {
                match k.sent {
                    Some(true) => sent.insert(v),
                    Some(false) => recv.insert(v),
                    None => false,
                };
            }
        }
        if let ([sv], [rv]) = (sent.iter().copied().collect::<Vec<_>>().as_slice(), recv.iter().copied().collect::<Vec<_>>().as_slice()) {
            let checked = addrs.iter().zip(ids).filter(|(_, i)| by_id.get(i).is_some_and(|k| k.sent.is_some())).count();
            if sv != rv && checked >= 3 {
                out.push(Field { offset: d as i8, kind: FieldKind::Direction, sent: Some(*sv), received: Some(*rv), checked, disagree: Vec::new() });
            }
        }
    }
    // The nearest field of each kind (the identifier's own entry, not a neighbour's).
    let mut best: BTreeMap<FieldKind, Field> = BTreeMap::new();
    for f in out {
        let e = best.entry(f.kind).or_insert(f.clone());
        if (f.checked, -i16::from(f.offset).abs()) > (e.checked, -i16::from(e.offset).abs()) {
            *e = f;
        }
    }
    best.into_values().collect()
}

// ---------------------------------------------------------------- following messages

use crate::{analysis::code, analysis::flow};

/// What a controller does with one message it receives.
#[derive(Debug, Clone, Serialize)]
pub struct MessageFlow {
    pub id: u16,
    /// The controller sends it (else receives it).
    pub sent: bool,
    /// Which of the table's CAN channels carries it (0: the first).
    pub channel: usize,
    /// Its place in its channel's part of the message table (the CAN controller's message box).
    pub mailbox: Option<u64>,
    pub dispatch: Vec<flow::Dispatch>,
    /// The routines traced: those reading a received message's buffer, or filling a sent one's.
    pub handlers: Vec<u64>,
    /// Where its bytes are kept, and how many.
    pub buffer: Option<(u32, u8)>,
    /// How the buffer was found.
    pub buffer_from: BufferFrom,
    pub writes: Vec<flow::Write>,
    /// For a sent message: the stores filling its buffer, with what each value is made of.
    pub fills: Vec<flow::Fill>,
    pub compares: Vec<flow::Compare>,
    pub calls: Vec<flow::CallUse>,
    /// Bytes no handler reads (received) or no routine fills (sent).
    pub unused: Vec<u8>,
}

/// How a message's buffer was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BufferFrom {
    /// From its channel's record layout, learned from the other messages'.
    Layout,
    /// Not found: no layout for its channel and direction, or no message box.
    None,
}

impl std::fmt::Display for BufferFrom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            BufferFrom::Layout => "layout",
            BufferFrom::None => "none",
        })
    }
}

/// The base address the code indexes the table from: the most used code constant at or just
/// before the first entry.
pub fn table_base(image: &Image, t: &IdTable) -> u64 {
    table_bases(image, t)[0]
}

/// The bases the code indexes the table from, lowest first: a table can hold the message boxes
/// of more than one CAN channel, each indexed from its own base (the most used constant before
/// the first entry, then constants inside the table the code uses more than once, a whole
/// number of entries further on).
fn table_bases(image: &Image, t: &IdTable) -> Vec<u64> {
    let main = main_base(image, t);
    let last = t.entries.last().map_or(t.at, |e| e.at);
    let stride = u64::from(t.stride.max(1));
    let mut count: BTreeMap<u32, usize> = BTreeMap::new();
    for c in code::constants_in(image, main as u32 + 1, last as u32) {
        *count.entry(c.value).or_default() += 1;
    }
    let mut out = vec![main];
    out.extend(count.into_iter().filter(|&(v, n)| n >= 2 && (u64::from(v) - main).is_multiple_of(stride)).map(|(v, _)| u64::from(v)));
    out
}

fn main_base(image: &Image, t: &IdTable) -> u64 {
    let first = t.entries.first().map_or(t.at, |e| e.at);
    let lo = first.saturating_sub(u64::from(t.stride) * 16) as u32;
    let mut count: BTreeMap<u32, usize> = BTreeMap::new();
    for c in code::constants_in(image, lo, first as u32) {
        *count.entry(c.value).or_default() += 1;
    }
    count.into_iter().filter(|(v, _)| (first - u64::from(*v)).is_multiple_of(2)).max_by_key(|(v, n)| (*n, *v)).map_or(first, |(v, _)| u64::from(v))
}

/// RAM constants the code loads close to where it loads the table's base: arrays indexed by
/// message box alongside the table (receive records among them).
fn record_candidates(image: &Image, base: u64) -> BTreeSet<u32> {
    let mut out = BTreeSet::new();
    for c in code::constants_in(image, base as u32, base as u32) {
        for c2 in code::constants_in_span(image, c.at.saturating_sub(0x60), c.at + 0x60) {
            if (crate::sh::ONCHIP_BASE..crate::sh::sh7058::chip::IO_BASE).contains(&c2.value) {
                out.insert(c2.value);
            }
        }
    }
    out
}

/// The calibration area, from the tables the code looks up and the message table: code is
/// outside it.
pub fn data_span(image: &Image, t: &IdTable) -> (u64, u64) {
    let (lo, hi) = flow::calibration_span(image);
    let first = t.at;
    let last = t.entries.last().map_or(t.at, |e| e.at + 2);
    if lo >= hi { (first, last) } else { (lo.min(first), hi.max(last)) }
}

/// Routines touching a block of `len` bytes at `x` in `map` (an [`flow::Index`] side):
/// routine → distinct addresses touched.
fn touchers(map: &BTreeMap<u32, Vec<(u64, u64)>>, x: u32, len: u8) -> BTreeMap<u64, BTreeSet<u32>> {
    let mut m: BTreeMap<u64, BTreeSet<u32>> = BTreeMap::new();
    for (a, v) in map.range(x..x.saturating_add(u32::from(len))) {
        for (r, _) in v {
            m.entry(*r).or_default().insert(*a);
        }
    }
    m
}

/// A message buffer layout: record base, offset of the data in a record, record size.
type Layout = (u32, u32, u32);

/// The layout under which most of `msgs` (message box, length, routines it is dispatched to)
/// have a block one to four routines of their own touch (`map`: reads for received messages,
/// writes for sent ones) at two bytes or more, more where those include its dispatch target;
/// ties go to blocks holding most of what their routines touch, least running past the end.
fn learn_layout(cands: &BTreeSet<u32>, msgs: &[(u64, u8, BTreeSet<u64>)], map: &BTreeMap<u32, Vec<(u64, u64)>>) -> Option<Layout> {
    let mut best: Option<(Layout, i64)> = None;
    for &rb in cands {
        for size in [8u32, 10, 12, 16] {
            for off in 0..=(size - 8) {
                let l = (rb, off, size);
                let (score, fit) = layout_score(l, msgs, map);
                // Messages explained, and how well: eight bytes of fit count as a message, so
                // an offset explaining one more message by chance (a routine touching the
                // header byte before) does not beat one whose routines line up with the bytes.
                let rank = 8 * score as i64 + fit;
                if score >= 2 && best.is_none_or(|b| rank > b.1) {
                    best = Some((l, rank));
                }
            }
        }
    }
    best.map(|b| b.0)
}

/// How well a layout explains `msgs` (see [`learn_layout`]): (score, fit).
fn layout_score((rb, off, size): Layout, msgs: &[(u64, u8, BTreeSet<u64>)], map: &BTreeMap<u32, Vec<(u64, u64)>>) -> (usize, i64) {
    let at = |m: u64| rb.wrapping_add(off).wrapping_add(size * m as u32);
    // Routines touching most of the messages' records (copying or clearing them all) say
    // nothing about where a message's bytes are.
    let mut seen: BTreeMap<u64, usize> = BTreeMap::new();
    for (m, len, _) in msgs {
        for r in touchers(map, at(*m), *len).into_keys() {
            *seen.entry(r).or_default() += 1;
        }
    }
    let generic = |r: &u64| msgs.len() >= 4 && 2 * seen.get(r).copied().unwrap_or(0) > msgs.len();
    let (mut score, mut fit) = (0, 0i64);
    for (m, len, dispatched) in msgs {
        let x = at(*m);
        let inside = touchers(map, x, *len);
        let h: BTreeSet<u64> = inside.iter().filter(|(r, a)| a.len() >= 2 && !generic(r)).map(|(r, _)| *r).collect();
        if (1..=4).contains(&h.len()) {
            score += 1;
            if h.iter().any(|r| dispatched.contains(r)) {
                score += 2;
            }
            let after = touchers(map, x.wrapping_add(u32::from(*len)), 4);
            for r in &h {
                fit += inside[r].len() as i64;
                fit -= 2 * after.get(r).map_or(0, |a| a.len() as i64);
                // A message's routine starts at its first byte.
                if inside[r].first() == Some(&x) {
                    fit += 2;
                }
            }
        }
    }
    (score, fit)
}

/// Follow the messages `ids` of table `t`. A message the controller receives is followed from
/// its receive buffer to the RAM its signals are stored in; one it sends, from the RAM and
/// calibration its bytes are computed from to its transmit buffer. `data` is the calibration
/// area (see [`data_span`]); `idx` the code's [`flow::index`].
pub fn message_flows(image: &Image, t: &IdTable, ids: &[u16], data: (u64, u64), idx: &flow::Index) -> Vec<MessageFlow> {
    let boxes = Boxes { t, bases: table_bases(image, t) };
    // Each layout is learned from every message of its direction, not only those asked for: a
    // few messages cannot tell layouts apart.
    let (rx, tx) = (boxes.side(ids, false), boxes.side(ids, true));
    // Routines the code hands each received message to after comparing its identifier.
    let dispatched: BTreeMap<u16, BTreeSet<u64>> =
        rx.iter().map(|&id| (id, flow::dispatch(image, data, boxes.word(id)).iter().map(|d| d.handler.unwrap_or(d.path)).collect())).collect();
    let layouts = layouts(image, &boxes, (&rx, &tx), &dispatched, idx);
    ids.iter().map(|&id| message_flow(image, &boxes, id, &layouts, data, idx)).collect()
}

/// A table with the bases of its channels: where each message's box is, and what the table
/// says of it.
struct Boxes<'a> {
    t: &'a IdTable,
    bases: Vec<u64>,
}

impl Boxes<'_> {
    /// The identifier as the code holds it.
    fn word(&self, id: u16) -> u32 {
        u32::from(self.t.encoding.encode(id))
    }

    fn entry(&self, id: u16) -> Option<&Entry> {
        self.t.entries.iter().find(|e| e.id == id)
    }

    /// (channel, message box): boxes count from their channel's base.
    fn place(&self, id: u16) -> Option<(usize, u64)> {
        self.entry(id).map(|e| {
            let g = self.bases.iter().rposition(|&b| b <= e.at).unwrap_or(0);
            (g, (e.at.saturating_sub(self.bases[g])) / u64::from(self.t.stride))
        })
    }

    fn mailbox_of(&self, id: u16) -> Option<u64> {
        self.place(id).map(|p| p.1)
    }

    fn channel_of(&self, id: u16) -> usize {
        self.place(id).map_or(0, |p| p.0)
    }

    fn len_of(&self, id: u16) -> u8 {
        self.entry(id).and_then(|e| e.dlc).unwrap_or(8).max(1)
    }

    fn sent_of(&self, id: u16) -> bool {
        self.entry(id).and_then(|e| e.sent) == Some(true)
    }

    /// Every message of the table sent (or received), and those of `ids` going that way.
    fn side(&self, ids: &[u16], sent: bool) -> Vec<u16> {
        let mut all: Vec<u16> = self.t.entries.iter().filter(|e| (e.sent == Some(true)) == sent).map(|e| e.id).collect();
        for &i in ids {
            if self.sent_of(i) == sent && !all.contains(&i) {
                all.push(i);
            }
        }
        all
    }

    /// The messages of `list` as (message box, length, routines dispatched to), as
    /// [`learn_layout`] takes them.
    fn msgs(&self, list: &[u16], dispatched: &BTreeMap<u16, BTreeSet<u64>>) -> Vec<(u64, u8, BTreeSet<u64>)> {
        list.iter().filter_map(|&id| Some((self.mailbox_of(id)?, self.len_of(id), dispatched.get(&id).cloned().unwrap_or_default()))).collect()
    }
}

/// Each channel keeps its messages in records of its own: a layout per channel and direction,
/// as (received, sent).
fn layouts(
    image: &Image,
    boxes: &Boxes,
    (rx, tx): (&[u16], &[u16]),
    dispatched: &BTreeMap<u16, BTreeSet<u64>>,
    idx: &flow::Index,
) -> Vec<(Option<Layout>, Option<Layout>)> {
    (0..boxes.bases.len())
        .map(|g| {
            let cands = record_candidates(image, boxes.bases[g]);
            let of = |list: &[u16]| -> Vec<u16> { list.iter().copied().filter(|&i| boxes.channel_of(i) == g).collect() };
            let rx_layout = learn_layout(&cands, &boxes.msgs(&of(rx), dispatched), &idx.reads);
            // Sent messages are written, usually into the same records received ones are read
            // from: that layout is kept when the sent messages' records have fill routines of
            // their own under it (a layout learned from writes alone can follow routines
            // clearing whole areas).
            let tx_msgs = boxes.msgs(&of(tx), dispatched);
            let tx_layout = match rx_layout {
                Some(l) if 2 * layout_score(l, &tx_msgs, &idx.writes).0 >= tx_msgs.len().max(2) => Some(l),
                _ => learn_layout(&cands, &tx_msgs, &idx.writes).or(rx_layout),
            };
            (rx_layout, tx_layout)
        })
        .collect()
}

/// One message: its box, dispatch and buffer under its channel's layout, then what the
/// routines handling the buffer do with it.
fn message_flow(image: &Image, boxes: &Boxes, id: u16, layouts: &[(Option<Layout>, Option<Layout>)], data: (u64, u64), idx: &flow::Index) -> MessageFlow {
    let sent = boxes.sent_of(id);
    let mailbox = boxes.mailbox_of(id);
    let len = boxes.len_of(id);
    let dispatch = flow::dispatch(image, data, boxes.word(id));
    let channel = boxes.channel_of(id);
    let layout = if sent { layouts[channel].1 } else { layouts[channel].0 };
    let buffer = layout.zip(mailbox).map(|((rb, off, size), m)| (rb.wrapping_add(off).wrapping_add(size * m as u32), len));
    let mut f = MessageFlow {
        id,
        sent,
        channel,
        mailbox,
        dispatch,
        handlers: Vec::new(),
        buffer,
        buffer_from: if buffer.is_some() { BufferFrom::Layout } else { BufferFrom::None },
        writes: Vec::new(),
        fills: Vec::new(),
        compares: Vec::new(),
        calls: Vec::new(),
        unused: (0..len).collect(),
    };
    if let Some(buf) = buffer {
        let slots = find_handlers(image, &mut f, buf, idx);
        let traces = handler_traces(image, &f.handlers, &slots, buf);
        gather(&mut f, traces, buf);
    }
    f
}

/// The routines touching the buffer `buf` into `f.handlers`, with the code a received message
/// is dispatched to that reaches it through a pointer on the stack; returns the stack slot
/// each of those takes the pointer from.
fn find_handlers(image: &Image, f: &mut MessageFlow, buf: (u32, u8), idx: &flow::Index) -> BTreeMap<u64, i32> {
    let sent = f.sent;
    let map = if sent { &idx.writes } else { &idx.reads };
    f.handlers = touchers(map, buf.0, buf.1).into_keys().collect();
    // Code the message is dispatched to that reaches the buffer through a pointer its
    // caller left on the stack (a handler inline in the dispatcher, say): each stack slot
    // it reads unwritten is tried as that pointer, the one making it read the buffer kept.
    let mut slots: BTreeMap<u64, i32> = BTreeMap::new();
    if !sent {
        for d in &f.dispatch {
            let p = d.handler.unwrap_or(d.path);
            if f.handlers.contains(&p) {
                continue;
            }
            let t0 = flow::trace(image, p, Some(buf), &[]);
            if !t0.reads.is_empty() {
                f.handlers.push(p);
                continue;
            }
            let best = t0.entry_slots.iter().map(|&s| (flow::trace_with(image, p, Some(buf), &[], &[(s, buf.0)]).reads.len(), s)).max();
            if let Some((_, s)) = best.filter(|b| b.0 > 0) {
                f.handlers.push(p);
                slots.insert(p, s);
            }
        }
    }
    // A message box can carry more than one message, each read (or filled) by its own
    // routine, which the code picks by comparing the identifier: where it does, keep the
    // one picked for this message.
    let picked: BTreeSet<u64> = f.dispatch.iter().map(|d| d.handler.unwrap_or(d.path)).collect();
    if f.handlers.iter().any(|h| picked.contains(h)) {
        f.handlers.retain(|h| picked.contains(h));
    }
    slots
}

/// Each of `handlers` traced over the buffer (from its stack slot, if it takes the buffer
/// from one), less those starting inside another.
fn handler_traces(image: &Image, handlers: &[u64], slots: &BTreeMap<u64, i32>, buf: (u32, u8)) -> Vec<(u64, flow::Trace)> {
    let traces: Vec<(u64, flow::Trace)> = handlers
        .iter()
        .map(|&h| {
            let stack: Vec<(i32, u32)> = slots.get(&h).map(|&s| vec![(s, buf.0)]).unwrap_or_default();
            (h, flow::trace_with(image, h, Some(buf), &[], &stack))
        })
        .collect();
    // A place inside another of the routines (the code branches or calls into the
    // middle of it) is part of that routine: followed from there, it misses what the
    // routine does before, so only the routine itself is kept.
    let inside = |h: u64| traces.iter().any(|(o, t)| *o < h && h < t.end);
    traces.iter().filter(|(h, _)| !inside(*h)).cloned().collect()
}

/// The traces' findings into `f`: the fills of a sent message, or the writes, compares and
/// calls of a received one, each once, and the buffer's bytes nothing uses.
fn gather(f: &mut MessageFlow, traces: Vec<(u64, flow::Trace)>, buf: (u32, u8)) {
    f.handlers = traces.iter().map(|(h, _)| *h).collect();
    let mut used = BTreeSet::new();
    for (_, tr) in traces {
        if f.sent {
            for x in &tr.fills {
                used.extend(x.bytes.iter().copied());
            }
            f.fills.extend(tr.fills);
        } else {
            for r in &tr.reads {
                used.extend(r.1.iter().copied());
            }
            f.writes.extend(tr.writes);
            f.compares.extend(tr.compares);
            f.calls.extend(tr.calls);
        }
    }
    f.unused = (0..buf.1).filter(|b| !used.contains(b)).collect();
    // Stores back into the buffer itself (clearing flags in place) are not signals.
    f.writes.retain(|w| w.addr.is_none_or(|x| !(buf.0..buf.0 + u32::from(buf.1)).contains(&x)));
    // A routine reached from two places is traced twice: keep each finding once.
    f.writes.sort_by_key(|w| w.at);
    f.writes.dedup_by_key(|w| w.at);
    f.fills.sort_by_key(|w| w.at);
    f.fills.dedup_by_key(|w| w.at);
    f.compares.sort_by_key(|c| c.at);
    f.compares.dedup_by_key(|c| c.at);
}

/// The constant `value` (a number or `one_of(…)`) limited to the bits of `mask`.
fn restrict(value: &str, mask: u8) -> String {
    let vals: Vec<String> = match flow::call_inner(value, "one_of") {
        Some(l) => flow::split_top(l, ", ").into_iter().map(str::to_string).collect(),
        None => vec![value.to_string()],
    };
    let mut out: Vec<u32> = Vec::new();
    for v in vals {
        let n = if v == "0" { 0 } else { hex_const(&v).unwrap_or(0) };
        let n = n & u32::from(mask);
        if !out.contains(&n) {
            out.push(n);
        }
    }
    let show = |n: &u32| if *n == 0 { "0".to_string() } else { format!("{n:#x}") };
    match out.as_slice() {
        [one] => show(one),
        _ => format!("one_of({})", out.iter().map(show).collect::<Vec<_>>().join(", ")),
    }
}

/// A signal of a sent message: the bits it occupies and what fills them.
#[derive(Debug, Clone, Serialize)]
pub struct Signal {
    /// The bytes it spans, first (most significant) first.
    pub bytes: Vec<u8>,
    /// The bits it occupies in each of those bytes.
    pub masks: Vec<u8>,
    /// What is stored there: an expression over RAM (`mem16[…]`), calibration, calls and
    /// constants; `one_of(…)` for flag values set in different places.
    pub value: String,
    pub sources: Vec<u32>,
    /// The stores that fill it.
    pub at: Vec<u64>,
}

/// Whether `e` mentions byte `k` of the buffer itself (`Bk` or `sBk`, not `Bk_…`).
fn refs_byte(e: &str, k: u8) -> bool {
    let tok = format!("B{k}");
    let b = e.as_bytes();
    let mut from = 0;
    while let Some(p) = e[from..].find(&tok) {
        let at = from + p;
        let end = at + tok.len();
        let before_ok = at == 0 || !b[at - 1].is_ascii_alphanumeric() || (b[at - 1] == b's' && (at < 2 || !b[at - 2].is_ascii_alphanumeric()));
        let after_ok = end >= b.len() || !(b[end].is_ascii_digit() || b[end] == b'_');
        if before_ok && after_ok {
            return true;
        }
        from = end;
    }
    false
}

fn hex_const(e: &str) -> Option<u32> {
    u32::from_str_radix(e.strip_prefix("0x")?, 16).ok()
}

/// The bits of a byte an OR-ed part can set.
fn part_mask(p: &str) -> u8 {
    if let Some(c) = hex_const(p) {
        return c as u8;
    }
    if let Some(l) = flow::call_inner(p, "one_of") {
        return flow::split_top(l, ", ").iter().filter_map(|c| hex_const(c)).fold(0u32, |a, c| a | c) as u8;
    }
    if let Some(inner) = flow::call_inner(p, "") {
        let and = flow::split_top(inner, " & ");
        if and.len() == 2
            && let Some(m) = hex_const(and[1])
        {
            return m as u8;
        }
        let shl = flow::split_top(inner, " << ");
        if shl.len() == 2
            && let Ok(n) = shl[1].parse::<u32>()
        {
            return ((u32::from(part_mask(shl[0])) << n) & 0xff) as u8;
        }
    }
    0xff
}

/// A one-byte store's value as fields: (bits, what sets them), applied in order; bits the
/// value keeps from the byte itself are not listed. `None`: not understood.
fn decompose(e: &str, k: u8) -> Option<Vec<(u8, String)>> {
    let me = [format!("B{k}"), format!("sB{k}")];
    if me.iter().any(|m| m == e) {
        return Some(Vec::new());
    }
    if !refs_byte(e, k) {
        return Some(vec![(0xff, e.to_string())]);
    }
    let inner = flow::call_inner(e, "")?;
    let ors = flow::split_top(inner, " | ");
    if ors.len() >= 2 {
        let mut f = Vec::new();
        for p in ors.iter().filter(|p| refs_byte(p, k)) {
            f.extend(decompose(p, k)?);
        }
        for p in ors.iter().filter(|p| !refs_byte(p, k)) {
            f.push((part_mask(p), p.to_string()));
        }
        return Some(f);
    }
    let ands = flow::split_top(inner, " & ");
    if ands.len() == 2 {
        let m = hex_const(ands[1])? as u8;
        let mut f = decompose(ands[0], k)?;
        for x in &mut f {
            x.0 &= m;
        }
        f.retain(|x| x.0 != 0);
        if !m != 0 {
            f.push((!m, "0".into()));
        }
        return Some(f);
    }
    None
}

/// `(y >> 8)`, `((y >> 8) & m)`, with `y` possibly `(y & 0xffff)`: the `y` whose high byte it is.
fn high_byte_of(c: &str) -> Option<String> {
    let mut e = c.to_string();
    if let Some(inner) = flow::call_inner(&e, "") {
        let and = flow::split_top(inner, " & ");
        if and.len() == 2 && hex_const(and[1]).is_some() {
            e = and[0].to_string();
        }
    }
    let inner = flow::call_inner(&e, "")?;
    let shr = flow::split_top(inner, " >> ");
    if shr.len() != 2 || shr[1] != "8" {
        return None;
    }
    let mut y = shr[0].to_string();
    if let Some(i2) = flow::call_inner(&y, "") {
        let and = flow::split_top(i2, " & ");
        if and.len() == 2 && and[1] == "0xffff" {
            y = and[0].to_string();
        }
    }
    Some(y)
}

/// Signed and unsigned loads read alike once stored into fewer bits than they hold.
fn unsign(e: &str) -> String {
    e.replace("smem", "mem").replace("sB", "B")
}

/// The signals of a sent message, from the stores that fill its buffer: each byte's fields,
/// then a byte holding the high bits of a value next to one holding its low byte joined into
/// one signal.
pub fn sent_signals(f: &MessageFlow) -> Vec<Signal> {
    let len = f.buffer.map_or(8, |b| b.1);
    // (bits, value, sources, stores)
    type Part = (u8, String, BTreeSet<u32>, Vec<u64>);
    let mut bytes: Vec<Vec<Part>> = vec![Vec::new(); usize::from(len)];
    let mut wide: Vec<Signal> = Vec::new();
    for x in &f.fills {
        let k = x.bytes.first().copied().unwrap_or(0);
        if x.size > 1 {
            wide.push(Signal { bytes: x.bytes.clone(), masks: vec![0xff; x.bytes.len()], value: x.value.clone(), sources: x.sources.clone(), at: vec![x.at] });
            continue;
        }
        let Some(slot) = bytes.get_mut(usize::from(k)) else { continue };
        // Within one store, a later field (an or) overrides the bits an earlier one (an and)
        // cleared.
        let mut fields: Vec<(u8, String)> = Vec::new();
        for (m, c) in decompose(&x.value, k).unwrap_or_else(|| vec![(0xff, x.value.clone())]) {
            for f in &mut fields {
                if f.0 & m != 0 {
                    let left = f.0 & !m;
                    if f.1 == "0" || hex_const(&f.1).is_some() || f.1.starts_with("one_of(") {
                        f.1 = restrict(&f.1, left);
                    }
                    f.0 = left;
                }
            }
            fields.retain(|f| f.0 != 0);
            fields.push((m, c));
        }
        // Constants written to overlapping bits in different places (on different paths) are
        // compared bit field by bit field: both sides are split where the other's fields end.
        let constant = |s: &str| s == "0" || hex_const(s).is_some() || s.starts_with("one_of(");
        let mut pieces: Vec<(u8, String)> = Vec::new();
        for (m, c) in fields {
            if m == 0 || !constant(&c) {
                pieces.push((m, c));
                continue;
            }
            let mut split: Vec<(u8, String)> = Vec::new();
            for p in slot.iter() {
                if constant(&p.1) && p.0 & m != 0 && p.0 != m {
                    let (inner, outer) = (p.0 & m, p.0 & !m);
                    split.push((inner, restrict(&p.1, inner)));
                    if outer != 0 {
                        split.push((outer, restrict(&p.1, outer)));
                    }
                }
            }
            if !split.is_empty() {
                slot.retain(|p| !(constant(&p.1) && p.0 & m != 0 && p.0 != m));
                for (pm, pc) in split {
                    slot.push((pm, pc, BTreeSet::new(), Vec::new()));
                }
            }
            let mut rest = m;
            for p in slot.iter() {
                if constant(&p.1) && p.0 & rest == p.0 && p.0 != m {
                    pieces.push((p.0, restrict(&c, p.0)));
                    rest &= !p.0;
                }
            }
            if rest != 0 {
                pieces.push((rest, if rest == m { c } else { restrict(&c, rest) }));
            }
        }
        for (m, c) in pieces {
            if m == 0 {
                continue;
            }
            let src: BTreeSet<u32> = x.sources.iter().copied().collect();
            // The same bits set to constants in two places: a flag taking either value.
            if let Some(prev) = slot.iter_mut().find(|p| p.0 == m && constant(&p.1) && constant(&c) && p.1 != c) {
                let mut vals: Vec<String> = Vec::new();
                for s in [prev.1.clone(), c.clone()] {
                    match flow::call_inner(&s, "one_of") {
                        Some(l) => vals.extend(flow::split_top(l, ", ").into_iter().map(str::to_string)),
                        None => vals.push(s),
                    }
                }
                let mut seen = BTreeSet::new();
                vals.retain(|v| seen.insert(v.clone()));
                prev.1 = format!("one_of({})", vals.join(", "));
                prev.3.push(x.at);
                continue;
            }
            for p in slot.iter_mut() {
                p.0 &= !m;
            }
            slot.retain(|p| p.0 != 0);
            slot.push((m, c, src, vec![x.at]));
        }
    }
    let mut out: Vec<Signal> = Vec::new();
    let mut joined: BTreeSet<(usize, u8)> = BTreeSet::new();
    for k in 0..bytes.len().saturating_sub(1) {
        for (m, c, src, at) in &bytes[k] {
            let Some(y) = high_byte_of(c) else { continue };
            if let Some((_, c2, src2, at2)) = bytes[k + 1].iter().find(|p| p.0 == 0xff && unsign(&p.1) == unsign(&y)) {
                out.push(Signal {
                    bytes: vec![k as u8, k as u8 + 1],
                    masks: vec![*m, 0xff],
                    value: unsign(c2),
                    sources: src.union(src2).copied().collect(),
                    at: at.iter().chain(at2).copied().collect(),
                });
                joined.insert((k, *m));
                joined.insert((k + 1, 0xff));
            }
        }
    }
    for (k, fields) in bytes.iter().enumerate() {
        for (m, c, src, at) in fields {
            if !joined.contains(&(k, *m)) {
                out.push(Signal { bytes: vec![k as u8], masks: vec![*m], value: c.clone(), sources: src.iter().copied().collect(), at: at.clone() });
            }
        }
    }
    out.extend(wide);
    out.sort_by(|a, b| (a.bytes.first(), std::cmp::Reverse(a.masks.first())).cmp(&(b.bytes.first(), std::cmp::Reverse(b.masks.first()))));
    out
}

/// An expression with its addresses (memory, called routines) left out: what two images'
/// signals are compared on, since their RAM and code lie at different places.
pub fn shape(e: &str) -> String {
    let mut out = String::with_capacity(e.len());
    let b = e.as_bytes();
    let mut depth_sq = 0;
    let mut k = 0;
    while k < b.len() {
        let c = b[k];
        if c == b'[' {
            depth_sq += 1;
        } else if c == b']' {
            depth_sq -= 1;
        }
        // call_1234( → call(
        if e[k..].starts_with("call_") {
            out.push_str("call");
            k += 5;
            while k < b.len() && b[k].is_ascii_hexdigit() {
                k += 1;
            }
            continue;
        }
        if depth_sq > 0 && e[k..].starts_with("0x") && (k == 0 || b[k - 1] == b'[') {
            out.push('@');
            k += 2;
            while k < b.len() && b[k].is_ascii_hexdigit() {
                k += 1;
            }
            continue;
        }
        out.push(c as char);
        k += 1;
    }
    out
}

/// [`shape`] with the alternatives of `either(…)` and `one_of(…)` in a fixed order, so two
/// images whose code tests the other way round compare equal.
pub fn canonical(e: &str) -> String {
    canon(&shape(e))
}

fn canon(e: &str) -> String {
    let mut out = String::new();
    let mut k = 0;
    while k < e.len() {
        let rest = &e[k..];
        let name = ["either(", "one_of("].into_iter().find(|n| rest.starts_with(n) && (k == 0 || !e.as_bytes()[k - 1].is_ascii_alphanumeric()));
        if let Some(n) = name {
            // The matching bracket.
            let open = k + n.len() - 1;
            let mut depth = 0;
            let mut close = None;
            for (j, c) in e[open..].char_indices() {
                match c {
                    '(' | '[' => depth += 1,
                    ')' | ']' => {
                        depth -= 1;
                        if depth == 0 {
                            close = Some(open + j);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            if let Some(c) = close {
                let mut args: Vec<String> = flow::split_top(&e[open + 1..c], ", ").into_iter().map(canon).collect();
                args.sort();
                args.dedup();
                out.push_str(n);
                out.push_str(&args.join(", "));
                out.push(')');
                k = c + 1;
                continue;
            }
        }
        let ch = rest.chars().next().unwrap_or(' ');
        out.push(ch);
        k += ch.len_utf8();
    }
    out
}

/// For a one-byte signal holding only constants: each bit's values ("0", "1" or "0|1").
pub fn flag_bits(x: &Signal) -> Option<Vec<(u8, u8, &'static str)>> {
    if x.bytes.len() != 1 {
        return None;
    }
    let consts: Vec<u32> = match flow::call_inner(&x.value, "one_of") {
        Some(l) => flow::split_top(l, ", ").iter().map(|c| if *c == "0" { Some(0) } else { hex_const(c) }).collect::<Option<_>>()?,
        None if x.value == "0" => vec![0],
        None => vec![hex_const(&x.value)?],
    };
    let m = x.masks[0];
    Some(
        (0..8u8)
            .rev()
            .filter(|b| m >> b & 1 == 1)
            .map(|b| {
                let ones = consts.iter().filter(|c| *c >> b & 1 == 1).count();
                let v = if ones == 0 {
                    "0"
                } else if ones == consts.len() {
                    "1"
                } else {
                    "0|1"
                };
                (x.bytes[0], b, v)
            })
            .collect(),
    )
}
