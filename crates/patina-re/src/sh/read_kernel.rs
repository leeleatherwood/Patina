//! A flash-read kernel for the Renesas SH705x (SH7058 / SH7058S / SH7059), for reading a
//! controller's ROM through a path that does not erase it.
//!
//! # Why a kernel
//!
//! On the SH705x the user flash is memory-mapped from address 0 and the CPU can *read* it with
//! ordinary loads at any time — only erase and program need the flash controller (at
//! `0xFFFFE800`, driven by a RAM-resident routine, as the Subaru 5EAT TCU firmware does). So a
//! "read kernel" is small: a routine that runs from on-chip RAM, walks the flash with
//! post-increment loads, and streams each longword out of a channel (SCI or CAN), carrying a
//! running sum for an integrity check.
//!
//! The point is the *delivery*, not the read. A controller may refuse the diagnostic
//! memory-read service (the QX56's RE7R01B TCM refuses UDS service 23) yet still accept a
//! reprogramming download (security access, then request-download / transfer-data) that lands a
//! routine in RAM and runs it. A kernel delivered that way reads flash without the destructive
//! erase that entering the chip's own boot mode forces. The same kernel serves every SH705x
//! controller — the VK56 ECM (SH7059, already read), the 5EAT TCU (SH7058S), the RE7R01B TCM
//! (SH705x) — because the read is a property of the core, not of the vendor.
//!
//! This module is the kernel itself and is validated in the emulator against a real image; it
//! does not deliver anything to a vehicle. Delivery (the vendor's reprogramming steps, security
//! access, the backup and the integrity check) is a flash method's job and the operator's.
//!
//! # The code
//!
//! SH-2, 16-bit big-endian. Call it with the source (flash) address in `r4`, the output sink in
//! `r5` and the longword count in `r6`; on return `r2` holds the 32-bit sum of every longword
//! read. In the emulator the sink is a RAM buffer and the pointer walks it; on a controller `r5`
//! is a transmit data register and the two store/advance instructions become "poll the
//! transmit-ready flag, then write the byte" — the read loop above is unchanged.
//!
//! ```text
//!   offset  bytes   instruction        meaning
//!   0x00    E2 00   mov   #0, r2       ; sum = 0
//!   0x02    60 46   mov.l @r4+, r0     ; loop: r0 = *src++   (read flash)
//!   0x04    25 02   mov.l r0, @r5      ;       *sink = r0    (stream out)
//!   0x06    75 04   add   #4, r5       ;       sink += 4
//!   0x08    32 0C   add   r0, r2       ;       sum += r0
//!   0x0A    46 10   dt    r6           ;       r6--, T = (r6 == 0)
//!   0x0C    8B F9   bf    loop         ;       repeat while r6 != 0  (disp -7)
//!   0x0E    00 0B   rts                ; return
//!   0x10    00 09   nop                ; (delay slot)
//! ```

/// The kernel's machine code (SH-2, big-endian). Load it in on-chip RAM, set `r4`/`r5`/`r6` and
/// call it; see the module docs for the register convention.
pub const READ_KERNEL: [u8; 18] = [
    0xE2, 0x00, // mov   #0, r2
    0x60, 0x46, // mov.l @r4+, r0
    0x25, 0x02, // mov.l r0, @r5
    0x75, 0x04, // add   #4, r5
    0x32, 0x0C, // add   r0, r2
    0x46, 0x10, // dt    r6
    0x8B, 0xF9, // bf    loop
    0x00, 0x0B, // rts
    0x00, 0x09, // nop
];
