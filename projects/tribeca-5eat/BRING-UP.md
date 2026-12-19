# Bringing up the Tribeca's 5EAT controller in Patina

The record of running the 2014 Tribeca's transmission controller (Subaru 5EAT, Denso, SH7058S,
calibration `08FB2WA0`) in Patina's emulator, following the
[bring-up guide](../../site/src/howto/bring-up.md). Grades: [O] observed (by running the image:
"emulated"), [M] from the SH7058S / SH7059 hardware manual (Renesas REJ09B0177), [I] inferred,
[W] from the community's repository (README.md) and not yet checked here.

The image is unchanged. What the emulator lacked went into Patina's SH7058 chip model, as
hardware any firmware may use, each with the manual section behind it.

## The chain

| Link | Evidence | Status |
|---|---|---|
| 1. The image is whole | it matches its repository's SHA-256 manifest | done [O] |
| 2. Identify it | `inspect_image`, `disassemble`; the definition matches `08FB2WA0` at 0x2000 | done [O] |
| 3. Boot it to its main loop | `check_board`; the test `the_5eat_tcu_boots` | done [O, emulated] |
| 4. It talks on its bus | | not yet: it sends nothing |
| 5. Its board: range switch, shaft speeds, solenoids, temperatures | | not started |
| 6. Beside an engine controller, in a vehicle | | not started |

## Step log

### 1–2. The image (2026-12-19)

The nine Denso images of the community's repository match its manifest, are 1 MB, and start at
0xBF8 with the stack at 0xFFFFBFA0 [O]. `inspect_image` reads them as SH-2 [O]. The 2010
Legacy GT and 2014 Tribeca images have the same boot vector table [O]. The Tribeca's became
this project's, at the user's choice, as the newest.

### 3. Boot (2026-12-19)

`check_board` on a bare SH7058, then the test, one wait at a time. Each was a piece of the chip
Patina had not modelled:

| Where it waited | What for | Added to the SH7058 model |
|---|---|---|
| 0xC2E | ICR bit 15, the NMI pin's level, to read 1 | ICR's NMIL reads the pin, high unless a board pulls it low [M §7.3.2; the level I] |
| 0x81D8 | DMA channel 0's transfer end (CHCR0 bit 1) after an auto-requested RAM clear | the DMA controller: an auto-requested channel moves its whole count at once, carried out by the emulator on its bus, and sets TE [M §10.2] |
| 0x7F8–0x832 | seven overflows of the watchdog run as an interval timer (WTCSR bit 7), while listening for a CAN frame | the watchdog's interval timer mode: OVF at each wrap, cleared by writing 0 [M §13.2.2, §13.3.2] |

Three more waits the community's notes list (0xFFFFF818 / F838 / F858 bit 7) needed nothing:
they are the A/D units' conversion-end flags [M], which Patina's model already sets. The
repository had read them as serial channels [W, corrected in KNOWLEDGE.md §3b].

After that the application runs [O, emulated]: its ROM checksum, a second vector table, the
compare-match timer's 1 ms tick (1,853 in two seconds) and a main loop that writes its
peripheral configuration again on every pass. The NMI level is read once, at reset: no restart.

What it does not do yet: it never requests a CAN transmission in two seconds. Nothing on its
board answers it yet (no range switch, no engine messages, no ignition input), and which of
them it waits for is the next step.

## Next

- Find what holds its transmissions back: `check_board` for longer, its CAN transmit routine
  and the flags in front of it, the repository's receive table (0x8600E [W]) for what it
  expects from the engine controller.
- A board in its definition: the analog inputs (ATF temperature, battery), the range switch,
  the shaft-speed inputs, the solenoid drives.
