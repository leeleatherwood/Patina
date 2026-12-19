//! The CPU32 interpreter, instruction by instruction. Encodings checked against an independent
//! 68k disassembler; results and flags from the M68000 family programmer's reference and the
//! CPU32 Reference Manual (TBL examples 1 and 2 of §4.6).

use patina_re::Image;
use patina_re::cpu32;
use patina_re::cpu32::emu::Machine;
use patina_re::sh::emu::Stop;

const X: u16 = 0x10;
const N: u16 = 0x08;
const Z: u16 = 0x04;
const V: u16 = 0x02;
const C: u16 = 0x01;

/// An image with `code` at 0x400 (then `rts`), a vector table pointing every exception at
/// 0x300 (`rte` there), SSP 0xff8000, and `data` at 0x1000.
fn image(code: &str, data: &[u8]) -> Image {
    let mut b = vec![0u8; 0x2000];
    b[0..4].copy_from_slice(&0x00ff_8000u32.to_be_bytes());
    b[4..8].copy_from_slice(&0x400u32.to_be_bytes());
    for v in 2..256 {
        b[v * 4..v * 4 + 4].copy_from_slice(&0x300u32.to_be_bytes());
    }
    b[0x300..0x302].copy_from_slice(&[0x4e, 0x73]);
    let code: Vec<u8> = (0..code.replace(' ', "").len() / 2).map(|i| u8::from_str_radix(&code.replace(' ', "")[2 * i..2 * i + 2], 16).unwrap()).collect();
    b[0x400..0x400 + code.len()].copy_from_slice(&code);
    b[0x400 + code.len()..0x402 + code.len()].copy_from_slice(&[0x4e, 0x75]);
    b[0x1000..0x1000 + data.len()].copy_from_slice(data);
    Image::new(b)
}

/// Run `code` as a routine with registers set by `setup`; returns the machine.
fn run(code: &str, data: &[u8], setup: impl FnOnce(&mut Machine)) -> Machine {
    let img = image(code, data);
    let mut m = Machine::new(&img);
    m.a[7] = 0x00ff_8000;
    setup(&mut m);
    m.call(0x400);
    let stop = m.run(1000);
    assert_eq!(stop, Stop::Returned, "pc {:#x}", m.pc);
    m
}

fn ccr(m: &Machine) -> u16 {
    m.sr & 0x1f
}

#[test]
fn moves_and_flags() {
    let m = run("70ff", &[], |_| {});
    assert_eq!(m.d[0], 0xffff_ffff);
    assert_eq!(ccr(&m), N);
    // move.w d0,$fa00.w writes to 0xfffa00 (absolute short sign-extends; 24-bit bus).
    let m = run("31c0 fa00 3038 fa00", &[], |m| m.d[0] = 0x1234_5678);
    assert_eq!(m.peek(0xfffa00, 2), Some(0x5678));
    let m = run("2018", &[1, 2, 3, 4], |m| m.a[0] = 0x1000);
    assert_eq!((m.d[0], m.a[0]), (0x0102_0304, 0x1004));
    // A byte pushed or popped through a7 moves it by 2.
    let m = run("1f00 2c4f 121f", &[], |m| m.d[0] = 0x5a);
    assert_eq!((m.a[6], m.d[1] & 0xff, m.a[7]), (0x00ff_7ffa, 0x5a, 0x00ff_8000));
}

#[test]
fn add_sub_cmp() {
    let m = run("d041", &[], |m| {
        m.d[0] = 0x7fff;
        m.d[1] = 1;
    });
    assert_eq!(m.d[0] & 0xffff, 0x8000);
    assert_eq!(ccr(&m), N | V);
    let m = run("9001", &[], |m| {
        m.d[0] = 0;
        m.d[1] = 1;
    });
    assert_eq!(m.d[0] & 0xff, 0xff);
    assert_eq!(ccr(&m), X | N | C);
    // cmp leaves X alone.
    let m = run("003c 0010 b081", &[], |m| {
        m.d[0] = 5;
        m.d[1] = 5;
    });
    assert_eq!(ccr(&m), X | Z);
    // addx keeps Z only when the result is zero (and it was set).
    let m = run("44fc 0014 d181", &[], |m| {
        m.d[0] = 0xffff_ffff;
        m.d[1] = 0;
    });
    assert_eq!(m.d[0], 0);
    assert_eq!(ccr(&m), X | Z | C);
    let m = run("44fc 0004 9181", &[], |m| {
        m.d[0] = 0;
        m.d[1] = 0;
    });
    assert_eq!(ccr(&m), Z);
    let m = run("4480", &[], |m| m.d[0] = 0x8000_0000);
    assert_eq!(m.d[0], 0x8000_0000);
    assert_eq!(ccr(&m), X | N | V | C);
    let m = run("5648 5380", &[], |m| {
        m.a[0] = 0xffff_fffe;
        m.d[0] = 0;
    });
    assert_eq!((m.a[0], m.d[0]), (1, 0xffff_ffff));
}

