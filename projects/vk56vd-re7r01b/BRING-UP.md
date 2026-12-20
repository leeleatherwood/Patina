# Bringing up the QX56's ECM in Patina

The record of taking a real engine controller from a vehicle to running in Patina's emulator:
the 2011 QX56's VK56VD ECM, software `11LS2E`. It is the first controller to make that whole
trip, so this page is kept as proof that Patina works end to end on real hardware, and as a
worked example of the [bring-up guide](../../site/src/howto/bring-up.md).

Every step names the Patina tool that took it, what it was asked and what it answered, so it
can be repeated. Grades: [O] observed (on the vehicle, or by running the image: "emulated"
says which), [I] inferred.

## How the work is done

- **Patina drives it.** The AI (Claude Code) is connected to Patina over MCP (`patina mcp`),
  as any user's would be ([Connect your AI client](../../site/src/tutorials/connect-ai.md)),
  and every analysis and simulation step is a call to one of Patina's tools.
- **Scripts only explore.** A short script is used where no tool answers a question yet; each
  is listed with what it found. When a question will be asked again, on this controller or
  another, the script becomes a tool and the step is taken again with it.
- **Nothing is changed to make it run.** The image is the one read from the vehicle,
  unchanged. Everything the emulator needs goes into definitions, with grades.

## The chain

| Link | Evidence | Status |
|---|---|---|
| 1. Read the ECM from the vehicle | `patina flash memory --out`, each 4 KB re-read and matched | done [O] |
| 2. The image is whole and unaltered | its four checksums hold (`find_checksums`) | done [O] |
| 3. Identify it | `inspect_image`, `disassemble`, `compare_images` | done [O] |
| 4. Boot it on an emulated board | `check_board` | runs for a minute, no reset [O, emulated] |
| 5. It behaves as the real one on the bus | `check_board` with the vehicle's capture | periods and lengths match [O] |
| 6. It runs the engine in the virtual car | definitions, then sessions (`sim_open`, `sim_run`, `sim_obd`) | starts and idles: about 710 rpm, λ 1.01, closed loop, trims within ±4 %, no misfire in 90 s [O, emulated] |
| 6a. Its sensors read true | `map_analog_inputs`, `sim_probe` reads | coolant, intake, MAP, air flow, throttle, pedal, battery, air/fuel: each reads the engine model's value [O, emulated] |

## Step log

### 1. The read (2026-12-18, on the vehicle)

A CANable 2.0 on the diagnostic connector, key on, engine stopped. The ECM answered the Armada
ECM's boot-loader read unchanged (`10 C0`, `10 FB`, then `23` reads), with no security access.
`patina flash memory slcan:COM3?mode=normal --controller nissan-ecm-vk56de-armada-2011 --address 0
--size 0x180000 --out ecm-11LS2E.bin` read 1,572,864 bytes in 4 KB pieces, re-reading the end of
each piece before keeping it. Transcript: `images/ecm-11LS2E.txt`. SHA-256
`40fc34f72bbc1cfd6c4d790a5931500747fe38fcb0c202f1fd4a217d61673ad3`. [O]

### 2. Is the image whole? `find_checksums`

Asked of the image alone, with no definition. It found, each holding [O]:

- a 32-bit sum and exclusive-or over 0x2040C–0x22B98, stored at 0x20404 / 0x20408;
- a 32-bit sum and exclusive-or from 0x8200 to the end, leaving out the word at 0x20000, at
  0x993C / 0x992C, with the two 16-bit sums that meet at 0x20000 (0x8200 and 0x20000) holding.

The same kinds, in the same places, as the 9GC4B's (the Armada ECM). A read with a single
wrong byte in those ranges would fail them.

### 3. What is it? `inspect_image`, `disassemble`, `compare_images`

- `inspect_image`: 0x180000 bytes (1.5 MB); SH-2 code from the reset vector (start 0x2614,
  stack 0xFFFF7FFC); `LOADER80` at 0x50B4, `SH705927N` at 0x50D2 and 0x27786, `11LS2E` at
  0x8204. [O] A Renesas SH7059 [I: from the part text and the 1.5 MB].
- `disassemble` at the reset vector decodes cleanly: the same boot sequence as the 9GC4B's.
  It checks the start marker at 0x8000 / 0x8080, looks for `4E4855F9` at 0x17FF84 (0xFFF84 on
  the 1 MB 9GC4B), then sets the vector base to 0x20004 and enters the application through
  `trapa #62`. [O]
- `compare_images` against the 9GC4B: of the 492 tables the 11LS2E's code looks up, 270 have
  a counterpart in the 9GC4B (by identical bytes, the same lookup or their place between
  others). A close sibling. [O]
