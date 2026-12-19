# ZF 8HP Gen 1 TCU

The transmission controller of the ZF 8HP70 Gen 1 as fitted by Chrysler and Ram: a Bosch unit
on a Renesas SH7254R, software 1034420267. It is the planned transmission for a Nissan VK56DE
build, behind the open firmware's Nissan profile.

> [!IMPORTANT]
> **Every fact on this page is [W].** Patina has no 8HP image yet and has checked none of it.
> It comes from AllDogs Offroad's open-firmware research (`8hp-tcu-open`, GPL-3.0). Their own
> grade follows in parentheses where it matters: (M) manual, (O) observed on the stock
> firmware or their bench, (I) inferred, (D) derived. It says how solid the source is.

**In Patina:** the transmission `zf-8hp70`, the controller `zf-8hp70-tcu-1034420267` (size,
signature and checksums, for identifying an image), the open firmware's Nissan profile
`zf-8hp70-tcu-nissan` and the message set `fca-8hp-pt`. The SH-2A instruction set is decoded and emulated; the SH7254R's
peripherals are not.

**Full notes:** `notes/KNOWLEDGE.md` §3a in the repository, with the spec section behind each fact.

Gen 2 units (8HP50/75/95, from 2019) use the same SH-2A family with the B and D solenoids
swapped and other ratios (M). Gen 3 uses an Infineon TriCore and is out of scope.

## Processor and memory

| | |
|---|---|
| Processor | SH7254R, SH-2A big-endian with FPU, 2.5 MB flash (M). 20 MHz peripheral clock, 120 MHz core (D/O) |
| Code flash | `0x00000000`–`0x0027FFFF`. Boot data at `0x0`, boot loader at `0x10000`, boot manager at `0x20000`, **application `0x40000`–`0x17FFFF`**, **calibration `0x180000`–`0x1FFFFF`** (O) |
| Data flash | `0x80100000`, 128 KB in 8 KB blocks: EEPROM records, chip ID, variant bytes. A separate 32 KB user boot area that a code-flash read does not include (M) |
| RAM | `0xFFF80000`–`0xFFF9FFFF`, 128 KB (M) |
| Blocks | each starts with a header: a type marker, its ID, a CRC-32 range and value, and for the application its entry point `0x66CA8` and vector base `0x40070` (O) |
| Identification | project code `0JIXC224`, part number `68345917AC`. The software number itself has not been found in the image (O) |
| Scheduling | no RTOS: a 1 ms tick, a 2.5 ms operating-system tick running task rows of 2.5–100 ms in six modes (O) |

Patina's definition identifies an image by `87 65 43 C1` at `0x40000`, the block ID
`TYPTEILENRbhjc2222` at `0x40018`, and `87 65 43 83` at `0x180200`.

## Peripherals (O unless marked)

| Unit | Use |
|---|---|
| ATU-III timers | the 1 ms tick; 1 kHz PWM for switched outputs; speed captures (output on TIF12, turbine on TIF13); per-channel current feedback from the solenoid drivers; A/D triggering |
| RSPI (16-bit SPI) | bus A: the four solenoid driver chips; bus B: the supervisor, a system chip, a board temperature sensor |
| RCAN-TL1 × 3 | two controllers on the vehicle's CAN-C (bus 1), one on a dedicated shifter bus (bus 2) that also answers diagnostics; all 500 kbit/s; no termination inside |
| A/D | two converters; input AN0 is an external 16-way multiplexer |
| Watchdog | serviced about every 30 ms |

The SPI chips are unidentified, probably a Bosch in-house family: twelve catalogue parts were
ruled out. The **supervisor** has reset authority over the processor and switches the shared
12 V solenoid supply. The firmware must hold a 5 ms conversation with it from power-up and pass
its certification sequence within 200 ms before it powers the solenoids; a stall of about
11–20 ms resets the processor (O).

## Solenoids (O/M)

| Channel | Solenoid | Shift element | Unpowered |
|---|---|---|---|
| 0 | EDS A | brake A | closed |
| 1 | EDS D | clutch D | open |
| 2 | EDS B | brake B | closed |
| 3 | EDS E | clutch E | open |
| 4 | EDS C | clutch C | open |
| 5 | EDS WK | converter clutch | closed |
| 6 | EDS Sys | line pressure (5.66–20 bar) | open (high pressure) |
| 7 | MV Pos | park release (on/off) | — |
| 11 | park hold magnet | holds the park piston out of P | — |

