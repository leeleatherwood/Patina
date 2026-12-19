//! The discovery tools on an invented SH-2 image: code that looks two tables up through one
//! routine, the tables and their axes, and two checksums. No real controller's image is used.

use patina_re::analysis::code::{Value, call_site, references};
use patina_re::analysis::port::{self, Block, Region};
use patina_re::{Effect, Image, analysis::checksum, analysis::maps, rising, sh};

/// The VK56DE as its ECM reads it, from the definitions (`defs/`).
fn vk56de() -> patina_re::plant::engine::EngineSpec {
    let lib = patina_defs::Library::load_default().unwrap();
    patina_re::rig::Rig::load(&lib, "nissan-ecm-vk56de-armada-2011", None).unwrap().engine.unwrap()
}

/// Its wheels, firing order and output pins, without sensors or throttle motor.
fn vk56de_mechanics() -> patina_re::plant::engine::EngineSpec {
    patina_re::plant::engine::EngineSpec { sensors: Vec::new(), throttle_motor: None, ..vk56de() }
}

/// A tiny SH-2 assembler: instructions, with PC-relative constant loads resolved into a
/// literal pool placed after the code.
enum Op {
    Raw(u16),
    /// `mov.l @(pool),rN` of a 32-bit constant.
    Long(u8, u32),
    /// `mov.w @(pool),rN` of a 16-bit constant (sign-extended by the CPU).
    Word(u8, u16),
}

fn assemble(img: &mut [u8], at: usize, ops: &[Op]) {
    let code_end = at + 2 * ops.len();
    let words_at = code_end;
    let words = ops.iter().filter(|o| matches!(o, Op::Word(..))).count();
    let longs_at = (words_at + 2 * words + 3) & !3;
    let (mut wi, mut li) = (0, 0);
    for (k, op) in ops.iter().enumerate() {
        let pc = at + 2 * k;
        let code = match *op {
            Op::Raw(x) => x,
            Op::Word(n, v) => {
                let slot = words_at + 2 * wi;
                wi += 1;
                img[slot..slot + 2].copy_from_slice(&v.to_be_bytes());
                0x9000 | (n as u16) << 8 | ((slot - pc - 4) / 2) as u16
            }
            Op::Long(n, v) => {
                let slot = longs_at + 4 * li;
                li += 1;
                img[slot..slot + 4].copy_from_slice(&v.to_be_bytes());
                0xd000 | (n as u16) << 8 | ((slot - ((pc + 4) & !3)) / 4) as u16
            }
        };
        img[pc..pc + 2].copy_from_slice(&code.to_be_bytes());
    }
}

const NOP: u16 = 0x0009;
const RTS: u16 = 0x000b;
const fn jsr(n: u16) -> u16 {
    0x400b | n << 8
}
/// mov.w @rM,rN
const fn load_w(n: u16, m: u16) -> u16 {
    0x6001 | n << 8 | m << 4
}
/// mov.b r0,@(d,r15)
const fn push_arg(d: u16) -> u16 {
    0x80f0 | d
}

const ROUTINE: u32 = 0x1800;
const TABLE_A: u32 = 0x4000;
const TABLE_B: u32 = 0x4020;
const ROWS: u32 = 0x4100; // 4 bytes, rpm-like
const COLS: u32 = 0x4104; // 4 bytes, load-like
const RPM: u16 = 0x8000; // RAM 0xffff8000
const LOAD: u16 = 0x8002; // RAM 0xffff8002
const CURVE: u32 = 0x4180; // 8 bytes, not looked up by the code

fn image() -> Vec<u8> {
    build(0, 0)
}

/// The image with its tables and axes `shift` bytes later and `tweak` added to table B's
/// values and the unlooked-up curve's: a later calibration of the same program.
fn build(shift: u32, tweak: u8) -> Vec<u8> {
    let (table_a, table_b, rows, cols, curve) = (TABLE_A + shift, TABLE_B + shift, ROWS + shift, COLS + shift, CURVE + shift);
    let mut img = vec![0u8; 0x10000];
    // The lookup routine: just returns.
    img[ROUTINE as usize..ROUTINE as usize + 4].copy_from_slice(&[0x00, 0x0b, 0x00, 0x09]);
    let call = |table: u32| {
        vec![
            Op::Word(1, RPM),
            Op::Raw(load_w(7, 1)), // r7 = mem16[rpm]
            Op::Word(2, LOAD),
            Op::Raw(load_w(0, 2)), // r0 = mem16[load]
            Op::Raw(push_arg(3)),  // stack+3 = r0 (a byte)
            Op::Long(4, table),
            Op::Long(5, rows),
            Op::Long(6, cols),
            Op::Word(3, ROUTINE as u16),
            Op::Raw(jsr(3)),
            Op::Raw(NOP),
        ]
    };
    let mut ops = call(table_a);
    ops.extend(call(table_b));
    ops.extend([Op::Raw(RTS), Op::Raw(NOP)]);
    assemble(&mut img, 0x1000, &ops);
    // Axes and two smooth 4×4 byte tables.
    img[rows as usize..rows as usize + 4].copy_from_slice(&[16, 32, 48, 64]);
    img[cols as usize..cols as usize + 4].copy_from_slice(&[1, 2, 4, 8]);
    for r in 0..4 {
        for c in 0..4 {
            img[table_a as usize + 4 * r + c] = (10 + 5 * r + 3 * c) as u8;
            img[table_b as usize + 4 * r + c] = (100 + 7 * r + 2 * c) as u8 + tweak;
        }
    }
    // A curve no code here looks up (a table reached some other way).
    for (k, v) in [5u8, 9, 20, 41, 60, 66, 70, 71].iter().enumerate() {
        img[curve as usize + k] = v + tweak;
    }
    // A range checksum: sum and exclusive-or of 0x5008..0x5100 stored at 0x5000 / 0x5004.
    for i in (0x5008..0x5100).step_by(4) {
        img[i..i + 4].copy_from_slice(&((i as u32).wrapping_mul(2654435761)).to_be_bytes());
    }
    fn words(img: &[u8], a: usize, b: usize) -> impl Iterator<Item = u32> + '_ {
        (a..b).step_by(4).map(move |i| u32::from_be_bytes(img[i..i + 4].try_into().unwrap()))
    }
    let s = words(&img, 0x5008, 0x5100).fold(0u32, u32::wrapping_add);
    let x = words(&img, 0x5008, 0x5100).fold(0, |a, w| a ^ w);
    img[0x5000..0x5004].copy_from_slice(&s.to_be_bytes());
    img[0x5004..0x5008].copy_from_slice(&x.to_be_bytes());
    // A whole-image pair at 0x3000 (exclusive-or) and 0x3008 (sum), each leaving both out.
    let s = words(&img, 0, img.len()).fold(0u32, u32::wrapping_add);
    let x = words(&img, 0, img.len()).fold(0, |a, w| a ^ w);
    img[0x3008..0x300c].copy_from_slice(&s.to_be_bytes());
    img[0x3000..0x3004].copy_from_slice(&x.to_be_bytes());
    img
}

#[test]
fn decodes_constant_loads_and_calls() {
    let img = Image::new(image());
    let first = sh::decode(&img, 0x1000).unwrap();
    assert_eq!(first.effect, Effect::Const { reg: 1, value: 0xffff8000, pool: first_pool(&img) });
    let call = sh::disassemble(&img, 0x1000, 40).into_iter().find(|i| i.text.starts_with("jsr")).unwrap();
    assert_eq!(call.text, "jsr @r3");
    assert!(call.delayed);
}

#[test]
fn decodes_the_floating_point_unit() {
    let ops: [(u16, &str); 10] = [
        (0xf129, "fmov.s @r2+,fr1"),
        (0xf310, "fadd fr1,fr3"),
        (0xf235, "fcmp/gt fr3,fr2"),
        (0xf08d, "fldi0 fr0"),
        (0xf22d, "float fpul,fr2"),
        (0xf33d, "ftrc fr3,fpul"),
        (0x445a, "lds r4,fpul"),
        (0x015a, "sts fpul,r1"),
        (0xf4ab, "fmov.s fr10,@-r4"),
        (0xf12e, "fmac fr0,fr2,fr1"),
    ];
    let mut rom = vec![0u8; 0x100];
    for (k, (op, _)) in ops.iter().enumerate() {
        rom[2 * k..2 * k + 2].copy_from_slice(&op.to_be_bytes());
    }
    let img = Image::new(rom);
    for (k, (_, text)) in ops.iter().enumerate() {
        assert_eq!(sh::decode(&img, 2 * k as u64).unwrap().text, *text);
    }
    // General registers they move are effects.
    assert_eq!(sh::decode(&img, 0).unwrap().effect, Effect::AddImm { reg: 2, imm: 4 });
    assert_eq!(sh::decode(&img, 14).unwrap().effect, Effect::Clobber { reg: 1 });
}

fn first_pool(img: &Image) -> Option<u64> {
    match sh::decode(img, 0x1000)?.effect {
        Effect::Const { pool, .. } => pool,
        _ => None,
    }
}

#[test]
fn a_call_shows_its_table_axes_and_inputs() {
    let img = Image::new(image());
    let call = sh::disassemble(&img, 0x1000, 40).into_iter().find(|i| i.text.starts_with("jsr")).unwrap();
    let c = call_site(&img, call.addr).unwrap();
    assert_eq!(c.target, Some(u64::from(ROUTINE)));
    assert_eq!(c.regs[&4], Value::Const { value: TABLE_A });
    assert_eq!(c.regs[&5], Value::Const { value: ROWS });
    assert_eq!(c.regs[&6], Value::Const { value: COLS });
    assert_eq!(c.regs[&7], Value::Mem { addr: 0xffff8000, size: 2, shift: 0, keep: None });
    assert_eq!(c.stack[&3], (1, Value::Mem { addr: 0xffff8002, size: 2, shift: 0, keep: None }));
    assert!(c.describe().contains(&"stack+3=mem16[0xffff8002]".to_string()));
}

#[test]
fn tables_are_found_with_their_axes() {
    let img = Image::new(image());
    let (conv, found) = maps::find(&img);
    let r = conv.iter().find(|c| c.routine == u64::from(ROUTINE)).expect("the lookup routine");
    assert_eq!((r.data, r.axes.clone(), r.calls), (4, vec![5, 6], 2));
    assert_eq!(found.len(), 2, "{found:#?}");
    let a = &found[0];
    assert_eq!(a.data, u64::from(TABLE_A));
    assert_eq!(a.axes[0].values, vec![16, 32, 48, 64]);
    assert_eq!(a.axes[1].values, vec![1, 2, 4, 8]);
    assert_eq!(a.element, Some(1));
    assert!(a.inputs.contains(&"r7=mem16[0xffff8000]".to_string()), "{:?}", a.inputs);
    assert_eq!(found[1].data, u64::from(TABLE_B));
}

