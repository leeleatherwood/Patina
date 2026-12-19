//! The interpreter, on invented code.

use patina_re::Image;
use patina_re::sh::emu::{Machine, Stop};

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

#[test]
fn the_division_step_divides() {
    // div0u; 32 × (rotcl r2; div1 r0,r1); rotcl r2: r1:r2 / r0 → quotient in r2.
    let mut ops = vec![0x0019u16];
    for _ in 0..32 {
        ops.extend([0x4224, 0x3104]);
    }
    ops.extend([0x4224, 0x000b, 0x0009]);
    let img = image(&[(0x1000, &ops)], &[]);
    for (a, d) in [(100u32, 7u32), (0xffff_fffe, 3), (12345, 12345), (5, 9), (0x8000_0001, 0x10)] {
        let mut m = Machine::new(&img);
        m.r[0] = d;
        m.r[2] = a;
        m.call(0x1000);
        assert_eq!(m.run(1000), Stop::Returned);
        assert_eq!(m.r[2], a / d, "{a} / {d}");
    }
}

/// Reads an input, loops, calls a routine, uses floating point, stores two results.
fn routine() -> Image {
    let code: &[u16] = &[
        0x4f22, // sts.l pr,@-r15
        0xd10b, // mov.l @(0x2030),r1  ; 0xffff8000
        0x6212, // mov.l @r1,r2
        0xe303, // mov #3,r3
        0xe400, // mov #0,r4
        0x342c, // loop: add r2,r4
        0x4310, // dt r3
        0x8bfc, // bf loop
        0xd708, // mov.l @(0x2034),r7  ; 0x3000
        0x470b, // jsr @r7
        0x6543, //  mov r4,r5 (delay slot)
        0x340c, // add r0,r4
        0x445a, // lds r4,fpul
        0xf02d, // float fpul,fr0
        0xf002, // fmul fr0,fr0
        0xf03d, // ftrc fr0,fpul
        0x065a, // sts fpul,r6
        0xd105, // mov.l @(0x2038),r1  ; 0xffff8100
        0x2142, // mov.l r4,@r1
        0x1161, // mov.l r6,@(4,r1)
        0x4f26, // lds.l @r15+,pr
        0x000b, // rts
        0x0009, //  nop
    ];
    image(&[(0x2000, code)], &[(0x2030, 0xffff_8000), (0x2034, 0x3000), (0x2038, 0xffff_8100)])
}

#[test]
fn a_routine_runs_with_its_inputs_and_a_stubbed_call() {
    let img = routine();
    let mut m = Machine::new(&img);
    m.set_memory(0xffff_8000, &5u32.to_be_bytes());
    m.stubs.insert(0x3000, 7);
    m.trace_limit = 100;
    m.call(0x2000);
    assert_eq!(m.run(1000), Stop::Returned);
    // 5 × 3 = 15 (r5 got it in the call's delay slot), + 7 from the stub = 22, squared 484.
    assert_eq!((m.r[4], m.r[5], m.r[6]), (22, 15, 484));
    let w: Vec<(u32, (u8, u32))> = m.written().into_iter().collect();
    assert_eq!(w, [(0xffff_8100, (4, 22)), (0xffff_8104, (4, 484))], "the saved PR is stack, not a result");
    assert!(m.inputs.is_empty(), "{:?}", m.inputs);
    assert_eq!(m.calls.len(), 1);
    assert!(m.calls[0].stubbed && m.calls[0].at == 0x2012 && m.calls[0].target == 0x3000);
    assert_eq!(m.trace[0].text, "sts.l pr,@-r15");
    assert!(m.trace.iter().any(|s| s.changed.contains("fr0=484")), "{:?}", m.trace);
}

#[test]
fn unset_memory_is_listed_as_an_input_and_an_unstubbed_call_runs() {
    let img = routine();
    let mut m = Machine::new(&img);
    m.call(0x2000);
    // The called address holds no code (0x0000 is no instruction).
    assert_eq!(m.run(1000), Stop::Illegal { at: 0x3000, op: 0 });
    assert_eq!(m.inputs.len(), 1);
    assert_eq!((m.inputs[0].addr, m.inputs[0].pc, m.inputs[0].size), (0xffff_8000, 0x2004, 4));
}

#[test]
fn floating_point_rounds_toward_zero_as_the_sh2e_does() {
    let code: &[u16] = &[
        0xf19d, // fldi1 fr1
        0xe003, // mov #3,r0
        0x405a, // lds r0,fpul
        0xf22d, // float fpul,fr2
        0xf123, // fdiv fr2,fr1
        0x000b, 0x0009,
    ];
    let img = image(&[(0x1000, code)], &[]);
    let mut m = Machine::new(&img);
    m.call(0x1000);
    assert_eq!(m.run(100), Stop::Returned);
    assert_eq!(m.fr[1], 0x3eaa_aaaa, "1/3 truncated, not rounded to 0x3eaaaaab");
}

#[test]
fn saving_the_stack_pointer_on_the_stack_stores_its_value_before_the_push() {
    // mov.l r15,@-r15; mov.l @r15+,r15; rts; nop: the stack pointer comes back unchanged.
    let mut img = vec![0u8; 0x4000];
    img[0x1000..0x1008].copy_from_slice(&[0x2f, 0xf6, 0x6f, 0xf6, 0x00, 0x0b, 0x00, 0x09]);
    let img = Image::new(img);
    let mut m = Machine::new(&img);
    let sp = m.r[15];
    m.call(0x1000);
    assert_eq!(m.run(100), Stop::Returned);
    assert_eq!(m.r[15], sp);
}

#[test]
fn a_pinned_ram_byte_keeps_its_held_bits_through_every_write() {
    // Holding the immobilizer's 0xFFFF47D4 bit 7 clear: the firmware writes 0x8A (bit 7 set)
    // each loop, but a read always sees it cleared, with the other bits left alone.
    let img = Image::new(vec![0u8; 0x4000]);
    let mut m = Machine::new(&img);
    m.pin_byte(0xffff_47d4, 0x80, 0);
    m.set_memory(0xffff_47d4, &[0x8a]);
    assert_eq!(m.peek(0xffff_47d4, 1), Some(0x0a));
    // A later write of a different value keeps bit 7 clear and the rest as written.
    m.set_memory(0xffff_47d4, &[0xff]);
    assert_eq!(m.peek(0xffff_47d4, 1), Some(0x7f));
    // The pin touches only its byte.
    m.set_memory(0xffff_47d5, &[0x8a]);
    assert_eq!(m.peek(0xffff_47d5, 1), Some(0x8a));
}

#[test]
fn stores_marked_as_a_ram_test_pass_the_holds() {
    // A RAM self-test writes a word and reads it back: held, the byte would fail it. The
    // store at 0x1000 passes the hold, the one at 0x1004 does not.
    //   mov.l r2,@r1; mov.l @r1,r3; mov.l r2,@r1; mov.l @r1,r4; rts; nop
    let img = image(&[(0x1000, &[0x2122, 0x6312, 0x2122, 0x6412, 0x000b, 0x0009])], &[]);
    let mut m = Machine::new(&img);
    m.pin_byte(0xffff_47d4, 0x80, 0);
    m.unpinned_at(0x1000);
    m.r[1] = 0xffff_47d4;
    m.r[2] = 0xffff_ffff;
    m.r[15] = 0xffff_7f00;
    m.call(0x1000);
    assert_eq!(m.run(100), Stop::Returned);
    assert_eq!((m.r[3], m.r[4]), (0xffff_ffff, 0x7fff_ffff));
}
