# Nissan ECM ↔ TCU interface

Nissan engine controllers (ECM) of the SH7058 generation and their automatic transmission
controllers (TCU) talk over CAN with a small set of messages. This page is what is known about
that exchange, about what an ECM does with gears it was not built for, and about the 8-gear
patch that teaches one ECM an 8-speed.

**In Patina:** the message set `nissan-legacy-pt`; the ECM `nissan-ecm-vk56de-armada-2011`;
TCU behaviours `nissan-legacy-tcu` for the 5AT, 7AT and 9AT; the patch `nissan-9gc4b-8gear`.
See [Known hardware](../reference/known-hardware.md) and [Virtual gears](../concepts/virtual-gears.md).

**Full notes:** `notes/KNOWLEDGE.md` §2, §2d, §3, §3b and §4 in the repository.

## The first decode: a VQ40DE ECM

AllDogs Offroad decoded the exchange on a bench ECM (part 23710-9CF0A, software 9CJ3A, SH7058,
from a 2014 Frontier) and logs of a 2015 Frontier. Not yet confirmed on the Armada VK56DE ECM,
expected to be the same family [I].

| Fact | Grade |
|---|---|
| Diagnostics on CAN `0x7E0` / `0x7E8`, 8-byte padded frames | [O] |
| The whole 1 MB image reads with no security access (`10 C0`, `10 FB`, then `23` reads) | [O] |
| Reflash over CAN through the ECM's own boot loader, read back verified, stock restorable | [O] |
| No checksums on the TCU → ECM frames | [O] |

### TCU → ECM

| Id | Period | Content | Grade |
|---|---|---|---|
| `0x174` | 10 ms | 8 bytes. B3 low nibble = engaged gear, high nibble = target gear (equal: no shift). B4 bits 3–0 rolling counter. The ECM accepts gear nibbles below 8; 8 and up read as 1st | [O] |
| `0x176` | 10 ms | 7 bytes. B0:B1 output shaft speed, B2:B3 turbine speed, B6 bits 3–0 counter | [O/I] |
| `0x177` | 10 ms | 6 bytes on the truck. B4 = torque reduction on upshifts, which the ECM applies as spark retard (B4 / 256 = fraction of net torque). B5 bits 6–3 shift type, `0xF` = none | [O] |
| `0x560` | 100 ms | B0 fluid temperature (°C + 50) | [I] |
| `0x560` | | pages `0x10`–`0x17`: the TCU's calibration ID and CVN, for OBD mode 09. Fault-bitmap pages must be `00` | [O] |

Losing `0x174`, `0x176` or `0x177` sets U1001; losing `0x560` sets U0101 [O].

### ECM → TCU [O/I]

| Id | Content |
|---|---|
| `0x180` | engine speed; actual and demanded torque as 12 bits, raw × 5 − 4000 in 0.1 N·m; 10-bit pedal; counter |
| `0x182` | further engine data (below) |
| `0x160` | pedal, with a complement check |
| `0x1F9` | engine speed |

### Gears inside the ECM [O]

About 55 places in the ECM read the gear. A 5-entry ratio table is read with a clamp; other
tables have 8 entries; an enable window covers gears 1–5; one top-gear test is hard-coded to 4th.
Gears 6 and 7 are safe for memory. This is the basis of [virtual gears](../concepts/virtual-gears.md):
report a gear the ECM understands, not the true one.

## Comparing ECMs built for different transmissions [O]

Patina's analysis tools (`find_can_messages` with `trace`, `trace_variable`), run on real
images, compared a VK56DE ECM built for the 5AT with two VQ37 ECMs built for the 7AT:

- All three exchange the same messages with the transmission: `0x174`, `0x176`, `0x177` and
  `0x560` in; `0x160`, `0x180`, `0x182` and `0x1F9` out. With the 7AT, `0x560` is a byte shorter.
- The received messages unpack alike. The 5AT ECM checks `0x174`'s gear code case by case
  (1–`0xB`, `0xF`); the 7AT ECM checks only 8 and `0xF`.
