//! The SH-2A (SH7254R): its instructions decoded and run, on invented code.
//!
//! Encodings are GNU binutils' `opcodes/sh-opc.h` (its `arch_sh2a*` entries); each test's
//! words are built from those bit patterns. The SH-2E path must not see any of them.

use patina_re::sh::emu::{Irq, Machine, Stop};
use patina_re::sh::{self, Cpu};
use patina_re::{Effect, Image};

fn image(code: &[(u32, &[u16])], longs: &[(u32, u32)]) -> Image {
    let mut b = vec![0u8; 0x4000];
    for (at, ops) in code {
        for (i, op) in ops.iter().enumerate() {
            let a = *at as usize + 2 * i;
            b[a..a + 2].copy_from_slice(&op.to_be_bytes());
        }
    }
    for (at, v) in longs {
        b[*at as usize..*at as usize + 4].copy_from_slice(&v.to_be_bytes());
    }
    Image::new(b)
}

fn text(words: &[u16]) -> (String, u8) {
    let img = image(&[(0x1000, words)], &[]);
    let i = sh::decode_as(&img, 0x1000, Cpu::Sh2a).unwrap();
    (i.text, i.size)
}

#[test]
fn the_32_bit_instructions_decode_with_their_fields() {
    // movi20 #imm20,Rn: 0000nnnniiii0000 iiiiiiiiiiiiiiii (sign-extended 20 bits).
    assert_eq!(text(&[0x0370, 0x1234]), ("movi20 #463412,r3".into(), 4));
    assert_eq!(text(&[0x03f0, 0xffff]), ("movi20 #-1,r3".into(), 4));
    // movi20s: the same, shifted left 8.
    assert_eq!(text(&[0x0511, 0x0002]), ("movi20s #16777728,r5".into(), 4));
    // mov.{b,w,l} Rm,@(disp12,Rn): 0011nnnnmmmm0001 00{00,01,10}dddddddddddd, scaled 1/2/4.
    assert_eq!(text(&[0x3121, 0x0123]), ("mov.b r2,@(291,r1)".into(), 4));
    assert_eq!(text(&[0x3121, 0x1123]), ("mov.w r2,@(582,r1)".into(), 4));
    assert_eq!(text(&[0x3121, 0x2123]), ("mov.l r2,@(1164,r1)".into(), 4));
    // mov.{b,w,l} @(disp12,Rm),Rn: 01{00,01,10}; movu.{b,w}: 100{0,1}.
    assert_eq!(text(&[0x3121, 0x6004]), ("mov.l @(16,r2),r1".into(), 4));
    assert_eq!(text(&[0x3121, 0x8fff]), ("movu.b @(4095,r2),r1".into(), 4));
    assert_eq!(text(&[0x3121, 0x9001]), ("movu.w @(2,r2),r1".into(), 4));
    // fmov.s FRm,@(disp12,Rn) 0011 / fmov.s @(disp12,Rm),FRn 0111.
    assert_eq!(text(&[0x3121, 0x3001]), ("fmov.s fr2,@(4,r1)".into(), 4));
    // Bit operations on memory: 0011nnnn0iii1001 then the operation and disp12.
    assert_eq!(text(&[0x3459, 0x0010]), ("bclr.b #5,@(16,r4)".into(), 4));
    assert_eq!(text(&[0x3409, 0x1000]), ("bset.b #0,@(0,r4)".into(), 4));
    assert_eq!(text(&[0x3479, 0x2001]), ("bst.b #7,@(1,r4)".into(), 4));
    assert_eq!(text(&[0x3419, 0x3001]), ("bld.b #1,@(1,r4)".into(), 4));
    assert_eq!(text(&[0x3419, 0x4001]), ("band.b #1,@(1,r4)".into(), 4));
    assert_eq!(text(&[0x3419, 0x5001]), ("bor.b #1,@(1,r4)".into(), 4));
    assert_eq!(text(&[0x3419, 0x6001]), ("bxor.b #1,@(1,r4)".into(), 4));
    assert_eq!(text(&[0x3419, 0xb001]), ("bldnot.b #1,@(1,r4)".into(), 4));
    assert_eq!(text(&[0x3419, 0xc001]), ("bandnot.b #1,@(1,r4)".into(), 4));
    assert_eq!(text(&[0x3419, 0xd001]), ("bornot.b #1,@(1,r4)".into(), 4));
}