- Its RAM (script `onchip.py`, below): the code's addresses fall in 0xFFFE8000–0xFFFF7FFF (64 KB,
  ending under its stack), with the boot loader using 0xFFFF8000–0xFFFF84FF; the 9GC4B's in
  0xFFFF0000–0xFFFFBFFF (the SH7058's 48 KB). [O] The emulator keeps the whole on-chip area
  from 0xFFFE0000 as memory, so the SH7059 runs on the SH7058 model without a change. [O,
  emulated, step 4]

### 4. Does it boot? `check_board`

- On a bare chip (`board: "bare"`, 2 s): through its boot loader into the application, then a
  single loop at 0x337D8 polling bit 4 of port register 0xFFFFF75E: it waits for the key, as
  the 9GC4B does. [O, emulated]
- On the 9GC4B's board (`board: "nissan-ecm-vk56de-armada-2011"`, 60 s, the longest run the
  tool takes): no reset, no stop. The watchdog was fed 29,191 times (median gap 2.05 ms,
  timeout 50 ms), the scheduler interrupt (vector 120) taken 58,383 times, OBD-II answered.
  **Phase 1's exit test holds.** [O, emulated]
- It reports the faults of a board built for another controller: P0605 (ROM, three records),
  P0603 (keep-alive memory), P0075, P0081, P2128, P2138, P0643, P0462, P1606, and U0101 (no
  transmission controller on its bus). Each is a to-do for the board. [O, emulated]

### 5. Does it talk like the real one? The emulated ECM against the vehicle's capture

Sent by the emulated ECM in step 4, and by the real ECM in `captures/key-on-1.log` (script
`capstats.py`, below):

| Id | Emulated period | Real period | Emulated length | Real length |
|---|---|---|---|---|
| 0x160 | 10.24 ms | 10.24 ms | 7 | 7 |
| 0x180 | 10.24 ms | 10.24 ms | 8 | 8 |
| 0x182 | 10.24 ms | 10.24 ms | 8 | 8 |
| 0x1F9 | 10.24 ms | 10.23 ms | 8 | 8 |
| 0x551 | 102.4 ms | 102.43 ms | 8 | 8 |
| 0x580 | 102.4 ms | 102.43 ms | 8 | 8 |
| 0x6E2 | 102.4 ms | 102.43 ms | 3 | 3 |

**Phase 2's exit test (the clock) holds against the real vehicle,** not a fit: the emulator's
fixed 40 MHz instruction clock, set from the 9GC4B, gives this ECM's real periods. [O]

Two the real bus does not carry: 0x22B, sent on the ECM's other CAN controller (not the
diagnostic connector's bus), and 0x512, sent three times in the minute. [O]