#[test]
fn shifts_and_rotates() {
    let m = run("e340", &[], |m| m.d[0] = 0x4000);
    assert_eq!(m.d[0], 0x8000);
    assert_eq!(ccr(&m), N | V);
    let m = run("e880", &[], |m| m.d[0] = 0x8000_0010);
    assert_eq!(m.d[0], 0xf800_0001);
    assert_eq!(ccr(&m), N);
    let m = run("e248", &[], |m| m.d[0] = 0x0003);
    assert_eq!(m.d[0], 1);
    assert_eq!(ccr(&m), X | C);
    let m = run("e318", &[], |m| m.d[0] = 0x81);
    assert_eq!(m.d[0], 0x03);
    assert_eq!(ccr(&m), C);
    // roxl through X: X in at the bottom, the top bit out to X and C.
    let m = run("003c 0010 e350", &[], |m| m.d[0] = 0x8000);
    assert_eq!(m.d[0] & 0xffff, 0x0001);
    assert_eq!(ccr(&m), X | C);
    // A zero count from a register: C = X for roxr, X kept.
    let m = run("003c 0010 e2b0", &[], |m| {
        m.d[0] = 0x10;
        m.d[1] = 64;
    });
    assert_eq!(m.d[0], 0x10);
    assert_eq!(ccr(&m), X | C);
}

#[test]
fn multiply_divide() {
    let m = run("c0c1", &[], |m| {
        m.d[0] = 0xffff;
        m.d[1] = 0xffff;
    });
    assert_eq!(m.d[0], 0xfffe_0001);
    let m = run("c1c1", &[], |m| {
        m.d[0] = 0xffff;
        m.d[1] = 3;
    });
    assert_eq!(m.d[0], 0xffff_fffd);
    let m = run("80c1", &[], |m| {
        m.d[0] = 100_003;
        m.d[1] = 10;
    });
    assert_eq!(m.d[0], 3 << 16 | 10_000);
    // Quotient overflow: V, the register untouched.
    let m = run("80c1", &[], |m| {
        m.d[0] = 0x0010_0000;
        m.d[1] = 1;
    });
    assert_eq!((m.d[0], ccr(&m) & V), (0x0010_0000, V));
    let m = run("81c1", &[], |m| {
        m.d[0] = (-7i32) as u32;
        m.d[1] = 2;
    });
    assert_eq!(m.d[0], 0xffff_fffd);
    let m = run("4c01 0402", &[], |m| {
        m.d[0] = 0x8000_0000;
        m.d[1] = 4;
    });
    assert_eq!((m.d[2], m.d[0]), (2, 0));
    let m = run("4c41 0002", &[], |m| {
        m.d[0] = 17;
        m.d[1] = 5;
    });
    assert_eq!((m.d[0], m.d[2]), (3, 2));
    let m = run("4c41 0800", &[], |m| {
        m.d[0] = (-20i32) as u32;
        m.d[1] = 3;
    });
    assert_eq!(m.d[0] as i32, -6);
}

#[test]
fn divide_by_zero_takes_vector_5_with_a_format_2_frame() {
    let img = image("80fc 0000", &[]);
    let mut m = Machine::new(&img);
    m.reset();
    m.run(1);
    assert_eq!(m.pc, 0x300);
    assert_eq!(m.taken.get(&5), Some(&1));
    let sp = m.a[7];
    assert_eq!(m.peek(sp + 2, 4), Some(0x404));
    assert_eq!(m.peek(sp + 6, 2), Some(0x2014));
    assert_eq!(m.peek(sp + 8, 4), Some(0x400));
    m.run(1);
    assert_eq!((m.pc, m.a[7]), (0x404, 0x00ff_8000));
}

#[test]
fn bits() {
    let m = run("0800 0003", &[], |m| m.d[0] = 8);
    assert_eq!(ccr(&m) & Z, 0);
    let m = run("03d0", &[], |m| {
        m.a[0] = 0x00ff_9000;
        m.set_memory(0x00ff_9000, &[0]);
        m.d[1] = 9;
    });
    // In memory the bit number is taken modulo 8.
    assert_eq!(m.peek(0x00ff_9000, 1), Some(2));
    let m = run("0880 0021", &[], |m| m.d[0] = 0xffff_ffff);
    assert_eq!(m.d[0], 0xffff_fffd);
}