#[test]
fn the_16_bit_instructions_decode() {
    for (op, t) in [
        (0x8636, "bclr #6,r3"),       // 10000110nnnn0iii
        (0x863e, "bset #6,r3"),       // 10000110nnnn1iii
        (0x8732, "bst #2,r3"),        // 10000111nnnn0iii
        (0x873a, "bld #2,r3"),        // 10000111nnnn1iii
        (0x4591, "clips.b r5"),       // 0100nnnn10010001
        (0x4595, "clips.w r5"),       // 0100nnnn10010101
        (0x4581, "clipu.b r5"),       // 0100nnnn10000001
        (0x4585, "clipu.w r5"),       // 0100nnnn10000101
        (0x4594, "divs r0,r5"),       // 0100nnnn10010100
        (0x4584, "divu r0,r5"),       // 0100nnnn10000100
        (0x4580, "mulr r0,r5"),       // 0100nnnn10000000
        (0x458b, "mov.b r0,@r5+"),    // 0100nnnn10001011
        (0x459b, "mov.w r0,@r5+"),    // 0100nnnn10011011
        (0x45ab, "mov.l r0,@r5+"),    // 0100nnnn10101011
        (0x45cb, "mov.b @-r5,r0"),    // 0100mmmm11001011
        (0x45db, "mov.w @-r5,r0"),    // 0100mmmm11011011
        (0x45eb, "mov.l @-r5,r0"),    // 0100mmmm11101011
        (0x45f0, "movmu.l r5,@-r15"), // 0100mmmm11110000
        (0x45f1, "movml.l r5,@-r15"), // 0100mmmm11110001
        (0x45f4, "movmu.l @r15+,r5"), // 0100mmmm11110100
        (0x45f5, "movml.l @r15+,r5"), // 0100mmmm11110101
        (0x45e5, "ldbank @r5,r0"),    // 0100mmmm11100101
        (0x45e1, "stbank r0,@r5"),    // 0100nnnn11100001
        (0x454b, "jsr/n @r5"),        // 0100mmmm01001011
        (0x8310, "jsr/n @@(64,tbr)"), // 10000011dddddddd, disp × 4
        (0x454a, "ldc r5,tbr"),       // 0100mmmm01001010
        (0x054a, "stc tbr,r5"),       // 0000nnnn01001010
        (0x0539, "movrt r5"),         // 0000nnnn00111001
        (0x0068, "nott"),             // 0000000001101000
        (0x005b, "resbank"),          // 0000000001011011
        (0x006b, "rts/n"),            // 0000000001101011
        (0x057b, "rtv/n r5"),         // 0000mmmm01111011
        (0x456c, "shad r6,r5"),       // 0100nnnnmmmm1100
        (0x456d, "shld r6,r5"),       // 0100nnnnmmmm1101
        (0xf3fd, "fschg"),            // 1111001111111101
        (0xf2bd, "fcnvds dr2,fpul"),  // 1111nnn010111101
        (0xf2ad, "fcnvsd fpul,dr2"),  // 1111nnn010101101
    ] {
        assert_eq!(text(&[op, 0x0009]), (t.to_string(), 2), "{op:#06x}");
    }
}

#[test]
fn the_sh2e_decoder_is_unchanged_by_them() {
    // Each SH-2A-only encoding is still not an SH-2E instruction.
    for op in [0x0370u16, 0x3121, 0x3459, 0x8636, 0x4591, 0x454b, 0x006b, 0x005b, 0x456c, 0x8310] {
        let img = image(&[(0x1000, &[op, 0x1234])], &[]);
        let i = sh::decode(&img, 0x1000).unwrap();
        assert!(i.text.starts_with(".word"), "{op:#06x}: {}", i.text);
        assert_eq!(i.size, 2);
        let mut m = Machine::new(&img);
        m.call(0x1000);
        assert_eq!(m.run(10), Stop::Illegal { at: 0x1000, op }, "{op:#06x}");
    }
    // Shared instructions decode the same on both.
    let img = image(&[(0x1000, &[0xd10b, 0x6212, 0x470b, 0x000b])], &[]);
    for a in [0x1000u64, 0x1002, 0x1004, 0x1006] {
        let (x, y) = (sh::decode(&img, a).unwrap(), sh::decode_as(&img, a, Cpu::Sh2a).unwrap());
        assert_eq!((x.text, x.size, x.delayed), (y.text, y.size, y.delayed));
    }
}

