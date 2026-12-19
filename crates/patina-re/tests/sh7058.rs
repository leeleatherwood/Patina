//! The SH7058 chip model's interrupt control, DMA and watchdog interval timer, by their
//! registers (SH7058S / SH7059 hardware manual REJ09B0177 §7.3.2, §10.2, §13), and a device's
//! transfer carried out by the machine.

use patina_re::Image;
use patina_re::sh::emu::{Device, Machine, Stop, Transfer};
use patina_re::sh::sh7058::chip::{Sh7058, dmac, wdt};

const ICR: u32 = 0xffff_ed18;

#[test]
fn icr_bit_15_reads_the_nmi_pin() {
    let mut c = Sh7058::new();
    c.write(ICR, 2, 0x0000, 0);
    assert_eq!(c.read(ICR, 2, 0), 0x8000, "the pin is high on a board that does not pull it low");
    assert_eq!(c.read(ICR, 1, 0), 0x80);
    c.write(ICR, 2, 0x8100, 0);
    assert_eq!(c.read(ICR, 2, 0), 0x8100, "NMIE is stored");
    c.nmi_high = false;
    assert_eq!(c.read(ICR, 2, 0), 0x0100, "NMIL is the pin's, not what was written");
}

/// The 5EAT TCU's RAM clear (0x81B4): channel 0, auto-request, a fixed source holding zero, an
/// incrementing destination, 0x7FF longwords in burst mode.
#[test]
fn an_auto_requested_channel_transfers_its_whole_count_and_sets_te() {
    let mut c = Sh7058::new();
    let ch = dmac::CHANNELS[0];
    c.write(ch, 4, 0xffff_6000, 0);
    c.write(ch + 4, 4, 0xffff_6004, 0);
    c.write(ch + 8, 4, 0x7ff, 0);
    c.write(ch + 0xc, 4, 0x001f_0129, 0);
    assert_eq!(c.take_transfer(), None, "nothing moves while DMAOR's DME is clear");
    c.write(dmac::DMAOR, 2, 1, 0);
    let t = c.take_transfer().expect("DME set: the enabled channel starts");
    assert_eq!(t, Transfer { src: 0xffff_6000, dst: 0xffff_6004, size: 4, count: 0x7ff, src_step: 0, dst_step: 4 });
    assert_eq!(c.take_transfer(), None);
    assert_eq!(c.read(ch + 0xc, 4, 0) & 3, 3, "TE set, DE still set");
    assert_eq!(c.read(ch + 8, 4, 0), 0, "the count is used up");
    assert_eq!(c.read(ch + 4, 4, 0), 0xffff_6004 + 4 * 0x7ff, "DAR moved on");
    assert_eq!(c.read(ch, 4, 0), 0xffff_6000, "a fixed source stays");
    c.write(ch + 0xc, 4, 0x001f_012b, 0);
    assert_eq!(c.take_transfer(), None, "writing TE 1 leaves it set: no second transfer");
    c.write(ch + 0xc, 4, 0x001f_0128, 0);
    assert_eq!(c.read(ch + 0xc, 4, 0), 0x001f_0128, "TE cleared by writing 0");
}

#[test]
fn a_channel_waiting_on_another_request_source_does_not_start() {
    let mut c = Sh7058::new();
    c.write(dmac::DMAOR, 2, 1, 0);
    c.write(dmac::CHANNELS[1] + 8, 4, 4, 0);
    // RS = 0x0B: on-chip A/D0, which this model does not raise.
    c.write(dmac::CHANNELS[1] + 0xc, 4, 0x000b_1021, 0);
    assert_eq!(c.take_transfer(), None);
}

/// Interval timer mode (WT/IT 0, TME 1, CKS 0: four CPU cycles a count in this model): OVF at
/// each wrap from 0xFF, cleared by writing it 0; never in watchdog mode.
#[test]
fn the_watchdog_as_an_interval_timer_sets_ovf_at_each_overflow() {
    let mut c = Sh7058::new();
    c.write(wdt::WTCSR, 2, 0xa538, 0);
    assert_eq!(c.read(wdt::WTCSR, 1, 1000) & 0x80, 0);
    assert_eq!(c.read(wdt::WTCSR, 1, 1100) & 0x80, 0x80, "256 counts of 4 cycles: overflowed at 1024");
    c.write(wdt::WTCSR, 2, 0xa5b8, 1100);
    assert_eq!(c.read(wdt::WTCSR, 1, 1200) & 0x80, 0x80, "writing OVF 1 leaves it");
    c.write(wdt::WTCSR, 2, 0xa538, 1200);
    assert_eq!(c.read(wdt::WTCSR, 1, 1300) & 0x80, 0, "writing OVF 0 clears it");
    assert_eq!(c.read(wdt::WTCSR, 1, 2100) & 0x80, 0x80, "the next wrap, at 2048");

    let mut c = Sh7058::new();
    c.write(wdt::WTCSR, 2, 0xa578, 0);
    assert_eq!(c.read(wdt::WTCSR, 1, 5000) & 0x80, 0, "watchdog mode: OVF is never set");
}

/// A device that starts no transfer (the trait's default).
struct Copier;

impl Device for Copier {
    fn holds(&self, addr: u32) -> bool {
        addr == 0xffff_e000
    }
    fn read(&mut self, _a: u32, _s: u8, _c: u64) -> u32 {
        0
    }
    fn write(&mut self, _a: u32, _s: u8, _v: u32, _c: u64) {}
}

/// A device that starts one transfer on its first write.
struct StartsOnce(Option<Transfer>);

impl Device for StartsOnce {
    fn holds(&self, addr: u32) -> bool {
        addr == 0xffff_e000
    }
    fn read(&mut self, _a: u32, _s: u8, _c: u64) -> u32 {
        0
    }
    fn write(&mut self, _a: u32, _s: u8, _v: u32, _c: u64) {}
    fn take_transfer(&mut self) -> Option<Transfer> {
        self.0.take()
    }
}

#[test]
fn the_machine_carries_out_a_transfer_a_write_starts() {
    // mov.l @(0x100C),r1 ; mov.l r0,@r1 ; rts ; nop — 0x100C holds 0xFFFFE000.
    let mut b = vec![0u8; 0x2000];
    for (i, op) in [0xd102u16, 0x2102, 0x000b, 0x0009, 0x0009, 0x0009].iter().enumerate() {
        b[0x1000 + 2 * i..0x1002 + 2 * i].copy_from_slice(&op.to_be_bytes());
    }
    b[0x100c..0x1010].copy_from_slice(&0xffff_e000u32.to_be_bytes());
    let img = Image::new(b);

    let mut m = Machine::new(&img);
    m.set_memory(0xffff_6000, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);
    let t = Transfer { src: 0xffff_6000, dst: 0xffff_7008, size: 4, count: 3, src_step: 4, dst_step: -4 };
    m.add_device(Box::new(StartsOnce(Some(t))));
    m.call(0x1000);
    assert_eq!(m.run(100), Stop::Returned);
    assert_eq!(m.peek(0xffff_7008, 4), Some(0x0102_0304));
    assert_eq!(m.peek(0xffff_7004, 4), Some(0x0506_0708), "the destination counts down");
    assert_eq!(m.peek(0xffff_7000, 4), Some(0x090a_0b0c));

    // A device that starts none leaves memory alone.
    let mut m = Machine::new(&img);
    m.add_device(Box::new(Copier));
    m.call(0x1000);
    assert_eq!(m.run(100), Stop::Returned);
    assert_eq!(m.peek(0xffff_7000, 4), None);
}