- Run on both ECMs' `0x174` handlers, gear codes 1–7 decode alike, and 8 is no gear. The 5AT
  ECM already reads a 7-speed's gears in that message.
- The sent messages match in every value but one: `0x182` bytes 1–2 carry a 10-bit value the
  5AT ECM never writes. It is a raw analog input the 7AT ECM only forwards. Three flag bits are
  written by the 7AT ECM only: `0x160` byte 4 bit 2, `0x182` byte 6 bits 6 and 2.
- The VK56DE ECM copies bit 6 of `0x560` byte 3 into two flags no code tests. A 7AT's
  three-byte `0x560`, which never sets it, loses nothing that ECM acts on.

## Transmissions

| | RE5R05A 5AT | RE7R01A/B 7AT | Nissan 9AT (JR913E) | ZF 8HP70 |
|---|---|---|---|---|
| 1st | 3.827 [O] | about 4.887 (B) / 4.783 (A) [I] | 5.42 [W] | 4.714 [W] |
| Top | about 0.834 [O] | about 0.775 [I] | 0.60 [W] | 0.667 [W] |
| Spread | 4.6 | 6.3 | about 9.0 | 7.1 |

9AT ratios [W]: 5.42 / 3.26 / 2.25 / 1.65 / 1.22 / 1.00 / 0.86 / 0.71 / 0.60. The 8HP70's are on
[ZF 8HP Gen 1 TCU](zf-8hp-tcu.md).

### The Nissan 9AT [W]

- Jatco JR913E, built under licence from Daimler (Mercedes 9G-Tronic, 725.0) since 2019;
  input torque limited to 700 N·m. Nissan's bulletin code GE9R01A.
- Fitted to the 2020 and later Frontier and the 2020–24 Titan, reportedly also the Z, later
  Armada and QX80.
- Unknown: who makes its TCU and on what processor; whether it sits in the valve body (likely
  [I]) and whether the transmission is shift-by-wire (possible [I]); whether its CAN messages are
  authenticated; how a blank TCU is programmed.
- The Mercedes 9G's TCU is a Bosch VGS-NAG3 in the valve body. If Nissan's is a derivative,
  reading and writing it becomes much more realistic.

## An 8HP behind a Nissan ECM

### The open firmware's Nissan profile [W]

AllDogs' open 8HP firmware has a Nissan profile (not flashable yet) that sends `0x174`, `0x176`
and `0x177` every 10 ms and `0x560` every 100 ms, from the 8HP's true gears and its own
torque-intervention amounts; its `0x560` reports the ID `8HP001` and a CVN. The bench VQ40DE ECM
accepts the set with no transmission fault. Nothing on the Nissan side carries a CRC, where
the 8HP's native FCA side protects 16 messages with CRC-8 and counters and codes torque
differently: the profile is a protocol translation, not a relabelling.

### What the VK56DE ECM (9GC4B) does with 8th [O]

From Patina's disassembly of the image and runs of it:

- `0x174` has the same slot in its receive table, and the same decode, as the 9CJ3A's. Each
  nibble below 8 becomes gear − 1; 8 and up become 0, that is 1st.
- Fed each code alone: gears 1–7 decode as expected; `0x88` reads as 1st engaged and 1st
  targeted; `0x87` (the 7→8 upshift) reads as a downshift from 7th to 1st.
- In the virtual car with the 8HP70 behind it [O, simulator]: with true gears, the ECM holds
  1st for as long as 8th is engaged. With virtual gears capped at 5 it holds 5th. The gear decode
  sets no trouble code either way. What the ECM's other uses of the gear do with the wrong
  gear was not followed.

### The 8-gear patch (D-N5), ported to the 9GC4B

AllDogs' D-N5 patch makes the 9CJ3A decode gears 1–8; flashed on their bench over CAN and
verified by read-back, it carries the upshift torque cut into 6th–8th with the engine stopped
[W]. Patina found every one of its edits again in the 9GC4B by its code and data, and keeps the
result as the patch definition `nissan-9gc4b-8gear` [O]:

- 59 edits at 21 sites, 321 bytes with the checksums: the gear limits raised from 8 to 9,
  code 8 added to both classification chains, the ratio-table users pointed at an 8-entry
  table, and the per-gear tables, maps and axes extended. One site (P8) is Patina's own, not
  D-N5's: per-gear parameters of a torque controller that the 9GC4B has only for gears 1–5;
  without it, the ECM shut the throttle in 6th–8th whatever the pedal (found by driving the
  patched image in the virtual car). Two 9CJ3A sites have no counterpart
  in the 9GC4B and are not needed there.
- All four checksums are fixed, and each reproduces the stock value on the stock image [O].
- Run in the emulator, the patched ECM decodes gears 1–8, classes 8 with the others, and in the
  virtual car with true gears holds 8th, gear number 8, with no new fault [O, emulator].
- Not checked: the torque cut on upshifts into 6th–8th with the engine running; how the
  per-gear values (a nearest-ratio starting point [I]) affect a drive; anything on a real ECM.

See [Apply a patch to an image](../howto/apply-patch.md).

## On a vehicle: a VK56VD with the 7AT

A stock 2011 Infiniti QX56 (VK56VD engine, RE7R01B 7AT) was logged and read with the key on and
the engine stopped. Nothing was written to it.

| Fact | Grade |
|---|---|
| The 7AT's TCU and the ECM exchange the 5AT's messages, as far as a standing vehicle shows: `0x160`, `0x174`, `0x176`, `0x177`, `0x180`, `0x182`, `0x1F9` at about 10 ms, `0x560` at 100 ms, with rolling counters | [O] |
| `0x177` is 8 bytes, `0x160` 7 | [O] |
| `0x174` byte 3 is `0xAA` in park: target and engaged gear both 0xA | [O] |
| `0x560` is 3 bytes: fluid temperature, then a page and its byte. Pages `0x10`–`0x15` carry the TCU's calibration ID (`GH0572`), `0x16`–`0x17` its CVN | [O] |
| With the engine stopped, `0x160` and `0x180` decode as about 200 N·m with the 5AT's scaling: that scaling does not fit this ECM yet | [O], cause [I] |
| The ECM (software `11LS2E`) reads with the same boot-loader read as the VQ40DE's and the VK56DE's, with no security access, all 1.5 MB | [O] |
| The ECM is an SH7059 (`SH705927N` in its image), with its checksums of the same kinds and in the same places as the 9GC4B's | [O], chip [I] |
| The TCU refuses that read (service `23`) in every diagnostic session it enters without security access: 81, 85, 86 and C0 | [O] |
| Probed read-only, the TCU offers security access (service `27`) in **session 85 alone**: `27 81` returns a 4-byte seed; `27 01` and the other sessions refuse it. The seed's shape matches the Nissan NCS loader Patina drives for the VK56DE ECM | [O], loader match [I] |
| A single `27 82` key on the truck (self-stopping `flash unlock-probe --confirm one-key`) returned `35` (invalidKey): the loader's key slots are **programmed**, so unlocking it needs the controller's real key — the CAN security-access read path is closed without the ROM. The module is unharmed; an ignition cycle clears the lockout | [O] |
| In Patina's emulator, on the VK56DE ECM's board, the 11LS2E boots, feeds its watchdog and sends its messages at the truck's periods and lengths | [O], simulator |
| On that board it reads the crank (the same 36-1-1 wheel and input). With its own board worked out it starts and idles in the virtual car (the bring-up's log in `projects/vk56vd-re7r01b/BRING-UP.md`) | [O], simulator |
| Its analog multiplexers share the VK56DE ECM's select pins but sit in front of other inputs: AN0, AN1, AN12, AN13 and AN23 | [O], simulator |
| Its sensors, by sweeping each input and asking it over OBD-II: coolant and intake air behind the multiplexer (AN0, AN1), pedal on AN5 / AN21, throttle on AN19 / AN6, air/fuel on AN10 / AN22, supply and a manifold pressure sensor behind the multiplexer (AN12, AN13), air flow on AN15 with a conversion of its own. Wired so, it reads them as the engine model has them | [O], simulator |
| It reads the fuel rail's pressure on AN11 and meters its direct injectors by it | [O], simulator |
| It drives its high-pressure fuel pump's solenoid from port A bit 12, twice a crank turn, from an angle set by engine speed and battery voltage; unpowered, the pump delivers. It meters the pump itself: with the simulated stroke halved it let go earlier and held the same rail pressure. On the simulated pump it holds about 3 MPa at idle, 8–10 in a cruise, 12 at full load, with no rail code over a drive | [O], simulator; the pump's stroke and timing [I] |
| It needs a start signal while the starter turns (port F72C bit 4). Without one, a crank after key-on is not taken for a start, and the ECM keeps ignoring its air flow meter: the engine fires, runs lean and stalls | [O], simulator; the pin [I] |
| It talks to the VVEL module on a private CAN (it sends `0x22B` and receives `0x22A`, `0x22C`, `0x22D`, `0x230`–`0x232`). On the vehicle bus it listens for seven messages the Armada's modules do not send (`0x215`, `0x292`, `0x351`, `0x355`, `0x54C`, `0x5C5`, `0x620`): without them it sets U1001 | [O], simulator |
| Key on 2 s, then cranked, it catches within about 2 s and idles at about 710 rpm, λ 1.01, in closed loop with fuel trims within ±4 %, no misfire in 90 s | [O], simulator |
| Its intake valve timing solenoids are read back on port J bits 6 / 7 (P0075 / P0081 otherwise), not where the 9GC4B's board has them | [O], simulator |
| Its two direct-injector driver chips answer serial commands on SCI3; with nothing answering it sets P062B | [O], simulator; the chips' replies [I] |
| It checks its VVEL module by challenge and response: a byte in `0x22B` byte 6, its complement expected back in `0x22A` byte 6, else P1606. Without the answer the engine stops | [O], simulator |
| It sends the intake valve lift it asks for in `0x22B` bytes 0–1 (at most `0x1387`, about 26 % of that at a warm idle, all of it with the pedal pressed) and reads the lift reached from `0x22A`. A mode byte (`0xFFFEA6F2`) picks the target: 5 running; 7, a fail-safe, drives it to the clamp | [O], simulator; full lift at `0x1387` [I] |
| It measures intake cam timing as the crank angle from a reference tooth to the first cam edge after each crank gap, and expects 100°. Read wrong, it stores P0011 / P0021 after about 14 s, puts its VVEL in the fail-safe and the idle hunts and stalls. With the simulated cam wheels placed to read 100°, it idles with no stored code | [O], simulator; the real wheels' teeth [I] |
| Driven in its virtual car it pulls away, shifts through seven gears, takes full pedal to 110 km/h, coasts and stops without stalling or storing a code. Below a minimum injector pulse (0.63 ms there) it holds the minimum: coasting closed-throttle it does not cut fuel, and through a stop its fuel follows its own model of the manifold, which the engine model's manifold had to be fitted to | [O], simulator; the manifold [I] |

Its shaft speeds, forward gear codes and torque cut were not seen with the engine off.

## Open questions

- The exchange on the Armada's own VK56DE ECM with its 5AT, on a vehicle (a bus capture).
- The 7AT's exchange while driving: its forward, neutral and reverse gear codes, shaft speeds
  and torque cut.
- How the RE7R01B TCU's image is read. The security-access door (`27 81`, session 85) is known, but
  its key slots are programmed — so the CAN path needs the controller's real key, which cannot be
  computed without the ROM. What is left: a reference image or commercial-tool trace, an off-car
  read, or K-line if this CAN-era unit has it.
- What the ECM's other uses of the gear (the ratio-based speed logic, the gear window, the
  top-gear test, the torque cut's gate) do with a gear above 5.
- The 9AT's controller and protocol.

## Related

- [Nissan VK56DE ECM (9GC4B)](nissan-vk56de-ecm.md)
- [ZF 8HP Gen 1 TCU](zf-8hp-tcu.md)
- [Plan a drivetrain swap](../howto/plan-swap.md)
- [Watch two controllers talk](../tutorials/simulator.md)