#[test]
fn references_name_the_pool_slot_and_the_load() {
    let img = Image::new(image());
    let refs = references(&img, TABLE_A);
    assert_eq!(refs.len(), 1);
    assert!(refs[0].text.as_deref().unwrap().starts_with("mov.l"), "{refs:?}");
    // A RAM address loaded as a sign-extended 16-bit constant is found too.
    assert_eq!(references(&img, 0xffff8000).len(), 2);
}

#[test]
fn checksums_are_found_from_the_stored_values() {
    let img = Image::new(image());
    let found = checksum::find(&img);
    assert!(found.iter().any(|f| f.start == 0 && f.end == 0x10000 && f.sum_at == 0x3008 && f.xor_at == 0x3000), "{found:#?}");
    assert!(found.iter().any(|f| f.start == 0x5008 && f.end == 0x5100 && f.sum_at == 0x5000 && f.xor_at == 0x5004), "{found:#?}");
}

#[test]
fn axes_are_read_as_bytes_or_words() {
    let img = Image::new(image());
    let r = rising(&img, u64::from(ROWS), 32).unwrap();
    assert_eq!((r.size, r.values), (1, vec![16, 32, 48, 64]));
    let mut words = vec![0u8; 64];
    for (i, v) in [0u16, 800, 1200, 1600, 2000, 2400].iter().enumerate() {
        words[2 * i..2 * i + 2].copy_from_slice(&v.to_be_bytes());
    }
    let r = rising(&Image::new(words), 0, 32).unwrap();
    assert_eq!((r.size, r.values), (2, vec![0, 800, 1200, 1600, 2000, 2400]));
}