#[test]
fn disassembly_steps_over_32_bit_instructions() {
    let img = image(&[(0x1000, &[0x0370, 0x1234, 0x3121, 0x6004, 0x006b, 0x0009])], &[]);
    let at: Vec<(u64, u8)> = sh::disassemble_as(&img, 0x1000, 4, Cpu::Sh2a).iter().map(|i| (i.addr, i.size)).collect();
    assert_eq!(at, [(0x1000, 4), (0x1004, 4), (0x1008, 2), (0x100a, 2)]);
    let i = sh::decode_as(&img, 0x1000, Cpu::Sh2a).unwrap();
    assert_eq!(i.effect, Effect::Const { reg: 3, value: 463412, pool: None });
    assert!(matches!(sh::decode_as(&img, 0x1008, Cpu::Sh2a).unwrap().effect, Effect::End { delayed: false, .. }));
    assert_eq!(Cpu::of_chip("SH7254R"), Some(Cpu::Sh2a));
    assert_eq!(Cpu::of_chip("sh7058"), Some(Cpu::Sh2e));
}

fn sh2a(img: &Image) -> Machine {
    let mut m = Machine::new(img);
    m.cpu = Cpu::Sh2a;
    m
}

/// Run the code at 0x1000 to its `rts/n`.
fn run(code: &[u16], set: impl FnOnce(&mut Machine)) -> Machine {
    let img = image(&[(0x1000, code)], &[]);
    let mut m = sh2a(&img);
    set(&mut m);
    m.call(0x1000);
    assert_eq!(m.run(1000), Stop::Returned);
    m
}

#[test]
fn immediates_and_12_bit_displacements_run() {
    // movi20 #0x71234,r3; movi20 #-2,r4; movi20s #0x10002 << 8,r5; movi20 #0x78000,r1;
    // mov.l r3,@(64,r1); mov.l @(64,r1),r2; rts/n
    let m = run(&[0x0370, 0x1234, 0x04f0, 0xfffe, 0x0511, 0x0002, 0x0170, 0x8000, 0x3131, 0x2010, 0x3211, 0x6010, 0x006b], |_| {});
    assert_eq!((m.r[3], m.r[4], m.r[5]), (0x71234, 0xffff_fffe, 0x0100_0200));
    assert_eq!(m.peek(0x78040, 4), Some(0x71234));
    assert_eq!(m.r[2], 0x71234);
}

#[test]
fn loads_extend_by_their_kind() {
    let m = run(
        &[
            0x0170, 0x8000, // movi20 #0x78000,r1
            0xe2f0, // mov #-16,r2
            0x3121, 0x0003, // mov.b r2,@(3,r1)
            0x3311, 0x4003, // mov.b @(3,r1),r3 (sign-extended)
            0x3411, 0x8003, // movu.b @(3,r1),r4 (zero-extended)
            0x3121, 0x1002, // mov.w r2,@(4,r1)
            0x3511, 0x9002, // movu.w @(4,r1),r5
            0x006b,
        ],
        |_| {},
    );
    assert_eq!((m.r[3], m.r[4], m.r[5]), (0xffff_fff0, 0xf0, 0xfff0));
}