#[test]
fn stack_calls_and_loops() {
    let m = run("48e7 c080 7000 7200 307c 0000 4cdf 0103", &[], |m| {
        m.d[0] = 1;
        m.d[1] = 2;
        m.a[0] = 3;
    });
    assert_eq!((m.d[0], m.d[1], m.a[0], m.a[7]), (1, 2, 3, 0x00ff_8000));
    let m = run("4e56 fff8 2d40 fffc 4e5e", &[], |m| {
        m.a[6] = 0x1234;
        m.d[0] = 0xcafe;
    });
    assert_eq!(m.a[6], 0x1234);
    assert_eq!(m.peek(0x00ff_7ff4, 4), Some(0xcafe));
    // dbra: d0 + 1 passes.
    let m = run("7200 7004 5281 51c8 fffc", &[], |_| {});
    assert_eq!((m.d[1], m.d[0] & 0xffff), (5, 0xffff));
    // bsr.w to a routine that sets d0 and returns; rtd pops extra bytes.
    let m = run("6100 0006 6000 0006 7007 4e75", &[], |_| {});
    assert_eq!(m.d[0], 7);
    let m = run("4878 0000 6100 0006 6000 0008 7009 4e74 0004", &[], |_| {});
    assert_eq!((m.d[0], m.a[7]), (9, 0x00ff_8000));
}

#[test]
fn traps_and_rte() {
    let img = image("4e47 7001", &[]);
    let mut m = Machine::new(&img);
    m.reset();
    m.run(1);
    assert_eq!(m.pc, 0x300);
    assert_eq!(m.taken.get(&39), Some(&1));
    assert_eq!(m.peek(m.a[7] + 6, 2), Some(39 * 4));
    m.run(2);
    assert_eq!((m.pc, m.d[0]), (0x404, 1));
}

#[test]
fn interrupts_respect_the_mask() {
    use patina_re::sh::emu::{Device, Irq};
    struct Line;
    impl Device for Line {
        fn holds(&self, _: u32) -> bool {
            false
        }
        fn read(&mut self, _: u32, _: u8, _: u64) -> u32 {
            0
        }
        fn write(&mut self, _: u32, _: u8, _: u32, _: u64) {}
        fn interrupt(&mut self, _: u64) -> Option<Irq> {
            Some(Irq { vector: 0, level: 3 })
        }
    }
    // Mask 7, then lowered to 2 by move to sr: the level-3 autovector (27) is taken.
    let img = image("4e71 46fc 2200 4e71", &[]);
    let mut m = Machine::new(&img);
    m.add_device(Box::new(Line));
    m.reset();
    m.run(2);
    assert!(m.taken.is_empty());
    m.run(1);
    assert_eq!(m.taken.get(&27), Some(&1));
    assert_eq!((m.sr >> 8) & 7, 3);
}

#[test]
fn bcd_and_misc() {
    let m = run("c101", &[], |m| {
        m.d[0] = 0x45;
        m.d[1] = 0x38;
    });
    assert_eq!(m.d[0] & 0xff, 0x83);
    let m = run("44fc 0000 8101", &[], |m| {
        m.d[0] = 0x10;
        m.d[1] = 0x01;
    });
    assert_eq!(m.d[0] & 0xff, 0x09);
    let m = run("4880", &[], |m| m.d[0] = 0x1234_0080);
    assert_eq!(m.d[0], 0x1234_ff80);
    let m = run("48c0", &[], |m| m.d[0] = 0x0000_8000);
    assert_eq!(m.d[0], 0xffff_8000);
    let m = run("49c0", &[], |m| m.d[0] = 0x80);
    assert_eq!(m.d[0], 0xffff_ff80);
    let m = run("4840", &[], |m| m.d[0] = 0x1234_5678);
    assert_eq!(m.d[0], 0x5678_1234);
    let m = run("44fc 0004 57c0", &[], |m| m.d[0] = 0);
    assert_eq!(m.d[0], 0xff);
    let m = run("4ad0", &[], |m| {
        m.set_memory(0x00ff_9000, &[1]);
        m.a[0] = 0x00ff_9000;
    });
    assert_eq!(m.peek(0x00ff_9000, 1), Some(0x81));
    let m = run("4000", &[], |m| m.d[0] = 1);
    assert_eq!(m.d[0] & 0xff, 0xff);
    let m = run("4640", &[], |m| m.d[0] = 0xffff_00ff);
    assert_eq!(m.d[0], 0xffff_ff00);
    let m = run("0240 f0f0", &[], |m| m.d[0] = 0xffff);
    assert_eq!(m.d[0], 0xf0f0);
    let m = run("b340", &[], |m| {
        m.d[0] = 0xff;
        m.d[1] = 0x0f;
    });
    assert_eq!(m.d[0], 0xf0);
    let m = run("c189", &[], |m| {
        m.d[0] = 1;
        m.a[1] = 2;
    });
    assert_eq!((m.d[0], m.a[1]), (2, 1));
    let m = run("0188 0002", &[], |m| {
        m.d[0] = 0xabcd;
        m.a[0] = 0x00ff_9000;
    });
    assert_eq!((m.peek(0x00ff_9002, 1), m.peek(0x00ff_9004, 1)), (Some(0xab), Some(0xcd)));
    // cmp2: inside the bounds 10..20 → C clear; equal to a bound → Z.
    let m = run("02d0 0000", &[0, 10, 0, 20], |m| {
        m.a[0] = 0x1000;
        m.d[0] = 20;
    });
    assert_eq!(ccr(&m) & (Z | C), Z);
}