Current-controlled, 50–850 mA, switched low-side on the shared rail. Pressure maps to current
through a 12-point curve per solenoid with a fluid-temperature correction. No output is driven
until the supervisor has powered the rail. Every request is kept with an inverted copy; a
mismatch resets the unit (O).

## Sensors (O)

- Fluid temperature: an NTC, −40 to 170 °C; 120 °C substituted on a fault.
- Output speed: the parking gear's teeth, 40 pulses per turn. Turbine speed: a magnetic ring,
  30 pulses per turn. Both two-wire Hall sensors (pulse counts from calibration bytes; teeth not
  counted).
- Park position: two Hall elements, judged against the sensor supply.
- No range switch: the selector position arrives over CAN.

## The gearbox (M unless marked)

Four simple planetary sets and five shift elements: brakes A and B, clutches C, D and E. Each
single-step shift releases one element and applies another.

| Gear | R | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 |
|---|---|---|---|---|---|---|---|---|---|
| Applied | A B D | A B C | A B E | B C E | B D E | B C D | C D E | A C D | A D E |
| Ratio | 3.317 | 4.714 | 3.143 | 2.106 | 1.667 | 1.285 | 1.000 | 0.839 | 0.667 |

Ratios from the Land Rover L320 manual, which `zf-8hp70` uses. The ZF 8HP70 repair manual gives
4.70 / 3.13 / 2.10 / 1.67 / 1.29 / 1.00 / 0.84 / 0.67, reverse 3.30. Losing power leaves C, D and E
applied: 6th (D).

- Shift maps: 105 maps of output speed over 14 shift columns and 12 pedal points, blended
  across up to four driving programs. Full-pedal upshifts at about 5,000–5,600 engine rpm;
  skip downshifts such as 8→6 (O/D).
- Converter lock-up is allowed in every gear, 1st included, from about 1,000–1,250 engine rpm,
  with a slip of 10–80 rpm (O/D). The converter's torque ratio and size are in no source.

## CAN on the FCA vehicle (O unless marked)

- 59 received application messages, all on bus 1; most signal meanings are still open.
- 16 of them, and the shifter's `0x210` on bus 2, carry a **CRC-8 SAE J1850** (polynomial `0x1D`,
  initial `0xFF`, final xor `0xFF`) over all but the last byte, in the last byte, and a rolling
  counter in the high nibble of the byte before it.
- Traced received signals: engine speed (`0x108`), engine torques (13 bits, N·m = raw × 0.25 − 500),
  pedal (`0x120`), brake (`0x140`), vehicle speed (`0x14B`), ignition (`0x112`), coolant
  (`0x180`), selector (`0x2EA` on bus 1, `0x210` on bus 2: 1 P, 2 R, 3 N, 4 D).
- Losing all 14 key messages sets U11E4: a substitute gear and maximum line pressure.
- Sent on bus 1 every 15.6, 31.3, 156 or 781 ms; `0x037` and `0x2F9` probably carry torque
  requests to the ECM [I]. On bus 2, `0x300` every 20 ms keeps the shifter awake.
- Diagnostics: `0x7E1` (and the functional `0x7DF`) answered on `0x7E9`.

## Park and range (O unless marked)

- Leaving P needs the brake. A new range is taken only with the engine running.
- Turning the key off, or losing the shifter, forces P.
- A spring engages the park pawl and line pressure releases it. Engagement is refused above a
  speed of 10 (about km/h [I]). In N with the engine off the hold stays powered, for a car wash.

## Reading and writing the unit

The boot side starts the application and must keep the supervisor serviced throughout.
AllDogs' CAN reflash of the application does not work on this unit; they read and write its code
flash through the processor's user-boot path, with their `8hp-teensy-flasher`. Patina does not
model or reproduce that path: it reads an image the flasher has already saved.

## What Patina still needs

1. A read image, to check `zf-8hp70-tcu-1034420267` against: size, signature, the two CRC-32s,
   the project code. What holds moves from [W] to [O].
2. Patina's analysis tools taught the SH-2A's 4-byte instructions (disassembly and emulation
   already handle them).
3. An SH7254R board for the emulator: the timers, SPI chips and the supervisor's conversation,
   the analog multiplexer, three CAN controllers with the FCA frames, and speed inputs from the
   8HP70 gearbox model.

## Related

- [Nissan ECM ↔ TCU interface](nissan-ecm-tcu.md): the Nissan profile, and the ECM's side.
- [Sources](sources.md)