#[test]
fn bit_operations_run_on_registers_and_memory() {
    let m = run(
        &[
            0x863e, // bset #6,r3
            0x8630, // bclr #0,r3
            0x873e, // bld #6,r3 → T = 1
            0x8742, // bst #2,r4 → r4 bit 2 = T
            0x0170, 0x8000, // movi20 #0x78000,r1
            0x3159, 0x1000, // bset.b #5,@(0,r1)
            0x3139, 0x0000, // bclr.b #3,@(0,r1)
            0x3159, 0x3000, // bld.b #5,@(0,r1) → T = 1
            0x3119, 0x4000, // band.b #1,@(0,r1) → T = 1 & 0 = 0
            0x0539, // movrt r5 → !T = 1
            0x3119, 0xd000, // bornot.b #1,@(0,r1) → T = 0 | !0 = 1
            0x3179, 0x2000, // bst.b #7,@(0,r1) → bit 7 = 1
            0x0068, // nott → T = 0
            0x006b,
        ],
        |m| {
            m.r[3] = 0x0f;
            m.set_memory(0x78000, &[0x08]);
        },
    );
    assert_eq!(m.r[3], 0x4e);
    assert_eq!(m.r[4], 0x04);
    assert_eq!(m.r[5], 1);
    assert_eq!(m.peek(0x78000, 1), Some(0xa0));
    assert_eq!(m.sr & 1, 0);
}

#[test]
fn arithmetic_saturates_divides_and_shifts() {
    let m = run(
        &[
            0x4180, // mulr r0,r1
            0x4284, // divu r0,r2
            0x4394, // divs r0,r3
            0x4491, // clips.b r4
            0x4585, // clipu.w r5
            0x4a8c, // shad r8,r10
            0x4b9d, // shld r9,r11
            0x4c8d, // shld r8,r12
            0x006b,
        ],
        |m| {
            m.r[0] = 7;
            m.r[1] = 6;
            m.r[2] = 100;
            m.r[3] = (-100i32) as u32;
            m.r[4] = 300;
            m.r[5] = 0x1_2345;
            m.r[8] = (-4i32) as u32;
            m.r[9] = 3;
            m.r[10] = 0x8000_0000;
            m.r[11] = 1;
            m.r[12] = 0x8000_0000;
        },
    );
    assert_eq!((m.r[1], m.r[2], m.r[3] as i32), (42, 14, -14));
    assert_eq!((m.r[4], m.r[5]), (127, 0xffff));
    assert_ne!(m.sr & 0x2000, 0, "CS set by a saturation");
    assert_eq!((m.r[10], m.r[11], m.r[12]), (0xf800_0000, 8, 0x0800_0000));
}

#[test]
fn no_delay_slot_calls_and_returns() {
    // 0x1000: sts.l pr,@-r15; movi20 #0x2000,r2; jsr/n @r2; add #1,r1; jsr/n @@(0,tbr);
    // lds.l @r15+,pr; rts/n
    // 0x2000: add #10,r1; rtv/n r1   0x2100: mov #5,r6; rts/n   TBR table at 0x3000 → 0x2100.
    let img = image(
        &[(0x1000, &[0x4f22, 0x0200, 0x2000, 0x424b, 0x7101, 0x8300, 0x4f26, 0x006b]), (0x2000, &[0x710a, 0x017b]), (0x2100, &[0xe605, 0x006b])],
        &[(0x3000, 0x2100)],
    );
    let mut m = sh2a(&img);
    m.tbr = 0x3000;
    m.trace_limit = 100;
    m.call(0x1000);
    assert_eq!(m.run(100), Stop::Returned);
    assert_eq!((m.r[1], m.r[0], m.r[6]), (11, 10, 5), "the instruction after jsr/n ran after the call");
    let calls: Vec<(u32, u32)> = m.calls.iter().map(|c| (c.at, c.target)).collect();
    assert_eq!(calls, [(0x1006, 0x2000), (0x100a, 0x2100)]);
    // In a delay slot they are illegal.
    let img = image(&[(0x1000, &[0x000b, 0x006b])], &[]);
    let mut m = sh2a(&img);
    m.call(0x1000);
    assert_eq!(m.run(10), Stop::SlotIllegal { at: 0x1002, op: 0x006b });
}

