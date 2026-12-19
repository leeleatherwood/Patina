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
| 6. It runs the engine in the virtual car | definitions, then sessions (`sim_open`, `sim_run`, `sim_obd`) | in its vehicle; reads the crank; nothing fires yet |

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

## Scripts, and what became of them

Kept in `scripts/`; run with `python -X utf8 -I scripts/NAME.py FILE...`.

| Script | Question | Became |
|---|---|---|
| `onchip.py` | which on-chip addresses the code points at (the RAM map) | — |
| `capstats.py` | each identifier's period, length and constant bytes in a candump log | the `capture` argument of `check_board`: step 5 taken again with it |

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
