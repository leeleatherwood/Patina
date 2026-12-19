# Subaru 5EAT TCU (Denso)

The transmission controller of Subaru's 5EAT, in its later Denso form (2008–2014: Tribeca,
Legacy and Outback 3.6R, JDM STI A-Line and others), on an SH7058S. It is the first separate
transmission controller Patina runs in its emulator.

Why a Subaru on a Nissan-centred project: the 5EAT (TG5C) is Jatco's design on the RE5R05A,
made all-wheel drive [W]. That is the gearbox family of the 2011 Armada's 5-speed and, a
generation on, the QX56's RE7R01B. Its controller's software is Subaru's (Denso), so no code
or message layout carries over. What does: how a Jatco unit is controlled, the kinds of tables
its controller needs, and Patina's machinery for running a transmission controller.

**In Patina:** the controller `subaru-tcu-5eat-denso`, which identifies the 2014 Tribeca's
software 08FB2WA0. The project `projects/tribeca-5eat/` runs it; its images are not in the
repository.

**Full notes:** `notes/KNOWLEDGE.md` §3b in the repository.

## Images

The community's reads are collected in
[TomFLV/5eat-tcu-reverse-engineering](https://github.com/TomFLV/5eat-tcu-reverse-engineering),
with RomRaider definitions for shift schedules, line pressure and trouble codes, and the
author's notes [W]. Of its 25 images, 9 are the Denso unit.

| | |
|---|---|
| Size | 1 MB, SH-2 code [O] |
| Reset | PC 0xBF8, stack 0xFFFFBFA0, the top of the SH7058's 48 KB RAM [O] |
| Calibration ID | 8 characters at 0x2000, e.g. `08FB2WA0` (2014 Tribeca, USDM) [O] |
| Builds | the 2010 Legacy GT and 2014 Tribeca images share their boot vector table exactly [O]: one program, likely [I] |

## How it starts

Seen by running 08FB2WA0 in Patina's emulator [O, emulated]; register names from the SH7058S
manual [M].

1. It sets up the bus controller and waits for the NMI pin to read high (ICR bit 15).
2. It clears RAM with DMA channel 0 (a fixed zero copied over 8 KB, auto-request, burst
   mode) and waits for the transfer to end.
3. It checks for a reprogramming request left in RAM (`5AA5A55A` at 0xFFFFBFFC) and whether
   an application is present.
4. It listens on its first CAN controller for a frame while the watchdog, run as an interval
   timer, overflows seven times. With no frame it starts the application.
5. The application checks its ROM and runs on a 1 ms compare-match tick, writing its
   peripheral configuration again on every pass of its main loop.

On a bare board it sends no CAN frame in two seconds. Finding what it needs before it does is
the next step of the bring-up.