#[test]
fn a_split_pair_checksum_is_found_where_its_sums_meet() {
    // 0x30000 bytes of varied data; pair stored at 0x9000/0x9008, start word 0x8200; the 16-bit
    // sums meet at 0x1c000.
    let mut img: Vec<u8> = (0..0x30000u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
    let word = |img: &[u8], a: usize| u32::from_be_bytes(img[a..a + 4].try_into().unwrap());
    let (start, sum_at, xor_at, skip) = (0x8200usize, 0x9000usize, 0x9008usize, 0x1c000usize);
    for a in [sum_at, xor_at] {
        img[a..a + 4].fill(0);
    }
    let range = || (start + 4..img.len()).step_by(4).filter(|&a| a != skip);
    let s = range().fold(0u32, |acc, a| acc.wrapping_add(word(&img, a)));
    let x = range().fold(0u32, |acc, a| acc ^ word(&img, a));
    img[sum_at..sum_at + 4].copy_from_slice(&s.to_be_bytes());
    img[xor_at..xor_at + 4].copy_from_slice(&x.to_be_bytes());
    let half = |img: &[u8], a: usize, b: usize| (a..b).step_by(2).fold(0u16, |acc, i| acc.wrapping_add(u16::from_be_bytes([img[i], img[i + 1]])));
    let h = half(&img, start + 2, skip);
    img[start..start + 2].copy_from_slice(&h.to_be_bytes());
    let h = half(&img, skip + 2, img.len());
    img[skip..skip + 2].copy_from_slice(&h.to_be_bytes());
    let found = checksum::find(&Image::new(img));
    let f = found.iter().find(|f| f.kind == checksum::Kind::SplitPair).unwrap_or_else(|| panic!("{found:#?}"));
    assert_eq!((f.start, f.sum_at, f.xor_at, f.split), (0x8200, 0x9000, 0x9008, Some(0x1c000)));
    assert!(f.how.contains("stored at the start: holds"), "{}", f.how);
}

#[test]
fn tables_are_carried_to_a_later_calibration() {
    let shift = 0x40;
    let (a, b) = (Image::new(image()), Image::new(build(shift, 1)));
    let blk = |at: u32, count: usize| Block { at: u64::from(at), count, size: 1 };
    let region = |name: &str, at: u32| Region { name: name.into(), data: blk(at, 16), axes: vec![blk(COLS, 4), blk(ROWS, 4)] };
    let regions = [region("a", TABLE_A), region("b", TABLE_B), Region { name: "curve".into(), data: blk(CURVE, 8), axes: vec![] }];
    let out = port::port(&a, &b, &regions);
    let at = |i: usize| out[i].data.as_ref().map(|p| (p.at, p.how));
    // Table A's bytes are unchanged: found as they are.
    assert_eq!(at(0), Some((u64::from(TABLE_A + shift), port::How::Identical)));
    // Table B's values changed: found through the routine that looks it up.
    assert_eq!(at(1), Some((u64::from(TABLE_B + shift), port::How::SameLookup)));
    // The curve is looked up nowhere and changed: found between the tables already placed.
    assert_eq!(at(2), Some((u64::from(CURVE + shift), port::How::Position)));
    for p in &out[..2] {
        assert!(p.complete(), "{p:?}");
        let axes: Vec<u64> = p.axes.iter().map(|x| x.as_ref().unwrap().at).collect();
        assert_eq!(axes, [u64::from(COLS + shift), u64::from(ROWS + shift)]);
    }
}

#[test]
fn every_looked_up_table_has_a_counterpart_in_a_later_calibration() {
    let (a, b) = (Image::new(image()), Image::new(build(0x40, 1)));
    let (_, found) = maps::find(&a);
    let regions = port::regions_of(&found);
    assert_eq!(regions.len(), 2);
    let placed = port::port(&a, &b, &regions);
    let at: Vec<u64> = placed.iter().map(|p| p.data.as_ref().expect("placed").at).collect();
    assert_eq!(at, [u64::from(TABLE_A + 0x40), u64::from(TABLE_B + 0x40)]);
}

#[test]
fn can_message_tables_are_found_and_their_fields_learned() {
    use patina_re::analysis::can::{self, Encoding, Known};
    let mut img = image();
    // A message-box table at 0x6000: per entry [direction (3 sends, 1 receives), length, id << 5].
    let table: [(u8, u8, u16); 7] = [(3, 8, 0x1f9), (1, 7, 0x176), (3, 8, 0x180), (1, 4, 0x560), (1, 8, 0x174), (3, 4, 0x512), (1, 6, 0x625)];
    for (k, (dir, len, id)) in table.iter().enumerate() {
        let at = 0x6000 + 4 * k;
        img[at] = *dir;
        img[at + 1] = *len;
        img[at + 2..at + 4].copy_from_slice(&(id << 5).to_be_bytes());
    }
    // An empty slot, then one more entry: the table goes on past it.
    img[0x601c..0x6020].copy_from_slice(&[5, 0, 0, 0]);
    img[0x6020..0x6024].copy_from_slice(&[1, 8, 0x50, 0x80]); // 0x284, received
    // Calibration data holding known values by chance: an axis of round numbers.
    for (k, v) in [0x100u16, 0x140, 0x160, 0x180, 0x1c0, 0x200, 0x240].iter().enumerate() {
        img[0x6800 + 2 * k..0x6802 + 2 * k].copy_from_slice(&v.to_be_bytes());
    }
    // A calibration row holding one known value (0x280 = 640) three times among others: one
    // known identifier, not a table.
    for (k, v) in [0x280u16, 0x280, 0x280, 0x038, 0x0e0, 0x187, 0x22f, 0x2d7, 0x0a8, 0x14f, 0x1f7, 0x29f, 0x348].iter().enumerate() {
        img[0x7000 + 6 * k..0x7002 + 6 * k].copy_from_slice(&v.to_be_bytes());
    }
    let known = [
        Known { id: 0x280, sent: Some(false), dlc: Some(8) },
        Known { id: 0x1f9, sent: Some(true), dlc: Some(8) },
        Known { id: 0x180, sent: Some(true), dlc: Some(8) },
        Known { id: 0x160, sent: Some(true), dlc: Some(8) },
        Known { id: 0x176, sent: Some(false), dlc: Some(7) },
        Known { id: 0x174, sent: Some(false), dlc: Some(8) },
        Known { id: 0x560, sent: Some(false), dlc: Some(3) }, // the image says 4
    ];
    let found = can::find(&Image::new(img), &known);
    assert_eq!(found.len(), 1, "{found:#?}");
    let t = &found[0];
    assert_eq!((t.at, t.stride, t.encoding, t.empty), (0x6002, 4, Encoding::Hcan, 1));
    let dir = t.fields.iter().find(|f| f.kind == can::FieldKind::Direction).expect("direction learned");
    assert_eq!((dir.offset, dir.sent, dir.received), (-2, Some(3), Some(1)));
    let len = t.fields.iter().find(|f| f.kind == can::FieldKind::Length).expect("length learned");
    assert_eq!((len.offset, len.disagree.as_slice()), (-1, &[0x560u16][..]));
    // Unknown messages get their direction and length from the learned fields.
    let e = |id: u16| t.entries.iter().find(|e| e.id == id).unwrap();
    assert_eq!((e(0x512).sent, e(0x512).dlc), (Some(true), Some(4)));
    assert_eq!((e(0x625).sent, e(0x625).dlc), (Some(false), Some(6)));
    assert_eq!((e(0x284).sent, e(0x284).dlc), (Some(false), Some(8)));
}

#[test]
fn a_message_handler_is_found_and_its_bytes_followed_to_ram() {
    use patina_re::analysis::flow;
    let mut img = image();
    const BUF: u32 = 0xffff_9000; // the message's receive buffer
    // The handler at 0x2000: B3's high nibble to 0xffff8100 (checked against 8),
    // B0:B1 as one 16-bit value to 0xffff8102.
    assemble(
        &mut img,
        0x2000,
        &[
            Op::Long(4, BUF),
            Op::Raw(0xe003), // mov #3,r0
            Op::Raw(0x014c), // mov.b @(r0,r4),r1
            Op::Raw(0x4109), // shlr2 r1
            Op::Raw(0x4109), // shlr2 r1
            Op::Long(2, 0xffff_8100),
            Op::Raw(0x2210), // mov.b r1,@r2
            Op::Raw(0xe308), // mov #8,r3
            Op::Raw(0x3133), // cmp/ge r3,r1
            Op::Raw(0x6540), // mov.b @r4,r5
            Op::Raw(0xe001), // mov #1,r0
            Op::Raw(0x064c), // mov.b @(r0,r4),r6
            Op::Raw(0x655c), // extu.b r5,r5
            Op::Raw(0x4518), // shll8 r5
            Op::Raw(0x666c), // extu.b r6,r6
            Op::Raw(0x256b), // or r6,r5
            Op::Long(7, 0xffff_8102),
            Op::Raw(0x2751), // mov.w r5,@r7
            Op::Raw(RTS),
            Op::Raw(NOP),
        ],
    );
    // The dispatcher at 0x2400: the identifier word 0x2e80 (0x174 << 5) compared, then the call.
    assemble(
        &mut img,
        0x2400,
        &[
            Op::Word(10, 0x2e80),
            Op::Raw(NOP),
            Op::Raw(0x3ea0), // cmp/eq r10,r14
            Op::Raw(0x8901), // bt 0x240c
            Op::Raw(RTS),
            Op::Raw(NOP),
            Op::Long(3, 0x2000),
            Op::Raw(jsr(3)),
            Op::Raw(NOP),
            Op::Raw(RTS),
            Op::Raw(NOP),
        ],
    );
    let img = Image::new(img);
    let d = flow::dispatch(&img, (0x4000, 0x5000), 0x2e80);
    assert_eq!(d.len(), 1, "{d:x?}");
    assert_eq!((d[0].compare, d[0].path, d[0].handler), (0x2404, 0x240c, Some(0x2000)));

    let t = flow::trace(&img, 0x2000, Some((BUF, 8)), &[]);
    let w: Vec<(Option<u32>, u8, Vec<u8>)> = t.writes.iter().map(|w| (w.addr, w.size, w.from.clone())).collect();
    assert_eq!(w, [(Some(0xffff_8100), 1, vec![3]), (Some(0xffff_8102), 2, vec![0, 1])]);
    assert!(t.compares.iter().any(|c| c.from == [3] && c.with == Some(8)), "{:?}", t.compares);
}

#[test]
fn a_sent_message_is_traced_back_to_its_signals() {
    use patina_re::{analysis::can, analysis::flow};
    let mut img = image();
    const BUF: u32 = 0xffff_9100; // the message's transmit buffer
    // B0:B1 = the 16-bit RAM value 0xffff8000 (high byte by the compiler's swap / exts / xtrct
    // route); B2 bit 4 set when the byte at 0xffff8002 is 3, cleared otherwise.
    assemble(
        &mut img,
        0x2800,
        &[
            Op::Long(4, BUF),
            Op::Long(1, 0xffff_8000),
            Op::Raw(0x6211), // mov.w @r1,r2
            Op::Raw(0x622d), // extu.w r2,r2
            Op::Raw(0x6323), // mov r2,r3
            Op::Raw(0x4319), // shlr8 r3
            Op::Raw(0x6739), // swap.w r3,r7
            Op::Raw(0x657e), // exts.b r7,r5
            Op::Raw(0x275d), // xtrct r5,r7
            Op::Raw(0x2470), // mov.b r7,@r4
            Op::Raw(0xe001), // mov #1,r0
            Op::Raw(0x0424), // mov.b r2,@(r0,r4)
            Op::Long(1, 0xffff_8002),
            Op::Raw(0x6010), // mov.b @r1,r0
            Op::Raw(0x8803), // cmp/eq #3,r0
            Op::Raw(0x8442), // mov.b @(2,r4),r0
            Op::Raw(0x8b02), // bf 0x2828
            Op::Raw(0xcb10), // or #0x10,r0
            Op::Raw(0xa001), // bra 0x282a
            Op::Raw(NOP),
            Op::Raw(0xc9ef), // and #0xef,r0
            Op::Raw(0x8042), // mov.b r0,@(2,r4)
            Op::Raw(RTS),
            Op::Raw(NOP),
        ],
    );
    let img = Image::new(img);
    let t = flow::trace(&img, 0x2800, Some((BUF, 3)), &[]);
    let fills: Vec<(Vec<u8>, &str)> = t.fills.iter().map(|f| (f.bytes.clone(), f.value.as_str())).collect();
    assert_eq!(fills, [(vec![0], "(mem16[0xffff8000] >> 8)"), (vec![1], "mem16[0xffff8000]"), (vec![2], "((B2 & 0xef) | one_of(0x10, 0))"),]);
    let f = can::MessageFlow {
        id: 0x180,
        sent: true,
        channel: 0,
        mailbox: Some(7),
        dispatch: Vec::new(),
        handlers: vec![0x2800],
        buffer: Some((BUF, 3)),
        buffer_from: can::BufferFrom::Layout,
        writes: Vec::new(),
        fills: t.fills,
        compares: Vec::new(),
        calls: Vec::new(),
        unused: Vec::new(),
    };
    let s: Vec<(Vec<u8>, Vec<u8>, String)> = can::sent_signals(&f).into_iter().map(|x| (x.bytes, x.masks, x.value)).collect();
    assert_eq!(s.len(), 2, "{s:?}");
    assert_eq!(s[0], (vec![0, 1], vec![0xff, 0xff], "mem16[0xffff8000]".to_string()), "the two bytes are one 16-bit signal");
    assert_eq!((s[1].0.clone(), s[1].1.clone()), (vec![2], vec![0x10]));
    let flag = can::sent_signals(&f).into_iter().find(|x| x.bytes == [2]).and_then(|x| can::flag_bits(&x));
    assert_eq!(flag, Some(vec![(2, 4, "0|1")]));
    // Two images' versions compare equal whatever their RAM addresses and branch order.
    assert_eq!(can::canonical("either(0xfffe, (0x19 * mem16[0xffff124e]))"), can::canonical("either((0x19 * mem16[0xfffe81d0]), 0xfffe)"));
}

#[test]
fn a_variable_written_through_gbr_is_traced_to_its_source() {
    use patina_re::analysis::flow;
    let mut img = image();
    // var = A/D result >> 6, stored at GBR + 28 (GBR = 0xfffe8cec, so 0xfffe8d08).
    assemble(
        &mut img,
        0x2a00,
        &[
            Op::Long(0, 0xfffe_8cec),
            Op::Raw(0x401e), // ldc r0,gbr
            Op::Long(1, 0xffff_f820),
            Op::Raw(0x6011), // mov.w @r1,r0
            Op::Raw(0x600d), // extu.w r0,r0
            Op::Raw(0x4021), // shar r0 (×6)
            Op::Raw(0x4021),
            Op::Raw(0x4021),
            Op::Raw(0x4021),
            Op::Raw(0x4021),
            Op::Raw(0x4021),
            Op::Raw(0xc10e), // mov.w r0,@(28,gbr)
            Op::Raw(RTS),
            Op::Raw(NOP),
        ],
    );
    assemble(&mut img, 0x2b00, &[Op::Long(3, 0x2a00), Op::Raw(jsr(3)), Op::Raw(NOP), Op::Raw(RTS), Op::Raw(NOP)]);
    let img = Image::new(img);
    let idx = flow::index(&img, (0, 0));
    let w = flow::writers(&img, &idx, 0xfffe_8d08, 2);
    assert_eq!(w.len(), 1, "{w:?}");
    assert_eq!((w[0].routine, w[0].value.as_str(), w[0].sources.clone()), (0x2a00, "(mem16[0xfffff820] >> 6)", vec![0xffff_f820]));
}

#[test]
fn a_buffer_reached_through_a_pointer_the_caller_left_is_followed() {
    use patina_re::analysis::flow;
    let mut img = image();
    const BUF: u32 = 0xffff_9200;
    // Code inline in a dispatcher: the message pointer is in the caller's stack slot 28.
    assemble(
        &mut img,
        0x2c00,
        &[
            Op::Raw(0x54f7), // mov.l @(28,r15),r4
            Op::Raw(0x6740), // mov.b @r4,r7
            Op::Long(6, 0xffff_8100),
            Op::Raw(0x2670), // mov.b r7,@r6
            Op::Raw(0x8443), // mov.b @(3,r4),r0
            Op::Raw(0xc840), // tst #64,r0
            Op::Raw(RTS),
            Op::Raw(NOP),
        ],
    );
    let img = Image::new(img);
    let blind = flow::trace(&img, 0x2c00, Some((BUF, 4)), &[]);
    assert!(blind.reads.is_empty());
    assert_eq!(blind.entry_slots, [28]);
    let t = flow::trace_with(&img, 0x2c00, Some((BUF, 4)), &[], &[(28, BUF)]);
    let w: Vec<(Option<u32>, Vec<u8>)> = t.writes.iter().map(|w| (w.addr, w.from.clone())).collect();
    assert_eq!(w, [(Some(0xffff_8100), vec![0])]);
    assert!(t.compares.iter().any(|c| c.from == [3] && c.with == Some(0x40)), "the tested bit: {:?}", t.compares);
}

#[test]
fn the_bits_a_value_depends_on_are_worked_out_through_masks_and_shifts() {
    use patina_re::analysis::flow::influence;
    assert_eq!(influence("((B0 & 0xfd) | one_of(0x2, 0))", "B0"), 0xfd, "bit 1 is replaced, not kept");
    assert_eq!(influence("((B0 >> 1) & 0x1)", "B0"), 0x2);
    assert_eq!(influence("(((s8(((B0 & 0xfd) | one_of(0x2, 0))) & 0x2) == 0)", "B0"), 0, "tests the bit just written");
    assert_eq!(influence("((sB0 & 0x40) == 0)", "B0"), 0x40);
    assert_eq!(influence("((B0_1 + 0x3) & 0x4)", "B0_1"), 0x7, "a sum's bit depends on the bits below it");
    assert_eq!(influence("mem16[0xffff8000]", "B0"), 0);
}

#[test]
fn flag_bytes_tested_and_set_through_gbr_are_followed() {
    use patina_re::analysis::flow;
    let mut img = image();
    // GBR = 0xffff7000; r0 = 0x10: tst.b #4 / or.b #8 on the byte at 0xffff7010.
    assemble(
        &mut img,
        0x2d00,
        &[
            Op::Long(0, 0xffff_7000),
            Op::Raw(0x401e), // ldc r0,gbr
            Op::Raw(0xe010), // mov #16,r0
            Op::Raw(0xcc04), // tst.b #4,@(r0,gbr)
            Op::Raw(0xcf08), // or.b #8,@(r0,gbr)
            Op::Raw(RTS),
            Op::Raw(NOP),
        ],
    );
    assemble(&mut img, 0x2e00, &[Op::Long(3, 0x2d00), Op::Raw(jsr(3)), Op::Raw(NOP), Op::Raw(RTS), Op::Raw(NOP)]);
    let img = Image::new(img);
    let idx = flow::index(&img, (0, 0));
    assert!(flow::readers(&idx, 0xffff_7010, 1).contains(&0x2d00));
    let w = flow::writers(&img, &idx, 0xffff_7010, 1);
    assert_eq!(w.iter().map(|x| x.value.as_str()).collect::<Vec<_>>(), ["(self | 0x8)"]);
    let t = flow::trace(&img, 0x2d00, Some((0xffff_7010, 1)), &[]);
    let c = t.compares.iter().find(|c| c.text.starts_with("tst.b")).expect("the test");
    assert_eq!(flow::influence(&c.expr, "B0"), 0x4);
}

#[test]
fn the_index_follows_task_tables_and_pointers_passed_to_helpers() {
    use patina_re::analysis::flow;
    let mut img = image();
    // A task no call names, only a table of code pointers (a scheduler's list): it stores 5 to
    // 0xffff7200 and passes 0xffff7210 to a helper, which stores 7 two bytes past the pointer.
    assemble(
        &mut img,
        0x2f00,
        &[
            Op::Raw(0x4f22), // sts.l pr,@-r15
            Op::Long(1, 0xffff_7200),
            Op::Raw(0xe005), // mov #5,r0
            Op::Raw(0x2100), // mov.b r0,@r1
            Op::Long(4, 0xffff_7210),
            Op::Long(3, 0x3000),
            Op::Raw(jsr(3)),
            Op::Raw(NOP),
            Op::Raw(0x4f26), // lds.l @r15+,pr
            Op::Raw(RTS),
            Op::Raw(NOP),
        ],
    );
    assemble(&mut img, 0x3000, &[Op::Raw(0xe007), Op::Raw(0x8042), Op::Raw(RTS), Op::Raw(NOP)]); // mov #7,r0; mov.b r0,@(2,r4)
    for k in 0..4 {
        img[0x3800 + 4 * k..0x3804 + 4 * k].copy_from_slice(&0x2f00u32.to_be_bytes());
    }
    let img = Image::new(img);
    assert!(flow::pointer_table_targets(&img, (0, 0)).contains(&0x2f00));
    let idx = flow::index(&img, (0, 0));
    let task = flow::writers(&img, &idx, 0xffff_7200, 1);
    assert_eq!(task.iter().map(|w| (w.routine, w.value.as_str())).collect::<Vec<_>>(), [(0x2f00, "0x5")]);
    let helper = flow::writers(&img, &idx, 0xffff_7212, 1);
    assert_eq!(helper.len(), 1, "{helper:?}");
    assert_eq!((helper[0].routine, helper[0].value.as_str()), (0x3000, "0x7"));
    let (caller, p) = helper[0].via.clone().expect("written through the pointer");
    assert_eq!((caller, p.reg, p.addr), (0x2f00, 4, 0xffff_7210));
}

#[test]
fn flag_bits_set_and_cleared_on_different_paths_are_either_value() {
    use patina_re::{analysis::can, analysis::flow};
    let fill = |at: u64, value: &str| flow::Fill { at, bytes: vec![0], size: 1, value: value.into(), bits: 8, sources: Vec::new(), text: String::new() };
    let f = can::MessageFlow {
        id: 0x180,
        sent: true,
        channel: 0,
        mailbox: Some(7),
        dispatch: Vec::new(),
        handlers: vec![0x2800],
        buffer: Some((0xffff_9000, 1)),
        buffer_from: can::BufferFrom::Layout,
        writes: Vec::new(),
        // One path clears bits 1-0, the other clears them and sets bit 0.
        fills: vec![fill(0x10, "(B0 & 0xfc)"), fill(0x20, "((B0 & 0xfc) | 0x1)")],
        compares: Vec::new(),
        calls: Vec::new(),
        unused: Vec::new(),
    };
    let s: Vec<(Vec<u8>, String)> = can::sent_signals(&f).into_iter().map(|x| (x.masks, x.value)).collect();
    assert!(s.contains(&(vec![0x01], "one_of(0, 0x1)".to_string())), "{s:?}");
    assert!(s.contains(&(vec![0x02], "0".to_string())), "{s:?}");
}

#[test]
fn an_image_boots_sleeps_and_is_woken_by_its_timer_to_send_can() {
    use patina_re::sh::sh7058::board::{Board, Sim};
    let mut img = vec![0u8; 0x10000];
    img[0..4].copy_from_slice(&0x2000u32.to_be_bytes()); // reset PC
    img[4..8].copy_from_slice(&0xffff_7000u32.to_be_bytes()); // reset SP
    img[120 * 4..120 * 4 + 4].copy_from_slice(&0x2100u32.to_be_bytes()); // ATU3 compare A
    // Main: priority 10 for ATU3, compare A every 100 counts with its interrupt on, start the
    // channel, unmask interrupts, then sleep forever.
    assemble(
        &mut img,
        0x2000,
        &[
            Op::Long(1, 0xffff_ed0a), // IPRF
            Op::Long(0, 0xa000),
            Op::Raw(0x2101),          // mov.w r0,@r1
            Op::Long(1, 0xffff_f482), // TIER3
            Op::Raw(0xe001),
            Op::Raw(0x2101),
            Op::Long(1, 0xffff_f4a2), // GRA3
            Op::Raw(0xe064),          // mov #100,r0
            Op::Raw(0x2101),
            Op::Long(1, 0xffff_f401), // TSTR1: STR3
            Op::Raw(0xe010),
            Op::Raw(0x2100), // mov.b r0,@r1
            Op::Raw(0xe000),
            Op::Raw(0x400e), // ldc r0,sr
            Op::Raw(0x001b), // sleep
            Op::Raw(0xaffd), // bra back to sleep
            Op::Raw(NOP),
        ],
    );
    // Handler: count, clear the flag, next compare 100 counts on, send 0x1f9 [0x55] from
    // HCAN1 mailbox 3.
    assemble(
        &mut img,
        0x2100,
        &[
            Op::Raw(0x2f06), // mov.l r0,@-r15
            Op::Raw(0x2f16), // mov.l r1,@-r15
            Op::Long(1, 0xffff_8000),
            Op::Raw(0x6012),          // mov.l @r1,r0
            Op::Raw(0x7001),          // add #1,r0
            Op::Raw(0x2102),          // mov.l r0,@r1
            Op::Long(1, 0xffff_f480), // TSR3
            Op::Raw(0xe000),
            Op::Raw(0x2101),
            Op::Long(1, 0xffff_f4a2),
            Op::Raw(0x6011), // mov.w @r1,r0
            Op::Raw(0x7064), // add #100,r0
            Op::Raw(0x2101),
            Op::Long(1, 0xffff_d960), // mailbox 3: identifier
            Op::Long(0, 0x1f9 << 4),
            Op::Raw(0x2101),
            Op::Long(1, 0xffff_d964), // DLC
            Op::Raw(0xe001),
            Op::Raw(0x2101),
            Op::Long(1, 0xffff_d968), // data
            Op::Raw(0xe055),
            Op::Raw(0x2100),
            Op::Long(1, 0xffff_d822), // TXPR0: mailbox 3
            Op::Raw(0xe008),
            Op::Raw(0x2101),
            Op::Raw(0x61f6), // mov.l @r15+,r1
            Op::Raw(0x60f6), // mov.l @r15+,r0
            Op::Raw(0x002b), // rte
            Op::Raw(NOP),
        ],
    );
    let img = Image::new(img);
    let board = Board::bare();
    let mut sim = Sim::new(&img, &board);
    assert_eq!(sim.run(100_000), None);
    let n = sim.machine.peek(0xffff_8000, 4).unwrap();
    // A count every 4 cycles (prescaled clock), so a match every 400.
    assert!((240..=250).contains(&n), "{n} ticks");
    let r = sim.report(None);
    assert_eq!(r.interrupts.get(&120), Some(&u64::from(n)));
    assert_eq!(r.can_sent.len(), 1);
    let s = &r.can_sent[0];
    assert_eq!((s.controller, s.id, s.count, s.last.clone()), (1, 0x1f9, n as usize, vec![0x55]));
}

#[test]
fn timer_inputs_are_captured_and_one_shot_and_compare_outputs_drive_pins() {
    use patina_re::sh::emu::Device;
    use patina_re::sh::sh7058::chip::Sh7058;
    let mut c = Sh7058::new();
    // ATU0 runs; TIA0 captures falling edges with its interrupt on at priority 9.
    c.write(0xffff_ed04, 2, 0x0009, 0); // IPRC field 3: vectors 84-87
    c.write(0xffff_f42a, 1, 0x02, 0);
    c.write(0xffff_f42e, 2, 0x01, 0);
    c.write(0xffff_f401, 1, 0x01, 0);
    let tia0 = c.input("TIA0").unwrap();
    c.edge(1000, tia0, true); // rising: not captured
    c.edge(2000, tia0, false);
    assert!(c.interrupt(1500).is_none());
    let irq = c.interrupt(2500).unwrap();
    assert_eq!((irq.vector, irq.level), (84, 9));
    assert_eq!(c.read(0xffff_f434, 4, 2600), 500); // ATU0 counts every 4 cycles
    // Clearing the flag ends the request.
    c.write(0xffff_f42c, 2, 0, 2700);
    assert!(c.interrupt(2800).is_none());

    // ATU8 one-shot A: 100 counts at the clock TCR8 picks (φ'/2: 8 cycles a count).
    c.write(0xffff_f668, 1, 0x01, 3000);
    c.write(0xffff_f640, 2, 100, 3000);
    c.write(0xffff_f666, 2, 0x0001, 3000);
    assert_eq!(c.read(0xffff_f666, 2, 3400) & 1, 1);
    assert_eq!(c.read(0xffff_f640, 2, 3400), 50);
    assert_eq!(c.read(0xffff_f666, 2, 4000) & 1, 0);
    assert_eq!(c.read(0xffff_f66a, 2, 4000) & 1, 1);
    let pulse: Vec<_> = c.pin_log.iter().filter(|e| e.pin == "TO8A").map(|e| (e.cycle, e.high)).collect();
    assert_eq!(pulse, vec![(3000, true), (3800, false)]);
    // Written while it runs, the down counter starts again from the new count: the pulse
    // lengthens (the VK56DE ECM adds a tip-in injection to an open injector this way).
    c.write(0xffff_f640, 2, 100, 4000);
    c.write(0xffff_f666, 2, 0x0001, 4000);
    let left = c.read(0xffff_f640, 2, 4400);
    c.write(0xffff_f640, 2, left + 25, 4400);
    assert_eq!(c.read(0xffff_f666, 2, 4990) & 1, 1); // 50 left + 25: ends at 5000, not 4800
    let _ = c.read(0xffff_f666, 2, 5300);
    let pulse: Vec<_> = c.pin_log.iter().filter(|e| e.pin == "TO8A").map(|e| (e.cycle, e.high)).collect();
    assert_eq!(pulse[2..], [(4000, true), (5000, false)]);

    // ATU5 compare A set to drive its pin low on a match, 10 counts on.
    c.write(0xffff_f4eb, 1, 0x01, 5000);
    c.write(0xffff_f4e2, 2, 10, 5000);
    c.write(0xffff_f401, 1, 0x41, 5000);
    let _ = c.interrupt(5100);
    let ev: Vec<_> = c.pin_log.iter().filter(|e| e.pin == "TO5A").map(|e| (e.cycle, e.high)).collect();
    assert_eq!(ev, vec![(5040, false)]);
    // Set to input capture instead, the register catches the counter and no match fires.
    let ti5b = c.input("TI5B").unwrap();
    c.write(0xffff_f4eb, 1, 0x41, 6000); // B: capture rising edges
    c.edge(6040, ti5b, true);
    let _ = c.read(0xffff_f480, 2, 6100);
    assert_eq!(c.read(0xffff_f4e4, 2, 6100), 260); // counted from 5000, every 4 cycles: 10 + 250
}

#[test]
fn timer_counters_on_one_clock_keep_together_however_often_their_compares_are_written() {
    // The VK56DE ECM measures its valve timing as ATU4's capture minus ATU1's counter at a
    // crank tooth; writing a compare must not lose the part of a count already run.
    use patina_re::sh::emu::Device;
    use patina_re::sh::sh7058::chip::Sh7058;
    let mut c = Sh7058::new();
    c.write(0xffff_f401, 1, 0x32, 0); // TSTR1: channels 1, 4 (and 5) together
    for k in 1..=10_000u64 {
        c.write(0xffff_f4c2, 2, (k & 0xffff) as u32, 7 * k); // ATU4 GRA, off the count's edge
    }
    let at = 70_013;
    assert_eq!(c.read(0xffff_f4c0, 2, at), c.read(0xffff_f440, 2, at));
}

#[test]
fn the_pulse_controller_switches_its_pins_at_atu11s_compares_and_each_coil_fires_its_own_cylinder() {
    use patina_re::plant::engine::{Controls, Engine};
    use patina_re::sh::emu::Device;
    use patina_re::sh::sh7058::chip::Sh7058;
    let mut c = Sh7058::new();
    let mut e = Engine::new(vk56de_mechanics(), &c, 650.0, 40_000_000).unwrap();
    e.controls = Controls { hold_rpm: Some(650.0), ..Controls::default() };
    e.turn(&mut c, 40_000);
    // ATU11 counting every 4 cycles from cycle 50,000. POPCR's low byte raises its pins at
    // compare A, its high byte lowers them at compare B.
    c.write(0xffff_f5c8, 1, 0, 50_000);
    c.write(0xffff_f5c2, 2, 100, 50_000);
    c.write(0xffff_f5c4, 2, 300, 50_000);
    c.write(0xffff_f700, 2, 0x0004, 50_000);
    c.write(0xffff_f402, 1, 1, 50_000);
    // Raised at 50,400; PULS2 reads back on port D bit 10.
    assert_eq!(c.read(0xffff_f746, 2, 50_500) & 0x0400, 0x0400);
    // Lowered at 51,200 (cylinder 3's coil charging), raised again at 52,000: a spark.
    c.write(0xffff_f700, 2, 0x0400, 50_600);
    assert_eq!(c.read(0xffff_f746, 2, 51_250) & 0x0400, 0);
    c.write(0xffff_f5c2, 2, 500, 51_300);
    c.write(0xffff_f700, 2, 0x0004, 51_300);
    c.read(0xffff_f746, 2, 52_100);
    let ev: Vec<_> = c.pin_log.iter().filter(|p| p.pin.starts_with("PULS")).map(|p| (p.pin.as_str(), p.high, p.cycle)).collect();
    assert_eq!(ev, vec![("PULS2", true, 50_400), ("PULS2", false, 51_200), ("PULS2", true, 52_000)]);
    // The first rise ends no charge; the second fires cylinder 3 after 20 µs of dwell.
    e.turn(&mut c, 120_000);
    assert_eq!(e.log.firings.len(), 1);
    let f = &e.log.firings[0];
    assert_eq!(f.cylinder, 3, "{f:?}");
    assert!((f.dwell_ms - 0.02).abs() < 1e-9, "{f:?}");
}

#[test]
fn the_engine_turns_its_wheels_and_burns_what_the_firmware_injects_and_sparks() {
    use patina_re::plant::engine::{Controls, Engine, EngineSpec, Wheel};
    use patina_re::sh::sh7058::chip::{PinEvent, Sh7058};
    let chip_spec = |c: &Sh7058| {
        let spec = EngineSpec {
            wheels: vec![Wheel {
                input: "TIA0".into(),
                positions: 36,
                missing: vec![35],
                at: Vec::new(),
                width: 5.0,
                widths: Vec::new(),
                ratio: 1.0,
                offset: 0.0,
            }],
            firing_order: vec![1, 2],
            tdc: 90.0,
            injectors: vec!["TO8A".into(), "TO8B".into()],
            spark: vec!["TO5A".into()],
            coil_active_low: false,
            displacement_l: 1.0, // 533 mg of air a cylinder at full throttle: lambda 1.22
            throttle_motor: None,
            phasers: Vec::new(),
            // A 4 g/s injector opening in 0.6 ms at any supply, the cylinders' air following
            // the plate at once (taken at the spark), all the fuel burning (no wall film).
            injector_gps: 4.0,
            injector_dead_ms: 0.6,
            injector_dead: Vec::new(),
            manifold_l: 0.0,
            ivc_btdc: 0.0,
            fuel_film: Vec::new(),
            fuel_vapor: Vec::new(),
            ..vk56de()
        };
        Engine::new(spec, c, 1000.0, 40_000_000).unwrap()
    };
    let mut c = Sh7058::new();
    let mut e = chip_spec(&c);
    // 1000 rpm: 6° every 40,000 cycles. One turn: 35 teeth, two edges each.
    e.turn(&mut c, 2_420_000);
    assert_eq!(c.edges.values().map(Vec::len).sum::<usize>(), 70);
    assert!((e.angle() - 363.0).abs() < 1e-6);
    // An 8 ms injection into cylinder 2 (TDC at 90° + 360°), then a spark 20° before it, at 430°.
    let push = |c: &mut Sh7058, cycle: u64, pin: &str, high: bool| {
        c.pin_log.push_back(PinEvent { cycle, pin: pin.into(), high });
        c.pin_events += 1;
    };
    push(&mut c, 2_400_000, "TO8B", true);
    push(&mut c, 2_720_000, "TO8B", false);
    e.turn(&mut c, 2_720_000);
    let spark_at = 2_400_000 + (70.0 / 6.0 * 40_000.0) as u64; // 430° = 70° on from 360°
    e.controls = Controls { throttle: 1.0, hold_rpm: Some(1000.0), ..Controls::default() };
    e.turn(&mut c, spark_at + 400_000);
    push(&mut c, spark_at - 120_000, "TO5A", true);
    push(&mut c, spark_at, "TO5A", false);
    e.turn(&mut c, spark_at + 800_000);
    let f = e.log.firings.last().unwrap();
    assert_eq!(f.cylinder, 2);
    assert!((f.advance - 20.0).abs() < 0.5, "advance {}", f.advance);
    assert!((f.dwell_ms - 3.0).abs() < 1e-9, "dwell {}", f.dwell_ms);
    assert!((f.fuel_mg - (8.0 - 0.6) * 4.0).abs() < 0.01);
    assert!((f.lambda - 1.22).abs() < 0.01, "lambda {}", f.lambda);
    assert!(f.work_j > 0.0 && e.log.combustions == 1);
    // Each bank's air/fuel sensor reads its own cylinders: the burn in cylinder 2 moves bank
    // 2's (AN20, the even cylinders; of those this two-cylinder engine has only 2) and not
    // bank 1's (AN8, the odd ones: cylinder 1 has not burnt yet).
    let lambda = f.lambda;
    let sensors = e.spec.sensors.clone();
    let sensor = |ch: usize| sensors.iter().find(|s| s.channel == ch && s.quantity == "lambda").unwrap().clone();
    let counts = |v: f64| (v / 5.0 * 1023.0).round() as u16;
    e.turn(&mut c, spark_at + 840_000);
    assert_eq!(c.analog[20], counts(sensor(20).volts(lambda)));
    assert_eq!(c.analog[8], counts(sensor(8).volts(1.0)));
}

#[test]
fn a_cold_ports_wall_takes_fuel_and_gives_it_back_and_the_starter_pulls_the_supply_down() {
    use patina_re::plant::engine::{Controls, Engine, EngineSpec};
    use patina_re::sh::sh7058::chip::{PinEvent, Sh7058};
    let spec = EngineSpec { fuel_film: vec![[0.0, 0.6, 1.0], [80.0, 0.1, 0.1]], fuel_vapor: vec![[0.0, 0.3, 1.0]], starter_a: 200.0, ..vk56de() };
    let mut c = Sh7058::new();
    let mut e = Engine::new(spec, &c, 0.0, 40_000_000).unwrap();
    e.controls = Controls { coolant_c: 20.0, ..Controls::default() };
    // At rest the battery's own voltage, less the loads; cranking, less the starter's draw too.
    assert!((e.supply_v() - (12.6 - 6.0 * 0.012)).abs() < 1e-9, "{}", e.supply_v());
    e.controls.starter = true;
    assert!((e.supply_v() - (12.6 - 206.0 * 0.012)).abs() < 1e-9, "{}", e.supply_v());
    // At 20 °C the wall takes half of an injection (X between 0.6 and 0.1); at cranking speed
    // only 30 % of what comes straight in burns.
    assert!((e.vapor_share() - 0.3).abs() < 1e-9);
    c.pin_log.push_back(PinEvent { cycle: 0, pin: "TO8A".into(), high: true });
    c.pin_log.push_back(PinEvent { cycle: 400_000, pin: "TO8A".into(), high: false });
    c.pin_events += 2;
    e.turn(&mut c, 400_000);
    // The injector opens slower on the starter's sagging supply: 10.1 V, the ECM's own
    // compensation (0.47 ms at 14 V, 0.09 ms more a volt below).
    let dead = e.injector_dead_ms();
    assert!((dead - (1.0 - 0.71 * (e.supply_v() - 8.0) / 8.0)).abs() < 1e-9, "{dead}");
    assert!((0.80..0.84).contains(&dead), "{dead}");
    let injected = (10.0 - dead) * e.spec.injector_gps;
    let film = e.film_mg()[0];
    assert!((film - injected * 0.475).abs() < 0.01, "film {film} of {injected}");
}

#[test]
fn a_throttle_with_inertia_barely_moves_under_a_drive_that_flips_each_control_period() {
    use patina_re::plant::engine::ThrottleMotor;
    let lag = ThrottleMotor { open: (0, 0), close: (0, 0), rest: 0.062, gain: 0.7, close_gain: 1.0, tau_ms: 60.0, damping: 0.0 };
    let heavy = ThrottleMotor { tau_ms: 25.0, damping: 0.7, ..lag };
    // The drive flips between −0.3 and +0.04 every 4 ms; how far the plate swings.
    let swing = |m: &ThrottleMotor| {
        let (mut p, mut v) = (0.042, 0.0);
        let (mut lo, mut hi) = (1.0f64, 0.0f64);
        for k in 0..200 {
            let duty = if k / 4 % 2 == 0 { -0.3 } else { 0.04 };
            (p, v) = m.advance(p, v, duty, 1.0);
            if k > 100 {
                (lo, hi) = (lo.min(p), hi.max(p));
            }
        }
        hi - lo
    };
    assert!(swing(&heavy) < swing(&lag) / 3.0, "{} {}", swing(&heavy), swing(&lag));
    // Both settle where the springs and the drive balance.
    let settle = |m: &ThrottleMotor| (0..2000).fold((0.062, 0.0), |(p, v), _| m.advance(p, v, 0.2, 1.0)).0;
    assert!((settle(&heavy) - (0.062 + 0.7 * 0.2)).abs() < 1e-3);
    assert!((settle(&lag) - settle(&heavy)).abs() < 1e-3);
}

#[test]
fn the_engines_sensors_drive_the_analog_inputs_through_their_curves() {
    use patina_re::plant::engine::{Controls, Engine, EngineSpec, Sensor};
    use patina_re::sh::sh7058::chip::Sh7058;
    let sensor = |channel: usize, quantity: &str, curve: &[(f64, f64)]| Sensor {
        channel,
        frequency: None,
        position: None,
        quantity: quantity.into(),
        curve: curve.to_vec(),
        cylinders: Vec::new(),
    };
    let spec = EngineSpec {
        sensors: vec![
            sensor(3, "coolant_c", &[(-40.0, 4.5), (120.0, 0.5)]),
            sensor(5, "pedal", &[(0.0, 1.0), (1.0, 4.0)]),
            sensor(6, "throttle", &[(0.0, 0.5), (1.0, 4.5)]),
            sensor(19, "throttle", &[(0.0, 4.5), (1.0, 0.5)]),
        ],
        ..vk56de_mechanics()
    };
    let mut c = Sh7058::new();
    let mut e = Engine::new(spec, &c, 800.0, 40_000_000).unwrap();
    e.controls = Controls { throttle: 0.25, pedal: 0.5, coolant_c: 80.0, hold_rpm: Some(800.0), ..Controls::default() };
    e.turn(&mut c, 400_000);
    let counts = |v: f64| (v / 5.0 * 1023.0).round() as u16;
    assert_eq!(c.analog[3], counts(1.5)); // 80 °C: three quarters of the way to 120
    assert_eq!(c.analog[5], counts(2.5));
    assert_eq!(c.analog[6], counts(1.5));
    assert_eq!(c.analog[19], counts(3.5));
    // The VK56DE's own: warm coolant reads near 1.1 V, as Nissan's sensor does at 85 °C.
    let v = vk56de().sensors.iter().find(|s| s.quantity == "coolant_c").unwrap().volts(85.0);
    assert!((v - 1.1).abs() < 0.05, "{v}");
    // Power steering pressure with the wheel straight reads well under the 2.2 V at which
    // the ECM takes it as steering load and holds its idle open loop.
    let psp = vk56de().sensors.iter().find(|s| s.quantity == "steering_mpa").unwrap().volts(Controls::default().steering_mpa);
    assert!(psp < 1.0, "{psp}");
    // Battery current: 2.5 V at 0 A, and a reading that wanders as loads switch (the ECM
    // takes a steady one for a stuck sensor).
    let spec = vk56de();
    let amps = spec.sensors.iter().find(|s| s.quantity == "battery_a").unwrap();
    assert!((amps.volts(0.0) - 2.49).abs() < 0.01);
    let (ch, at) = (amps.channel, amps.position.unwrap());
    let mut c = Sh7058::new();
    let mut e = Engine::new(spec, &c, 650.0, 40_000_000).unwrap();
    e.controls = Controls { hold_rpm: Some(650.0), ..Controls::default() };
    let mut seen = Vec::new();
    for k in 1..=200u64 {
        e.turn(&mut c, k * 40_000);
        seen.push(c.muxed[&(ch, at)]);
    }
    let (lo, hi) = (seen.iter().min().unwrap(), seen.iter().max().unwrap());
    // 8 A charging: about 2.65 V, moving by more than the ECM's 4 counts.
    assert!(hi - lo > 8 && (520..560).contains(&((lo + hi) / 2)), "{lo} {hi}");
}

#[test]
fn the_throttle_passes_air_as_the_vk56de_ecm_expects() {
    use patina_re::plant::engine::{Controls, Engine};
    use patina_re::sh::sh7058::chip::Sh7058;
    // Steady flow: the manifold settled (half a second) at each speed and opening.
    let maf = |rpm: f64, throttle: f64| {
        let mut c = Sh7058::new();
        let mut e = Engine::new(vk56de_mechanics(), &c, rpm, 40_000_000).unwrap();
        e.controls = Controls { throttle, hold_rpm: Some(rpm), ..Controls::default() };
        e.plate = throttle;
        e.turn(&mut c, 20_000_000);
        e.maf_gps()
    };
    // At its idle opening (about 5.5 % at 650 rpm) the ECM expects about 10 g/s.
    let idle = maf(650.0, 0.056);
    assert!((9.0..11.0).contains(&idle), "{idle}");
    // More opening, more air; near atmospheric pressure the throttle no longer chokes the
    // flow: at 650 rpm 40 % open passes nearly what fully open does.
    assert!(maf(1500.0, 0.2) > maf(1500.0, 0.1));
    assert!(maf(650.0, 0.4) > 0.95 * maf(650.0, 1.0));
    assert!(maf(5000.0, 0.4) < 0.8 * maf(5000.0, 1.0));
}

#[test]
fn an_analog_multiplexer_switches_inputs_and_can_irr_flags_waiting_frames() {
    use patina_re::sh::emu::Device;
    use patina_re::sh::sh7058::chip::{AnalogMux, CanFrame, Sh7058};
    let mut c = Sh7058::new();
    // A multiplexer on port bits 15-13 of 0xFFFFF74E in front of AN3; AN4 is plain.
    c.mux = Some(AnalogMux { register: 0xffff_f74e, shift: 13, mask: 7, channels: vec![3] });
    c.analog[3] = 100;
    c.muxed.insert((3, 1), 700);
    c.analog[4] = 200;
    c.muxed.insert((4, 1), 800);
    let an3 = |c: &mut Sh7058| c.read(0xffff_f806, 2, 0) >> 6;
    let an4 = |c: &mut Sh7058| c.read(0xffff_f808, 2, 0) >> 6;
    assert_eq!(an3(&mut c), 100); // position 0: none set there, the plain reading
    c.write(0xffff_f74e, 2, 0x2000, 0);
    assert_eq!(an3(&mut c), 700);
    assert_eq!(an4(&mut c), 200); // not behind it: whatever it selects
    c.write(0xffff_f74e, 2, 0x4000, 0);
    assert_eq!(an3(&mut c), 100);
    // HCAN1 IRR bit 1: a received frame waits in an unmasked mailbox, until RXPR is cleared.
    let mb = 0xffff_d800 + 0x100 + 0x20 * 4;
    c.write(mb, 2, 0x123 << 4, 0);
    c.write(mb + 4, 2, 2 << 8, 0); // receive
    c.write(0xffff_d850, 2, 0xffff, 0); // MBIMR: 31-16 masked
    c.write(0xffff_d852, 2, 0xffff & !(1 << 4), 0); // mailbox 4 unmasked
    assert_eq!(c.read(0xffff_d808, 2, 0) & 2, 0);
    // A frame given at 0 is received whole one frame time later.
    let t = patina_re::sh::sh7058::chip::Hcan::FRAME_CYCLES;
    c.receive(1, CanFrame { cycle: 0, id: 0x123, data: vec![1, 2] });
    assert_eq!(c.read(0xffff_d808, 2, t - 1) & 2, 0);
    assert_eq!(c.read(0xffff_d808, 2, t) & 2, 2);
    c.write(0xffff_d842, 2, 1 << 4, t + 1);
    assert_eq!(c.read(0xffff_d808, 2, t + 2) & 2, 0);
}

#[test]
fn companion_devices_answer_as_the_firmware_checks() {
    use patina_re::sh::emu::Device;
    use patina_re::sh::sh7058::chip::{Loopback, Sh7058, ShiftRegister, SyncSerialDevice};
    // A shift register clocks out what it was sent in the previous selection.
    let mut r = ShiftRegister::default();
    assert_eq!([r.exchange(0x10), r.exchange(0x00)], [0, 0]);
    r.deselect();
    assert_eq!([r.exchange(0x20), r.exchange(0x00)], [0x10, 0x00]);
    r.deselect();
    assert_eq!(r.exchange(0x41), 0x20);
    // An analog input reading a port output back.
    let mut c = Sh7058::new();
    c.looped.push(Loopback { channel: 0, register: 0xffff_f74e, mask: 0x10, high: 900, low: 100, position: None });
    c.write(0xffff_f74e, 2, 0x10, 0);
    assert_eq!(c.read(0xffff_f800, 2, 0) >> 6, 900);
    c.write(0xffff_f74e, 2, 0, 0);
    assert_eq!(c.read(0xffff_f800, 2, 0) >> 6, 100);
}

#[test]
fn a_repeater_answers_its_pattern_and_needs_no_select() {
    use patina_re::sh::sh7058::chip::{Repeater, SyncSerialDevice};
    let mut r = Repeater::new(vec![0xaa, 0x55]);
    assert_eq!([r.exchange(0), r.exchange(0), r.exchange(7)], [0xaa, 0x55, 0xaa]);
    assert_eq!(Repeater::new(Vec::new()).exchange(0), 0xff);
}

#[test]
fn a_throttle_body_follows_its_motor_against_two_springs() {
    use patina_re::plant::engine::ThrottleMotor;
    use patina_re::sh::emu::Device;
    use patina_re::sh::sh7058::chip::Sh7058;
    let m = ThrottleMotor {
        open: (0xffff_f510, 0xffff_f508),
        close: (0xffff_f512, 0xffff_f50a),
        rest: 0.06,
        gain: 1.0,
        close_gain: 0.01,
        tau_ms: 50.0,
        damping: 0.0,
    };
    let mut c = Sh7058::new();
    for (reg, v) in [(0xffff_f508, 320), (0xffff_f50a, 320), (0xffff_f510, 160), (0xffff_f512, 0)] {
        c.write(reg, 2, v, 0);
    }
    assert!((m.duty(&c) - 0.5).abs() < 1e-9);
    // Settles at rest + gain × duty; half way after one time constant (1 − 1/e).
    let settled = (0..400).fold(m.rest, |p, _| m.step(p, 0.5, 1.0));
    assert!((settled - 0.56).abs() < 1e-3, "{settled}");
    let one = m.step(m.rest, 0.5, 50.0);
    assert!((one - (0.06 + 0.5 * (1.0 - (-1.0f64).exp()))).abs() < 1e-9);
    // Below rest the default spring is stiffer: full closing duty moves it 0.01.
    let shut = (0..400).fold(m.rest, |p, _| m.step(p, -1.0, 1.0));
    assert!((shut - 0.05).abs() < 1e-3, "{shut}");
}

#[test]
fn a_board_square_wave_reaches_its_timer_input() {
    use patina_re::sh::sh7058::board::{Board, Sim, cycles};
    // "bra ." at the reset vector's target: the chip runs, the CPU spins.
    let mut rom = vec![0u8; 0x1000];
    rom[0..4].copy_from_slice(&0x100u32.to_be_bytes());
    rom[4..8].copy_from_slice(&0xffff_8000u32.to_be_bytes());
    rom[0x100..0x102].copy_from_slice(&[0xaf, 0xfe]);
    rom[0x102..0x104].copy_from_slice(&[0x00, 0x09]);
    let image = patina_re::Image::new(rom);
    let board = Board { pulses: vec![("TI3D".into(), 20.0)], ..Board::bare() };
    let mut sim = Sim::new(&image, &board);
    {
        use patina_re::sh::emu::Device;
        let mut c = sim.chip.borrow_mut();
        c.write(0xffff_f4aa, 1, 0x50, 0); // ATU3 TIORB: D captures falling edges
        c.write(0xffff_f401, 1, 0x10, 0); // TSTR1: start channel 3
    }
    sim.run(cycles(30.0));
    use patina_re::sh::emu::Device;
    let mut c = sim.chip.borrow_mut();
    let now = sim.machine.cycle;
    assert_ne!(c.read(0xffff_f480, 2, now) & 0x08, 0, "capture D flagged");
    let first = c.read(0xffff_f4a8, 2, now);
    assert_ne!(first, 0);
}

#[test]
fn a_peer_on_the_bus_hears_the_firmware_and_its_frames_reach_the_chip() {
    use patina_re::sh::sh7058::board::{Board, CanPeer, Sim};
    use patina_re::sh::sh7058::chip::CanFrame;
    use std::cell::RefCell;
    use std::rc::Rc;
    #[derive(Default)]
    struct Echo {
        heard: Vec<u16>,
        ticks: u64,
    }
    impl CanPeer for Echo {
        fn tick(&mut self, _ms: u64, sent: &[(usize, CanFrame)], _rpm: Option<f64>, out: &mut Vec<(usize, CanFrame)>) {
            self.ticks += 1;
            for (k, f) in sent {
                self.heard.push(f.id);
                out.push((*k, CanFrame { cycle: 0, id: f.id + 1, data: f.data.clone() }));
            }
        }
    }
    let img = can_tick_image();
    let board = Board::bare();
    let mut sim = Sim::new(&img, &board);
    let peer = Rc::new(RefCell::new(Echo::default()));
    sim.peers.push(Box::new(peer.clone()));
    assert_eq!(sim.run(40_000 * 50), None); // 50 ms
    let p = peer.borrow();
    assert_eq!(p.ticks, 49); // at 1, 2, ... 49 ms (the 50th at the end, not run)
    let sent = sim.report(None).can_sent[0].count;
    assert!(sent >= 7 && p.heard.len() >= sent - 1 && p.heard.iter().all(|&id| id == 0x1f9));
    // No mailbox receives 0x1fa: the peer's frames reached the controller and were dropped.
    assert_eq!(sim.report(None).can_dropped, p.heard.len());
}

#[test]
fn a_full_can_mailbox_holds_up_only_its_own_identifier() {
    use patina_re::sh::emu::Device;
    use patina_re::sh::sh7058::chip::{CanFrame, Sh7058};
    let mut c = Sh7058::new();
    // HCAN1 mailboxes 4 and 5 receive 0x123 and 0x456.
    for (n, id) in [(4u32, 0x123u32), (5, 0x456)] {
        let mb = 0xffff_d800 + 0x100 + 0x20 * n;
        c.write(mb, 2, id << 4, 0);
        c.write(mb + 4, 2, 2 << 8, 0);
    }
    // Given together, the frames cross the bus one after another: they land a frame time
    // apart, the last (0x456) at four frame times.
    let t = patina_re::sh::sh7058::chip::Hcan::FRAME_CYCLES;
    let now = 4 * t;
    let rxpr = |c: &mut Sh7058| c.read(0xffff_d842, 2, now);
    let byte0 = |c: &mut Sh7058, n: u32| c.read(0xffff_d800 + 0x100 + 0x20 * n + 8, 1, now);
    c.receive(1, CanFrame { cycle: 0, id: 0x123, data: vec![1] });
    c.receive(1, CanFrame { cycle: 0, id: 0x123, data: vec![2] });
    c.receive(1, CanFrame { cycle: 0, id: 0x123, data: vec![3] });
    c.receive(1, CanFrame { cycle: 0, id: 0x456, data: vec![9] });
    assert_eq!(c.read(0xffff_d842, 2, t), 1 << 4, "only the first has landed");
    // The second 0x123 waits for mailbox 4 (then the third replaces it); 0x456 is not held up.
    assert_eq!(rxpr(&mut c), 1 << 4 | 1 << 5);
    assert_eq!((byte0(&mut c, 4), byte0(&mut c, 5)), (1, 9));
    assert_eq!(c.can[1].overrun, 1);
    // Emptied, mailbox 4 takes the waiting frame one frame time later, not at once: a
    // register self-test that clears the flags and reads them straight back sees them clear.
    c.write(0xffff_d842, 2, 1 << 4, now + 1);
    assert_eq!(c.read(0xffff_d842, 2, now + 1), 1 << 5);
    let byte0_at = |c: &mut Sh7058, cycle: u64| c.read(0xffff_d800 + 0x100 + 0x20 * 4 + 8, 1, cycle);
    assert_eq!(byte0_at(&mut c, now + 2), 1);
    assert_eq!(byte0_at(&mut c, now + 1 + t), 3);
    assert!(c.can[1].to_receive.is_empty());
}

#[test]
fn can_flag_registers_clear_when_written_one() {
    use patina_re::sh::emu::Device;
    use patina_re::sh::sh7058::chip::Sh7058;
    let mut c = Sh7058::new();
    // A register self-test: all ones written to the flag registers, which must read back 0.
    for reg in [0xffff_d808u32, 0xffff_d840, 0xffff_d842, 0xffff_d848, 0xffff_d84a, 0xffff_d858, 0xffff_d85a] {
        c.write(reg, 2, 0xffff, 0);
        assert_eq!(c.read(reg, 2, 0), 0, "{reg:#x}");
    }
    // Configuration registers keep what is written.
    c.write(0xffff_d804, 2, 0xf210, 0);
    assert_eq!(c.read(0xffff_d804, 2, 0), 0xf210);
}

#[test]
fn a_can_reset_clears_the_transmit_acknowledgements() {
    use patina_re::sh::emu::Device;
    use patina_re::sh::sh7058::chip::Sh7058;
    let mut c = Sh7058::new();
    // Mailbox 1 sends; its acknowledgement shows in IRR bit 8 until a reset.
    c.write(0xffff_d822, 2, 1 << 1, 0);
    assert_eq!(c.read(0xffff_d808, 2, 0) & 0x100, 0x100);
    c.write(0xffff_d800, 2, 1, 0);
    c.write(0xffff_d800, 2, 0, 0);
    assert_eq!(c.read(0xffff_d832, 2, 0), 0);
    // Only the reset flag is left, and it clears when written one.
    assert_eq!(c.read(0xffff_d808, 2, 0), 1);
    c.write(0xffff_d808, 2, 1, 0);
    assert_eq!(c.read(0xffff_d808, 2, 0), 0);
}

#[test]
fn port_inputs_read_back_pwm_loads_and_square_waves() {
    use patina_re::sh::emu::Device;
    use patina_re::sh::sh7058::chip::{PinWave, PwmSense, Sh7058};
    let mut c = Sh7058::new();
    // A solenoid on a PWM output read back on port J bit 9: low while driven over half the time.
    c.pwm_senses.push(PwmSense { register: 0xffff_f76c, mask: 0x200, duty: 0xffff_f592, cycle: 0xffff_f58a });
    c.write(0xffff_f58a, 2, 0x101d, 0);
    assert_eq!(c.read(0xffff_f76c, 2, 0) & 0x200, 0x200);
    c.write(0xffff_f592, 2, 0x101d, 0);
    assert_eq!(c.read(0xffff_f76c, 2, 0) & 0x200, 0);
    c.write(0xffff_f592, 2, 0x400, 0);
    assert_eq!(c.read(0xffff_f76c, 1, 0) & 0x2, 0x2, "the register's high byte");
    // A heartbeat on port H bit 8: high the first half of each period, low the second.
    c.waves.push(PinWave { register: 0xffff_f72c, mask: 0x100, period: 1000 });
    assert_eq!(c.read(0xffff_f72c, 2, 100) & 0x100, 0x100);
    assert_eq!(c.read(0xffff_f72c, 2, 700) & 0x100, 0);
    assert_eq!(c.read(0xffff_f72c, 2, 1200) & 0x100, 0x100);
}

#[test]
fn after_key_off_the_board_lasts_while_its_relay_is_held_and_its_watchdog_fed() {
    use patina_re::sh::emu::Device;
    use patina_re::sh::sh7058::board::{Board, Sim, Watchdog, cycles};
    // "bra ." at the reset vector's target: the test drives port L itself.
    let mut rom = vec![0u8; 0x1000];
    rom[0..4].copy_from_slice(&0x100u32.to_be_bytes());
    rom[4..8].copy_from_slice(&0xffff_8000u32.to_be_bytes());
    rom[0x100..0x102].copy_from_slice(&[0xaf, 0xfe]);
    rom[0x102..0x104].copy_from_slice(&[0x00, 0x09]);
    let image = patina_re::Image::new(rom);
    // Key on port L bit 4, power relay held by bit 6, watchdog fed by toggling bit 5.
    let board = Board {
        key: Some((0xffff_f75e, 0x10)),
        power_hold: Some((0xffff_f75e, 0x40)),
        watchdog: Some(Watchdog { register: 0xffff_f75e, mask: 0x20, timeout_ms: 50.0, start_ms: None }),
        ..Board::bare()
    };
    let port_l = |sim: &Sim, v: u32| sim.chip.borrow_mut().write(0xffff_f75e, 2, v, sim.machine.cycle);
    // Fed every 10 ms with the relay held, the board stays up until the relay is released.
    let mut sim = Sim::new(&image, &board);
    port_l(&sim, 0x40);
    sim.run(cycles(5.0));
    sim.key_off();
    for k in 0..20 {
        port_l(&sim, 0x40 | if k % 2 == 0 { 0x20 } else { 0 });
        assert!(sim.run_powered(cycles(10.0)).is_none());
        assert_eq!(sim.power_off_ms, None, "{k}");
    }
    port_l(&sim, 0);
    sim.run_powered(cycles(10.0));
    assert!(sim.power_off_ms.is_some_and(|ms| ms > 200.0) && !sim.watchdog_bit);
    // Left unfed, the relay still held: the watchdog takes it down 50 ms after the last feed.
    let mut sim = Sim::new(&image, &board);
    port_l(&sim, 0x60);
    sim.run(cycles(5.0));
    sim.key_off();
    sim.run_powered(cycles(200.0));
    let off = sim.power_off_ms.unwrap();
    assert!(sim.watchdog_bit && (50.0..53.0).contains(&off), "{off}");
    // With the key on a starved watchdog is not modelled: the board stays up.
    let mut sim = Sim::new(&image, &board);
    sim.run_powered(cycles(200.0));
    assert_eq!(sim.power_off_ms, None);
}

#[test]
fn the_manifold_fills_through_the_plate_and_the_pistons_lose_its_depression() {
    use patina_re::plant::engine::{Controls, Engine};
    use patina_re::sh::sh7058::chip::Sh7058;
    let spec = vk56de_mechanics();
    assert!(spec.pumping && spec.manifold_l > 0.0);
    let mut c = Sh7058::new();
    let mut e = Engine::new(spec, &c, 700.0, 40_000_000).unwrap();
    e.controls = Controls { throttle: 0.05, hold_rpm: Some(700.0), ..Controls::default() };
    e.plate = 0.05;
    // At idle the manifold empties to a depression the pistons work against: tens of N·m
    // for a 5.6 L engine.
    e.turn(&mut c, 40_000_000);
    let (idle_maf, idle_pumping) = (e.maf_gps(), e.pumping_nm());
    assert!((15.0..45.0).contains(&idle_pumping), "{idle_pumping}");
    // The plate opens: the meter ahead of the throttle sees the manifold filling at once,
    // more than the steady flow the engine settles to; the depression goes.
    e.controls.throttle = 0.3;
    e.plate = 0.3;
    e.turn(&mut c, 40_000_000 + 400_000);
    let filling = e.maf_gps();
    e.turn(&mut c, 80_000_000);
    let settled = e.maf_gps();
    assert!(filling > 1.2 * settled && settled > idle_maf, "{idle_maf} {filling} {settled}");
    assert!(e.pumping_nm() < idle_pumping / 2.0, "{}", e.pumping_nm());
}

/// The timer-tick image: a compare-match interrupt every 6.5 ms that sends 0x1f9 from HCAN1
/// mailbox 3, the CPU sleeping between.
fn can_tick_image() -> Image {
    // The timer-tick image from above, sending 0x1f9 from its interrupt and sleeping between.
    let mut img = vec![0u8; 0x10000];
    img[0..4].copy_from_slice(&0x2000u32.to_be_bytes());
    img[4..8].copy_from_slice(&0xffff_7000u32.to_be_bytes());
    img[120 * 4..120 * 4 + 4].copy_from_slice(&0x2100u32.to_be_bytes());
    assemble(
        &mut img,
        0x2000,
        &[
            Op::Long(1, 0xffff_ed0a),
            Op::Long(0, 0xa000),
            Op::Raw(0x2101),
            Op::Long(1, 0xffff_f482),
            Op::Raw(0xe001),
            Op::Raw(0x2101),
            Op::Long(1, 0xffff_f401),
            Op::Raw(0xe010),
            Op::Raw(0x2100),
            Op::Raw(0xe000),
            Op::Raw(0x400e),
            Op::Raw(0x001b),
            Op::Raw(0xaffd),
            Op::Raw(NOP),
        ],
    );
    // Handler: clear the flag, send 0x1f9 from HCAN1 mailbox 3 (the match recurs every turn
    // of the 16-bit counter: 65536 counts, 6.5 ms).
    assemble(
        &mut img,
        0x2100,
        &[
            Op::Raw(0x2f06),
            Op::Raw(0x2f16),
            Op::Long(1, 0xffff_f480),
            Op::Raw(0xe000),
            Op::Raw(0x2101),
            Op::Long(1, 0xffff_d960),
            Op::Long(0, 0x1f9 << 4),
            Op::Raw(0x2101),
            Op::Long(1, 0xffff_d964),
            Op::Raw(0xe001),
            Op::Raw(0x2101),
            Op::Long(1, 0xffff_d822),
            Op::Raw(0xe008),
            Op::Raw(0x2101),
            Op::Raw(0x61f6),
            Op::Raw(0x60f6),
            Op::Raw(0x002b),
            Op::Raw(NOP),
        ],
    );
    Image::new(img)
}

#[test]
fn a_forked_board_runs_on_exactly_as_the_original_would() {
    use patina_re::sh::sh7058::board::{Board, CanPeer, Sim};
    use patina_re::sh::sh7058::chip::CanFrame;
    use std::cell::RefCell;
    use std::rc::Rc;
    #[derive(Default, Clone)]
    struct Count {
        heard: usize,
    }
    impl CanPeer for Count {
        fn tick(&mut self, _ms: u64, sent: &[(usize, CanFrame)], _rpm: Option<f64>, _out: &mut Vec<(usize, CanFrame)>) {
            self.heard += sent.len();
        }
    }
    let img = can_tick_image();
    let mut a = Sim::new(&img, &Board::bare());
    let peer = Rc::new(RefCell::new(Count::default()));
    a.peers.push(Box::new(peer.clone()));
    assert_eq!(a.run(40_000 * 20), None);
    let copy = Rc::new(RefCell::new(peer.borrow().clone()));
    let mut b = a.fork(vec![Box::new(copy.clone())]).expect("fork");
    // The copy runs on its own: the original stands still while it runs.
    let at = a.machine.cycle;
    assert_eq!(b.run(40_000 * 30), None);
    assert_eq!(a.machine.cycle, at);
    assert_eq!(a.run(40_000 * 30), None);
    // ... and both end the same: the processor, the chip, what was sent and heard.
    assert_eq!((a.machine.cycle, a.machine.pc, a.machine.r), (b.machine.cycle, b.machine.pc, b.machine.r));
    assert_eq!(a.report(None).can_sent[0].count, b.report(None).can_sent[0].count);
    assert_eq!(peer.borrow().heard, copy.borrow().heard);
    assert!(peer.borrow().heard > 0);
    assert_eq!(format!("{:?}", a.chip.borrow().io), format!("{:?}", b.chip.borrow().io));
    // The peers must be given one for one.
    assert!(a.fork(Vec::new()).is_err());
}

#[test]
fn the_9gc4b_split_pair_checksum_is_found_where_its_sums_meet() {
    let lib = patina_defs::Library::load_default().unwrap();
    let Some(path) = patina_re::rig::find_image(&lib, "9GC4B") else {
        eprintln!("no 9GC4B image in the projects: skipped");
        return;
    };
    let img = Image::new(std::fs::read(path).unwrap());
    let found = checksum::find(&img);
    // [O] notes/KNOWLEDGE.md: from 0x8204, the word at 0x20000 left out, the pair at 0x9690 / 0x9688.
    assert!(found.iter().any(|f| f.kind == checksum::Kind::SplitPair && f.split == Some(0x20000) && (f.sum_at, f.xor_at) == (0x9690, 0x9688)), "{found:#?}");
}

#[test]
fn a_tail_call_is_a_call_with_its_arguments() {
    // 0x100: mov.l @(pool),r2 ; mov #77,r4 ; jmp @r2 ; nop ; pool: 0x00000400 (the routine).
    let mut rom = vec![0u8; 0x800];
    rom[0x100..0x108].copy_from_slice(&[0xd2, 0x01, 0xe4, 0x4d, 0x42, 0x2b, 0x00, 0x09]);
    rom[0x108..0x10c].copy_from_slice(&0x400u32.to_be_bytes());
    rom[0x400..0x404].copy_from_slice(&[0x00, 0x0b, 0x00, 0x09]); // rts ; nop
    let img = Image::new(rom);
    let tails = patina_re::analysis::code::tail_calls(&img);
    let c = tails.iter().find(|c| c.at == 0x104).expect("the jmp is a tail call");
    assert_eq!(c.target, Some(0x400));
    assert_eq!(c.regs[&4], Value::Const { value: 77 });
}
