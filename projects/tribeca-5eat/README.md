# Tribeca 5EAT

The transmission controller of a 2014 Subaru Tribeca (USDM): Subaru's 5EAT, the Denso unit on
an SH7058S, calibration `08FB2WA0`. Patina's first separate transmission controller brought
up in its emulator.

The 5EAT is Jatco's design on the RE5R05A, made all-wheel drive [W]: the gearbox family of
the 2011 Armada's 5-speed and of the QX56's 7-speed RE7R01B. Its controller's software is
Subaru's. What this project is for: learning how a Jatco unit is controlled, and building
the transmission side of Patina (a TCU board, its solenoids and shaft speeds, an engine
controller beside it on the bus) on a controller whose image exists.

This is a Patina project (Patina's `projects/README.md`).

## What is here

| Path | What |
|---|---|
| `BRING-UP.md` | the record of the bring-up, step by step |
| `images/` | the controller image: **not in git**, copy it in (below) |

Its definition is Patina's own, `defs/controllers/subaru-tcu-5eat-denso.toml`: it is stock
hardware anyone may own. What is known of the unit is in `notes/KNOWLEDGE.md` §3b and on the
site's knowledge-base page *Subaru 5EAT TCU (Denso)*.

## The image

Subaru's firmware, read and shared by RomRaider forum members and collected in
[TomFLV/5eat-tcu-reverse-engineering](https://github.com/TomFLV/5eat-tcu-reverse-engineering).
It is not Patina's to publish, so `.gitignore` keeps `images/` out of the repository. To run
the bring-up, clone that repository and copy one file:

```text
rom-denso/8EFB206000_08FB2WA0_14_tribeca_usdm.bin  →  images/08FB2WA0.bin
SHA-256 2511711aa897d4eab99a9179bc81869a87f0ed40ae5fa951a3df4cf80a7deb3e
```

Patina finds it by the calibration ID at `0x2000`, so the file name does not matter. Without
it, the test `the_5eat_tcu_boots` (`crates/patina-re/tests/bringup.rs`) is skipped.

That repository also holds RomRaider definitions for this unit's tables, a decompilation of
each image and the author's notes (`FINDINGS.md`): the reference for this bring-up, graded [W]
until Patina sees a fact itself.