#[test]
fn multiple_register_moves_round_trip() {
    let m = run(
        &[
            0x43f1, // movml.l r3,@-r15: r3..r0
            0x4cf0, // movmu.l r12,@-r15: pr, r14..r12
            0xe000, 0xe100, 0xe200, 0xe300, 0xec00, 0xed00, 0xee00, // clear them
            0x4cf4, // movmu.l @r15+,r12
            0x43f5, // movml.l @r15+,r3
            0x006b,
        ],
        |m| {
            for (k, r) in m.r.iter_mut().enumerate().take(15) {
                *r = 0x100 + k as u32;
            }
            m.r[15] = 0x7_9000;
        },
    );
    for k in [0usize, 1, 2, 3, 12, 13, 14] {
        assert_eq!(m.r[k], 0x100 + k as u32, "r{k}");
    }
    assert_eq!(m.r[15], 0x7_9000);
    // movml.l r3 put r0 lowest: the first push block is r3, r2, r1, r0 from the top down.
    assert_eq!(m.peek(0x7_9000 - 16, 4), Some(0x100));
}

#[test]
fn post_increment_stores_and_pre_decrement_loads_through_r0() {
    let m = run(
        &[
            0x0170, 0x8000, // movi20 #0x78000,r1
            0x41ab, // mov.l r0,@r1+
            0x419b, // mov.w r0,@r1+
            0xe000, // mov #0,r0
            0x41db, // mov.w @-r1,r0
            0x006b,
        ],
        |m| m.r[0] = 0x1234_8765,
    );
    assert_eq!(m.peek(0x78000, 4), Some(0x1234_8765));
    assert_eq!(m.peek(0x78004, 2), Some(0x8765));
    assert_eq!((m.r[0], m.r[1]), (0xffff_8765, 0x78004));
}

/// An interrupt source that requests once.
struct Once(bool);

impl patina_re::sh::emu::Device for Once {
    fn holds(&self, _addr: u32) -> bool {
        false
    }
    fn read(&mut self, _a: u32, _s: u8, _c: u64) -> u32 {
        0
    }
    fn write(&mut self, _a: u32, _s: u8, _v: u32, _c: u64) {}
    fn interrupt(&mut self, _cycle: u64) -> Option<Irq> {
        (!std::mem::replace(&mut self.0, true)).then_some(Irq { vector: 100, level: 5 })
    }
}

#[test]
fn an_interrupt_saves_to_a_register_bank_and_resbank_restores() {
    // Main: sleep-free loop at 0x1000. Handler at 0x2000 clobbers r1–r3, reads its bank copy
    // of r2 through ldbank, then resbank; rte.
    let img = image(
        &[
            (0x1000, &[0xaffe, 0x0009]), // bra 0x1000; nop
            (0x2000, &[0xe1ff, 0xe2ff, 0xe3ff, 0xe408, 0x44e5, 0x2602, 0x005b, 0x002b, 0x0009]),
        ],
        &[(0, 0x1000), (4, 0x7_9000), (400, 0x2000)],
    );
    // mov #-1,r1; mov #-1,r2; mov #-1,r3; mov #8,r4 (bank 0, entry 2); ldbank @r4,r0;
    // mov.l r0,@r6; resbank; rte; nop
    let mut m = sh2a(&img);
    m.reset();
    m.sr = 0;
    m.banks.levels = 1 << 5;
    m.r[1] = 11;
    m.r[2] = 22;
    m.r[3] = 33;
    m.r[6] = 0x7_8000;
    m.add_device(Box::new(Once(false)));
    for _ in 0..12 {
        m.step().unwrap();
    }
    assert_eq!(m.taken.get(&100), Some(&1));
    assert_eq!(m.banks.used, 0, "resbank released the bank");
    assert_eq!((m.r[1], m.r[2], m.r[3]), (11, 22, 33), "registers back after the handler");
    assert_eq!(m.peek(0x7_8000, 4), Some(22), "ldbank read r2 from bank 0");
    assert_eq!(m.r[15], 0x7_9000, "only SR / PC went to the stack, and came back");
    assert_eq!(m.banks.saved[0][19], 400, "the vector's table offset");
}

#[test]
fn double_precision_is_decoded_but_not_run() {
    let img = image(&[(0x1000, &[0xf3fd, 0xf00c, 0x006b])], &[]);
    let mut m = sh2a(&img);
    m.call(0x1000);
    // fschg runs (SZ set), then fmov in pair mode is not modelled.
    assert_eq!(m.run(10), Stop::Illegal { at: 0x1002, op: 0xf00c });
}