#[test]
fn addressing_modes() {
    let m = run("3030 1a00", &[0, 0, 0x12, 0x34], |m| {
        m.a[0] = 0x1000;
        m.d[1] = 1;
    });
    assert_eq!(m.d[0] & 0xffff, 0x1234);
    let m = run("43fa 0004", &[], |_| {});
    assert_eq!(m.a[1], 0x406);
    // Memory indirect: the pointer at a0 + 4, then the word there.
    let m = run("3030 0161 0004", &[0, 0, 0, 0, 0, 0, 0x10, 0x08, 0xbe, 0xef], |m| m.a[0] = 0x1000);
    assert_eq!(m.d[0] & 0xffff, 0xbeef);
}

/// CPU32 Reference Manual §4.6, examples 1 and 2: word tables, entry from Dx[15:8], fraction
/// from Dx[7:0], rounded to nearest.
#[test]
fn table_lookup_and_interpolate() {
    let mut table = vec![0u8; 0x200];
    let put = |t: &mut Vec<u8>, i: usize, v: u16| t[2 * i..2 * i + 2].copy_from_slice(&v.to_be_bytes());
    put(&mut table, 0xa3, 1669);
    put(&mut table, 0xa4, 1679);
    put(&mut table, 2, 1311);
    put(&mut table, 3, 1966);
    let m = run("f810 0140", &table, |m| {
        m.a[0] = 0x1000;
        m.d[0] = 0xa380;
    });
    assert_eq!(m.d[0] & 0xffff, 1674);
    let m = run("f810 0140", &table, |m| {
        m.a[0] = 0x1000;
        m.d[0] = 0x028e;
    });
    assert_eq!(m.d[0] & 0xffff, 1674);
    // Unrounded: entry × 256 + difference × fraction, the fraction in Dx[7:0].
    let m = run("f810 0540", &table, |m| {
        m.a[0] = 0x1000;
        m.d[0] = 0x028e;
    });
    assert_eq!(m.d[0], 1311 * 256 + 655 * 142);
    // Signed: a falling pair of negative entries.
    let mut t2 = vec![0u8; 8];
    t2[0..2].copy_from_slice(&(-100i16).to_be_bytes());
    t2[2..4].copy_from_slice(&(-200i16).to_be_bytes());
    let m = run("f810 0940", &t2, |m| {
        m.a[0] = 0x1000;
        m.d[0] = 0x0080;
    });
    assert_eq!(m.d[0] as u16 as i16, -150);
    assert_eq!(ccr(&m) & N, N);
    // Register form: between d1 and d2 at the fraction in d0.
    let m = run("f801 0082", &[], |m| {
        m.d[0] = 0x40;
        m.d[1] = 1000;
        m.d[2] = 2000;
    });
    assert_eq!(m.d[0], 1250);
}

#[test]
fn decode_text() {
    let img = image("f839 4140 0000 e2be 4e7b 8801 1db8 2175 1990", &[]);
    let t: Vec<String> = cpu32::disassemble(&img, 0x400, 3).into_iter().map(|i| i.text).collect();
    assert_eq!(t, ["tblu.w $e2be.l,d4", "movec a0,vbr", "move.b $2175.w,0(z,d1.l)"]);
}

#[test]
fn held_ram_lets_the_named_stores_through() {
    // move.b #$a5,(a0); move.b (a0),d0; move.b #$5a,(a0); move.b (a0),d1 — with the byte held
    // at 0 and only the first store let through (a RAM self-test's).
    let m = run("10bc 00a5 1010 10bc 005a 1210", &[], |m| {
        m.a[0] = 0xff9000;
        m.pin_byte(0xff9000, 0xff, 0);
        m.unpinned_at(0x400);
    });
    assert_eq!((m.d[0] & 0xff, m.d[1] & 0xff), (0xa5, 0));
}