**Taken again with the tool** (`check_board`, the 9GC4B's board, 20 s, `capture:
captures/key-on-1.log`), byte by byte: a value is one the identifier held in every frame, `..`
one that changed.

| Id | Emulated | Vehicle | Differ at |
|---|---|---|---|
| 0x160 | `.. .. .. 00 .. FF ..` | `4F 44 .. 00 08 FF E0` | 0, 1, 4, 6 |
| 0x180 | `00 00 .. .. .. 00 .. ..` | `00 00 4B .. F4 00 .. 10` | 2, 4, 7 |
| 0x182 | `FF .. 00 00 00 .. .. ..` | `FF 00 00 00 00 .. 01 3D` | 1, 6, 7 |
| 0x1F9 | `00 20 00 00 00 00 00 80` | `00 00 00 00 00 00 00 80` | 1 |
| 0x551 | `.. 00 00 .. FF .. 80 FF` | `2D 00 00 A0 FF 00 80 FF` | 0, 3, 5 |
| 0x580 | `00 00 40 .. 36 00 00 00` | `00 00 40 .. 37 00 00 00` | 4 |
| 0x6E2 | `.. .. ..` | `47 04 ..` | 0, 1 |

[O] Leads, each to follow with `find_can_messages` (`trace`) to the variable that fills it:
0x1F9 byte 1 (0x20 emulated, 0x00 on the vehicle) and 0x580 byte 4 (0x36 against 0x37) are
constant in both and disagree; 0x160 byte 4 (0x18 against 0x08) and byte 6 (0xC0 against 0xE0)
differ by one bit each. Bytes the vehicle holds and the emulator moves are partly the first
second of boot, which the emulated run counts. The vehicle's bus also carries 41 identifiers
the run never sent, among them the transmission controller's 0x174, 0x176, 0x177 and 0x560 and
the body modules': the 9GC4B's board feeds the ECM none of them, hence U0101.

### 6. Definitions to run it in its vehicle (2026-12-18)

A session picks the board, engine and vehicle from the image's software signature, so the
11LS2E needed definitions of its own. Decided with the owner: **start as a copy of the 9GC4B's
board**, every copied entry [I] for this ECM until a step shows it, rather than a schema
feature letting one controller borrow another's board (which would hide where the two differ).

- `defs/controllers/nissan-ecm-vk56vd-qx56-2011.toml`: identity SH7059 [O]; the 9GC4B's
  `[sim.board]` and `[sim.wiring]` unchanged [I]; software `11LS2E` matched at 0x8204 [O]. Left
  out: the 9GC4B's software data (RAM addresses, holds, RAM-test stores, fault records: its
  own code's addresses), its regression checks, and `[flash]` (the loader's parameters for
  1.5 MB are not yet read, and nothing writes this ECM without them).
- `defs/engines/vk56vd.toml`: published peak [W], the VK56DE's simulation copied [I]; known not
  to fit (direct injection, valve lift).
- `defs/vehicles/nissan-qx56-2011.toml`: VK56VD, this ECM, RE7R01B; the Armada's buses [I].

`patina defs` loads all three; the engine restarted under the relay and `list_definitions`
lists the QX56 [O].

### 7. Does it run the engine? `sim_open`, `sim_run`, `sim_obd` (2026-12-18)

`sim_open` (fresh unit, `state: none`) picked controller `nissan-ecm-vk56vd-qx56-2011`, software
`11LS2E` and vehicle `nissan-qx56-2011` by itself [O]. 5 s from reset, starter 1.5 s:

- The starter turns the engine at 220 rpm; **nothing fires** (no burn, no air or advance), the
  throttle stays on its spring (duty 0, plate 0.062), and the engine stops with the starter.
- **The ECM reads the crank**: `01 0C` while cranking answers `03 52`, 212 rpm against the
  model's 220 [O]. The 9GC4B's crank wheel (36-1-1) on ATU0 capture A is right for the 11LS2E:
  the first copied entry confirmed.
- **U0101 is gone** in the vehicle (the TCU's messages are there) [O].
- Stored (`03`): P0605 ×3, P2128, P2138, P0643, P1606. Pending (`07`) adds P0075, P0081, P0603.
  The same as on the bare board but U0101 [O].

Leads, each a place where the 11LS2E's board differs from the 9GC4B's or the engine model
does not fit: the pedal sensors (P2128 / P2138) and a sensor reference (P0643) — channels or
supplies the 9GC4B's wiring has elsewhere; the intake valve timing solenoids' read-backs
(P0075 / P0081); P0605 / P0603 / P1606 — the board's monitoring parts (watchdog, monitoring
chip, EEPROM) or its RAM test; and nothing firing — the cam's pattern, the injector outputs
(direct injection), or a cut. Next: the 11LS2E's own fault records (its code table, as the
9GC4B's at 0x122E4) so `sim_probe` `records` names what fails where, then each lead.

### 8. Its fault records (2026-12-18)

The bring-up guide's rule: map the fault reporting first, as data, so every later "why" starts
at a report site. The 9GC4B's: 270 records of 3 bytes at 0xFFFF6098, codes in a 12-byte table
at 0x122E4.

- **The code table.** Patina has no search for patterns in an image, so `scripts/dtctable.py`
  looks for runs of fixed-stride entries holding valid-looking codes. Calibrated on the 9GC4B
  it finds its table exactly (0x122E4, 270 entries, record 0 P0500). On the 11LS2E: **392
  entries of the same shape at 0x1E1E0**, record 0 P0500 as well [O].
- **The records.** `find_references` on the table finds the routine at 0x46C3E walking the
  records: count `98 << 2` = 392, base **0xFFFEF924**, 3 bytes each, the code looked up with
  the record's offset / 3 [O]. `check_board` had already seen code scanning
  0xFFFEFAF9–0xFFFEFDBA, inside it.
- Into the definition as `[sim.software.faults]`; reloaded (the relay restarts the engine).
- **Checked against the ECM itself** (`sim_probe` `records`, then `sim_obd` 03 / 07): every code
  it reports is a record the probe shows, in record order: P0075 (54), P0081 (55), P0605 (94),
  P0603 (137), P0605 (142, 144), P2128 (242), P2138 (244), P0643 (247), P1606 (311) [O]. Set
  but not reported: P1610 (42), P1612 (44), P0461 (72), U1001 (93), U1003 (106), P1564 (150),
  P0605 (154).
- **Report sites.** A write probe on those records shows one "detected" write (byte 1 bit 4)
  at 0xF0D22, in the routine at **0xF0CFA** (record in r4, base + 3 × r4). Most checks call it
  through **0xDB724**, the 11LS2E's counterpart of the 9GC4B's fail routine 0x88960 (record
  in r4; −1 skipped; a few records redirected). `find_references` on 0xDB724 gives each call
  with its record: P0075 0xF547A, P0081 0xF549E, U1001 0xF7946, P0605 (94) 0xF7188, U1003
  0xF7A3C, P0603 0xF3232, P0605 (144) 0xF6966, P1564 0xF5AC4, P0605 (154) 0xF5C46 / 0xF5C6C,
  P2128 0x1168A0 / 0x116B0A [O].
- The same write probe catches the 11LS2E's **RAM test**: 0xAAAAAAAA at 0xF2768, 0x55555555
  at 0xF2770, the word restored at 0xF27A8, as the 9GC4B's P0605 test does. Its other variants
  are still to find before `ram_test` can be filled in [O, one variant seen].

Patina changes, each found by this step:

- `find_references` stopped at 500 references with no way to see the rest; 0xDB724 has more.
  It now takes `offset`. (The AI client kept the tool's old arguments until Patina was
  reconnected once; after that the relay's notice of changed tools was enough.)
- It also missed **tail calls**: `mov #77,r4 ... jmp @r2` with r2 a report routine (0xFF3C4),
  the caller's frame popped first. They showed only as the routine's address loaded. Now a
  `jmp @rn` whose register holds a routine's address is a call with its arguments
  (`code::tail_calls`). 0xDB724's references went from 985 to 1101, and its calls from 431 to
  496, **102 of them tail calls**. Only `find_references` uses it; the other analyses are as
  they were.

With both, every record set on this board has its report site [O]:

| Record | Code | Reported at |
|---|---|---|
| 42 | P1610 | 0x139B7C, 0x139C16 (tail), with records 43–47 |
| 44 | P1612 | 0x139B4A, 0x139BE4 |
| 54 / 55 | P0075 / P0081 | 0xF547A / 0xF549E |
| 72 | P0461 | 0x11DC78 |
| 93 / 106 | U1001 / U1003 | 0xF7946 / 0xF7A3C |
| 94, 142, 144, 154 | P0605 | 0xF7188; 0x12E110, 0x12E318; 0xF6966; 0xF5C46, 0xF5C6C |
| 137 | P0603 | 0xF3232 |
| 150 | P1564 | 0xF5AC4 |
| 242 | P2128 | 0x1168A0, 0x116B0A |
| 244 | P2138 | 0x116A22 (tail) |
| 247 | P0643 | 0x12C2B6 (tail) |
| 311 | P1606 | 0x108A86 (tail) |

The calls with no constant record are the RAM test's, in three variants as on the 9GC4B: at
0xF2586 (0xAAAAAAAA at 0xF2590, its complement at 0xF2598, restored at 0xF25DE), at 0xF2768
(seen running) and at 0xF29BE (records 141 and 147); each reports a record and the record six
above it.

### 9. What its inputs read: the controller as the instrument (2026-12-18)

Before reading the pedal check's code, asked the ECM what it reads (`sim_obd` `01 49 4A 11 47
42 05`, key on, pedal released, 2 s) [O]: pedal D 0x01 (about 0 V), pedal E 0xFF (full scale),
throttle A and B 0xE3 with the plate at rest, coolant −20 °C with the model at 88 °C, module
supply 12.24 V. Only the supply reads right. So P2128 / P2138 / P0643 are not checks failing
on their own: **the 11LS2E reads its sensors on other A/D inputs than the 9GC4B** (or behind
the multiplexer at other positions), and the copied `[[sim.wiring.sensors]]` feed the wrong
ones. The 9GC4B's map was found by sweeping each input and reading the PIDs; there is no tool
for that sweep yet.

### 10. Its sensors: `map_analog_inputs`, and a board of its own (2026-12-19)

The sweep became a tool: `map_analog_inputs` runs the image on its rig, sets each A/D input
low and high in place of whatever the definition wires there, and reports the PIDs that
follow it, each read across 0.25–4.75 V. Proved first on the 9GC4B against its known map (a
test: AN5 → 49, AN6 → 11, AN14 → 42, AN3 positions 0 / 1 → 05 / 0F, AN9 quiet, AN0 looped).

Run on the 11LS2E it took four passes, each fixing the tool, not the answer:

1. Inputs labelled with multiplexer positions they have nothing to do with, from noise. Now a
   position is named only when, set alone, it moves the reading exactly as far as the whole
   input does.
2. Readings past the first input in limp-home values: an earlier input's extremes set a
   fault (two pedal sensors disagreeing) that changed what the ECM reported for the rest of
   the run. Now each input, each position test and each curve runs on a fresh controller.
3. Coolant, air flow and both rear oxygen sensors never seen: their answers moved by
   themselves, so they were left out. Now each PID's own wander is measured and an input
   must move it four times as far.
4. Plain inputs labelled "at position 0". The firmware leaves the multiplexer at 0 between
   steps, so an input sampled elsewhere is read there. Settled by watching the firmware, not
   by guessing: `sim_probe` reads of the A/D results (0xFFFFF800–0xFFFFF84F) with writes of
   the select register (0xFFFFF74E) show the routine that steps it (0x33A40, every 1 ms)
   reading **AN0, AN1, AN12, AN13 and AN23** at its positions [O, emulated]. The 9GC4B's
   multiplexes AN3 and AN15. Nothing reads AN3, AN7, AN8, AN18 or AN24–31. So the definition
   format gained `channels` on `[sim.board.mux]`, and the two copied loop-backs on AN0 and AN13
   went: AN0, looped to a toggling port bit, had been flipping the coolant reading between
   −20 and 123 °C.

The fourth pass, on this board's own multiplexer [O, emulated]:

| Input | PID | Read as |
|---|---|---|
| AN0 at position 4 | 05 coolant | 89 °C at 1 V, 56 at 2, 32 at 3: the 9GC4B's conversion |
| AN0 at positions 5 / 6 | 15 / 19 rear O2, bank 1 / 2 | the input's volts |
| AN1 at position 5 | 0F intake air | the same conversion as coolant |
| AN5 / AN21 | 49 / 4A pedal D / E | 0 % to 0.98 V / 0.49 V; E is half D |
| AN19 / AN6 | 11 / 47 (45) throttle A rising / B falling | 0 % at 0.6 V / from 4.45 V |
| AN10 / AN22 | 24 / 28 air/fuel, bank 1 / 2 | lambda 0.885 / 0.854 at 1 V |
| AN12 at position 2 | 42 supply | 8.16 V a volt, wrapping at 20.4 V |
| AN13 at position 2 | 0B manifold pressure | 22.35 kPa a volt from 1.8 |
| AN15 | 10 air flow | 5.31 g/s at 1 V, 116 at 3: not the 9GC4B's conversion |

Quiet (read, no PID follows): AN2, AN4, AN9, AN11, AN14, AN16, AN17, AN20, AN23 and the other
multiplexer positions; among them must be fuel temperature, steering pressure, battery current,
EVAP pressure (PID 32 moved only erratically) and the direct-injection fuel rail pressure.

Wired into the definition (`[[sim.wiring.sensors]]`, each [O] with the volts it was read at),
then read back in a session on it, key on, 3 s (`sim_obd` `01 05 0F 0B 10 11 47`, `01 49 4A 42
24 28 33`) [O, emulated]: coolant 88 °C (model 88), intake 30 °C (30), manifold 101 kPa
(101.3), throttle A 6.3 % (plate 6.2 %), B 5.1 %, pedal D and E 0.4 %, supply 12.56 V, baro
100 kPa. Before, pedal E read full scale, throttle 89 % and coolant −20 °C.

Cranked (`sim_run` `start`): 220 rpm, no firing (the injector drives are still the 9GC4B's,
and the VK56VD injects directly). The fault records moved with the wiring: P2128 / P2138
(the pedal sensors disagreeing) no longer set; P2103 (record 256, the throttle motor relay)
now does, as AN13, which the copied board looped back from the relay, is a multiplexer
input here: the relay's read-back is elsewhere on this board. P0327 / P0332 (knock) set
after cranking.

### 11. It fires: its own outputs, its fuel rail, its checks (2026-12-19)

Each found by watching the image run (`sim_probe` writes, reads and stops, `disassemble`,
`find_references`) and written into the definition with its addresses [O, emulated]:

- **Its wheels and outputs.** The crank on ATU0 capture A, the bank 1 / 2 intake cams on ATU4
  captures A / B; the injectors on ATU8's one-shot channels A–H (cylinders 1–8); the coils on
  the pulse controller's pins PULS0–7, charging while low; the throttle motor on ATU6 channels
  A / B; the valve timing solenoids on ATU7. With these the first burns came.
- **Its fuel rail.** The VK56VD injects directly. Its rail pressure is read on AN11, and the
  injector pulse goes with 1/√ of it (1286 counts of the one-shot at 1 V, 533 at 4.5 V). The
  engine model gained a rail (`[sim.rail]`: pressure by speed, a lag) and injectors whose flow
  goes with the square root of its pressure. At idle the ECM reads 4.69 MPa against the model's
  4.6.
- **Its floating-point unit.** The 11LS2E is the first image here to test its FPU: a register
  self-test (0x12F47C) expects the SH-2E's FPSCR, with only a few writable bits, and another
  (0x12F894) the invalid-operation flags after NaN arithmetic. The emulator gained both;
  before, each set P0605 and stopped the throttle.
- **Its self-checks on its own board.** Two loop-backs (AN1 at multiplexer position 2 from the
  throttle relay's output, AN2 from port F bit 4), throttle A read three times (AN19, AN9, and
  AN20 amplified four times), a heartbeat on port H bit 8. Each, unwired, set a P0605 record
  (94, 108, 141, 147) that cut the electronic throttle. The definition format gained
  `position` on `looped` for the first.
- **Its start inhibits.** With no partner on the simulated bus and a blank EEPROM, the ECM
  cuts its coils. Held in the definition's `[[sim.software.hold]]` at the state a matched key
  gives, each with the routine that sets it; the image is unchanged.

Then cranked: the engine fired, caught, and stalled within seconds, lean or rich depending on
the engine model's injector flow.

### 12. It runs: the start signal (2026-12-19)

The stall was the ECM's, not the model's. Its air model (0xFFFEA320, integrated about every
2 ms at 0x51852) estimates each cylinder's air (0xFFFEA31C), and base fuel (0xFFFEC660)
follows that estimate. The model takes its inflow from the air flow meter, except while
0xFFFED2CB bit 4 is set (0x50E8A zeroes the inflow). That bit is set while the engine stands
and is cleared (0x5130E) only once the ECM has seen a start: 0xFFFED2D6 bit 4, set at 0x4E494
from 0xFFFE9FAE bit 3, which the start check at 0x4DEA6 sets while a port input is high [O,
emulated: `sim_probe` watches and writes, `disassemble`].

A crank after key-on never set it. The meter stayed ignored, the model's estimate decayed,
and the engine leaned out and stalled. Holding the bit clear (`sim_run` `hold`
0xFFFED2CB / 0x10 / 0) it idled: that proved the cause but is no fix. Cranked straight from
reset it had started, on a reset-time exception in the same check. The engine model's
injectors had been fitted at 28 g/s to make that start work, and the idle ran at λ 0.8 with
the short-term trim pinned at −25 %.

The input is port F72C bit 4: 0x4DC48 copies it, inverted, to 0xFFFED2CB bit 7, and the start
check reads it [O]. That it is the starter circuit is [I], from what the software does with
it. So boards gained a `starter` switch, which the board sets from the engine model's starter
motor, and the definition wires it to that pin. Key on, then `sim_run` `start`: the ECM sees
the start, uses its meter, and idles. The injectors were refitted to the ECM's own trims
(15.5 g/s at the rated pressure [I]).

Two more findings on the way:

- Cranked 1 s after key-on it still stalled; at 1.5 s or later it starts. Its throttle ends a
  key-on check at about 1.3–1.5 s. `sim_open` now waits 2 s of key-on before it starts the
  engine, as a driver does, instead of cranking from the instant of reset.
- U1001 set with the vehicle's modules replayed: HCAN1's mailboxes (`sim_read` `mailboxes`)
  listen for seven messages the Armada's modules do not send. Replayed as zeros
  (`defs/messages/nissan-qx56-body.toml`), U1001 no longer sets. The VVEL module's private bus
  (HCAN0) is replayed the same way (`nissan-vvel`).

The result, `sim_open` with its defaults, then `sim_run` 90 s and `sim_obd` [O, emulated]:

| | |
|---|---|
| Start | caught within about 2 s of cranking, a few misfires first |
| Idle | about 710 rpm, λ 1.01, advance about 20°, no misfire after the first 10 s |
| Fuel system (01 03) | 02 02: closed loop on both banks |
| Trims (01 06–09) | short-term −3 % / +4 %, long-term 0 / 0 |
| Codes | stored P1606; pending P0075, P0081, P062B, P0603 (devices not yet modelled) |

### 13. Its partners and its valve timing: no code left (2026-12-19)

Each code left in step 12 came from a device the virtual car did not have. Each was found by
its fault record's report site (`find_references`, `disassemble`), then by watching what the
check reads (`sim_probe` `writes`, `stops`, `watch`) [O, emulated]:

- **P0075 / P0081** (intake valve timing solenoid circuits): the solenoids' outputs are read
  back on port J bits 6 / 7, not bits 9 / 8, which came with the 9GC4B's board. Rewired
  (`pwm_senses`), neither sets.
- **P062B** (injector driver): the direct injectors' two driver chips answer serial commands
  on SCI3. With nothing answering, every reply read 0xFF. A board device that answers fixed
  commands with fixed replies (`[[sim.board.responders]]`) stands in for them: 0x00 to 0x3F,
  0x03 to 0x2F, the plainest replies its checks pass [I: what the real chips say]. A reply
  swapped between the two commands gave P0201 and P0208, which is how the "reply comes one
  command late" order was found.
- **P1606** (VVEL module): the ECM checks the module by challenge and response, a byte in
  0x22B byte 6 whose complement it expects back in 0x22A byte 6. Message sets gained
  `answers`, so the replayed module echoes it. Holding the answer at 0 mid-idle stops the
  engine within 2 s.

With the module answering, the ECM began to steer its valve lift, and the idle hunted and
stalled at about 30 s. So the engine gained **VVEL**: `[sim.valve_lift]` (a shaft moving
toward the lift asked for at a rate, the cylinders' air scaled by lift [I]). The module's
replay now hears the ECM's 0x22B (`omit`), decodes the lift asked for (`intake_lift_target`)
and reports the lift reached (`intake_lift`) in 0x22A bytes 0–3. The lift followed within 1 %
and the codes stayed clear, but the stall stayed. It was not the lift.

The stall came from **P0011 / P0021** (intake valve timing), stored at 14 s. At that moment
the VVEL mode (0xFFFEA6F2) went from 5 to 7, a fail-safe whose lift target runs to its clamp.
Manifold pressure fell to about 20 kPa, the air model swung against the meter every 0.5 s
and the engine died. The check (0x10025E) compares the ECM's measured timing (0xFFFE9D3A,
high byte) with its calibration's 200: 100° of crank from its reference tooth to the first
cam edge after each crank gap. The simulated wheels' first edges came at 25°. Moving one
edge moved only its own window's reading. Moving a whole wheel kept the cylinder pattern, so
both wheels were turned 37.5° of cam later (offsets 82.5° / 172.5°) [I: where the real teeth
are]. Every window then reads 0xC8.

Read right, the timing changed the ECM's start fuel. After the first fires it ran λ 0.4 and
died, because the 4 L manifold [I] emptied faster than the ECM's model of it. At 8 L [I] it
stumbles once and runs.

The result, `sim_open` with its defaults, then `sim_run` 68 s with a pedal blip (25 % for
2 s at 48 s), and `sim_obd` [O, emulated]:

| | |
|---|---|
| Start | caught at once, one stumble to about 400 rpm in the first half second |
| Idle | about 710 rpm, λ 1.01, no misfire; VVEL mode 5, lift asked for 0x050D |
| Blip | up and back to idle, no misfire |
| Codes | none stored; pending P0603 only (the keep-alive memory starts blank [I]) |

`crates/patina-virtual/tests/qx56.rs` checks this: a minute of idle, the timing read right,
mode 5, no stored code.

### 14. It drives: pedal, gears and a hard stop (2026-12-19)

`sim_run` with a schedule: brake held, Drive at 10 s, brake off at 12 s, pedal 35 % at 13 s and
20 % at 40 s. It pulled away, shifted 1 → 5 and cruised at 88 km/h in closed loop. Then 80 %
pedal for 8 s and a coast: it reached 110 km/h in 4th, upshifted to 7th on the lift and coasted
locked up. A stop with half brake after that coast stalled it.

To see why, the engine model's burns gained the injector pulses that made each burn's fuel
(`sim_probe` `burns: each`, `pulses_ms`). On a vehicle session the injector pins were not
visible to any tool. Every pulse during the stop was 0.587 ms while the air rose: the ECM was
holding a minimum. Then `sim_probe` `writes` on the one-shot counters found the ECM's pulse
variable, and `writes` on that found the routine that computes it:

- the pulse, per cylinder, is 0xFFFE8D88 + 4 × cylinder, written at 0x96740 every 10 ms;
- below a minimum (396 counts here) it is raised to it and 0xFFFED3AD bit 4 is set;
- in the coast the computed pulse is about 270 counts, so the coast runs on the minimum at
  λ 0.93 (it does not cut fuel);
- in a stop that survives, the bit clears and the pulse climbs as soon as the computed pulse
  passes the minimum. Nothing else among its fuel flags changes. The "release" is only that.

So the question was why the computed pulse came late. `watch` on the ECM's air model
(0xFFFEA31C) beside the engine model's `air_mg` answered it. Through the stop the plant's air
rose 50 % and the model's 30 %, and λ passed the burn limit (1.6) before the pulse left the
minimum. Lifting off full pedal the opposite: the plant's air fell with a time constant of
about 85 ms, the model's about 160 ms, λ 0.54 and a quarter second of misfire. Both say the
plant's manifold [I] fills and empties faster than the ECM's model of it. At 12 L the stop
survived but the lift still misfired. At 16 L both are clean. What the TCU sends was not
needed for this; the coast's missing fuel cut may still be.

The result [O, emulated], one 78 s run from `sim_open`:

| | |
|---|---|
| Pull-away and cruise | 1 → 5, 88 km/h at 20 % pedal, λ 1.00, no misfire |
| 80 % pedal | about 700 mg of air a cylinder, λ 0.84, 4th to 110 km/h |
| Lift-off | upshifts to 7th, λ 0.82 for a second, no misfire |
| Coast | locked up in 7th, the injectors on their minimum, λ 0.93 |
| Stop, half brake | down through the gears to rest, lowest 494 rpm, λ at most 1.34, no misfire; idles in D at about 670 rpm |
| Stop, full brake | lowest about 310 rpm, 2 misfires: the gearbox model [I] is still in 6th at 33 km/h |
| Codes | none stored; pending P0603, P0088 (rail high, from the gentle drive) and P0087 (rail low, from the full-pedal run): the plant's rail follows a table by rpm [I], not the ECM's pump command |

`crates/patina-virtual/tests/qx56.rs` checks the drive: it never stalls, reaches 7th and
110 km/h, stops and idles, and stores no code.

### 15. Its fuel pump: the rail on the ECM's own command (2026-12-19)

The plant's rail was a pressure by engine speed [I], and the ECM wanted something else: P0088
after the gentle drive, P0087 after full pedal. The rail is now a volume balance: injections
take fuel out, strokes of a cam-driven spill-valve pump put it in. The pump's solenoid comes
from the ECM.

- **Which output.** `sim_probe` `pins` and `writes` on the ports found port A bit 12 switching
  twice a crank turn from two timer interrupts (0xD71CE drives it high, 0xD7328 low). It went
  into the board's `outputs` as pin `F726.12`, and the wiring's new `rail` key ties it to the
  pump. Twice a crank turn means four lobes on the pump's cam [D].
- **Which sense.** Taken first as "energized = delivering", the rail sat at the feed pump's
  0.4 MPa: the ECM never drove the pin, and set P0087 and P0090. So unpowered, the pump
  delivers, and the solenoid holds the spill valve open [O].
- **What it commands.** `trace_variable` and `watch` took apart the two edges. The energize
  angle is a table by a value that turned out to be engine speed, and battery voltage. The time
  to the let-go is a table by battery voltage less a PWM share. The value it looks the angle up
  by (0xFFFE822A) had first been read as a pressure target; watched beside `rpm` over a drive
  it is engine speed × a constant, at full load and in a coast alike (correction in the
  knowledge log).
- **It closes the loop anyway.** With the plant's stroke halved, the ECM let go of the
  solenoid about 10° earlier and held its idle rail at the same 3.1 MPa. Where it decides that
  is not found. The fits before showed the same thing from the other side: with the plunger's
  rise placed where the ECM's pulse could not span it (`bdc` 118–121 [I]), the ECM's let-go
  had too little range, the rail ran away to the relief valve after the start or a lift-off,
  and P0088, P0090 and P0193 followed.
- **The fit.** With the rise placed so the pulse begins on a plunger's way down and lets go in
  its rise (`bdc` 66 [I]), the ECM holds the rail at about 3 MPa at idle, 3.2 at light load,
  8–10 in a cruise and 12 at full pedal, and low in a coast. Stroke (200 mm³), rail volume
  (120 cm³) and the rest are invented [I].

The 78 s drive again [O, emulated]: no stored code, and only P0603 pending; no P0087, P0088,
P0090 or P0193. With the rail no longer at 20 MPa in the coast, its λ there is about 1.0
instead of 0.5–0.6. `qx56.rs` now checks the pending codes too.

## Scripts, and what became of them

Kept in `scripts/`; run with `python -X utf8 -I scripts/NAME.py FILE...`.

| Script | Question | Became |
|---|---|---|
| `onchip.py` | which on-chip addresses the code points at (the RAM map) | — |
| `capstats.py` | each identifier's period, length and constant bytes in a candump log | the `capture` argument of `check_board`: step 5 taken again with it |
| `dtctable.py` | where an image keeps its trouble-code table (runs of strided entries holding codes) | — (a candidate: it found both tables; a tool would put the result straight into `[sim.software.faults]`) |
| (filters of `find_references` output, inline) | each record's report sites from the report routine's calls | — (`find_references` gives the calls; a record → code → site table is what a fault-mapping tool would return) |

## Patina changes made for this bring-up

- `check_board` takes `capture`, a candump log of the real vehicle: it compares every
  identifier the run sent with the log's (period, length, the bytes that hold one value), and
  lists the log's other identifiers. `patina_core::can::read_candump` reads the log.
- `patina mcp` starts its engine as a process of its own (`patina engine`) when none answers,
  and keeps working when that engine restarts: it opens a new session with the client's own
  `initialize` and tells the client its tools may have changed. Before, it ran the engine
  inside itself, so a new build could not reach a connected AI without restarting the client,
  and a relay lost its connection when the engine behind it restarted. This is how Patina is
  attached here: `claude mcp add patina -- patina mcp --project <this project>`.
- The session journal is locked (`session.jsonl.lock`): a second engine for the same project is
  refused. Three engines on different ports had opened this project at once on the first day,
  and their events interleaved in its journal (kept as `.patina/session.jsonl.interleaved`).
- The workspace's minimum Rust is 1.89 (for the file lock), with the lints that brings applied.
- `find_references` takes `offset`: the references past its 500-per-answer limit (step 8).
- `find_references` counts tail calls (`jmp @rn` to a routine) as calls, with their arguments (step 8).
- `map_analog_inputs`: the analog-input sweep (step 10), on any rig that answers mode 01.
  Underneath, `patina_virtual::inputmap`, and analog inputs a virtual car can set and release
  (`UnpacedCar::set_analog`, `Board::set_analog`), taking the engine's sensor off the input
  while set.
- `[sim.board.mux]` names the inputs behind the multiplexer (`channels`); the others read
  their own value whatever its pins select (step 10). The 9GC4B's: AN3 and AN15.
- `looped` takes `position`: a loop-back behind the multiplexer at one position (step 11).
- The engine model's fuel rail (`[sim.rail]`, the `rail_mpa` sensor quantity) and direct
  injectors metered by its pressure (step 11).
- The SH-2E's FPSCR (its few writable bits) and the FPU's invalid-operation and divide-by-zero
  flags in the emulator (step 11).
- A board's `starter` switch follows the engine model's starter (step 12).
- `sim_open` starts the engine after 2 s of key-on, not from reset (step 12).
- `[[sim.board.responders]]`: chips on a serial channel that answer fixed commands (step 13).
- Message sets' `answers`: a replayed module answers a controller's challenge; a replay node
  hears the set's messages it omits and gives their signals to the vehicle (step 13).
- `[sim.valve_lift]` and the canonical signals `intake_lift_target` / `intake_lift`: the
  engine's intake valve lift, commanded over the bus (step 13).
- The engine model's burns carry the injector pulses that made their fuel (`pulses_ms`),
  shown by `sim_probe` `burns: each` (step 14).
- The engine model's fuel rail is a volume balance with a cam-driven spill-valve pump
  (`[sim.rail]` `pump`), its solenoid wired to a controller output (`[sim.wiring]` `rail`);
  `pump_share` shows what each stroke delivered (step 15).
