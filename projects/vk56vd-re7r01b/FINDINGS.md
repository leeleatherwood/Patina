# VK56VD / RE7R01B findings

What has been learned about a stock 2011 Infiniti QX56 (VK56VD 5.6 V8, Nissan's 7-speed
RE7R01B / Jatco JR711E) on the bench and from its live bus, with grades: [O] observed,
[I] inferred, [W] web-unverified.

Connection throughout: a CANable 2.0 on its stock firmware, `slcan:COM3?mode=normal`,
HS-CAN at 500 kbit/s, key on and engine stopped. Every read below erases and writes nothing.

> The bus log and the diagnostic transcripts are in `captures/`, the ECM image in `images/`:
> both published with the repository. Only the working notes stay in `notes/` (gitignored,
> local only). This file is the summary.

## State

| | Result |
|---|---|
| ECM ROM | **Read in full** — 1.5 MB, every checksum Patina can find holds. First real controller Patina has read. |
| TCM ROM | **Not read** — the TCM refuses the ECM's memory read in every session it exposes; its dump path needs a reference not yet in hand (see [TCM](#tcm-re7r01b--jatco-jr711e)). |
| ECM/TCM write | Never attempted. Patina has written to no real controller, and has no write support for either. |

## Diagnostic bus, key on

- [O] 48 CAN ids, all 11-bit. The powertrain frames match `defs/messages/nissan-legacy-pt`
  as far as a standing vehicle shows: 0x160/174/176/177/180/182/1F9 at ~10 ms, 0x560 at 100 ms,
  with rolling counters, the pedal and its complement, and equal demand torque in 0x160 and 0x180.
- [O] 0x174 B3 = `AA` in park (the 5-speed definition takes park/neutral as 0; `nissan-tcu-re7r01b`
  now sends 0xA); 0x177 is 8 bytes, 0x160 is 7.
- [O] 0x560 is 3 bytes: byte 0 `2B` (−7 °C as the 5-speed's fluid temperature; not checked
  against a thermometer), then a page and its byte. Pages 0x10–0x15 spell the TCM's calibration id
  `GH0572`, 0x16–0x17 its CVN `02DB`; 0x70–0x73 are zero.
- [O] With the engine stopped, 0x160 and 0x180 decode as 234 Nm demanded and 201.5 Nm actual:
  [I] the 5-speed's torque scaling (or its offset) is not yet right for this ECM.
- Not yet characterised (engine was off): shaft speeds, forward gear codes, torque-cut handshake.
- [O] A 60 s power-on capture (key off → on, `captures/power-on-1.mf4`, 2026-12-19): 75k frames,
  57 ids. **No `27` seed/key exchange at key-on** — security access is a diagnostic-tool
  interaction, not runtime traffic. The one non-periodic exchange is a diagnostic session-enter:
  `10 81` on 71D–71F answered `50 81` on 72D–72F, a short burst as the modules wake.

## Modules (OBD-II, mode 09)

| Module | Address | Reports |
|---|---|---|
| ECM | `7E0` / `7E8` | calibration ids `11LS2E`, `GH0572`, `V1LA1A`; CVNs `1014680A`, `000002DB`; name `ECM-EngineControl` |
| TCM | `7E1` / `7E9` | answers on the bus, but refuses mode 09 (`7F 09 11`) |

- [O] The ECM reports all three ids, including the TCM's `GH0572` (matching its 0x560 broadcast).
- [I] `11LS2E` is the ECM's own software; `V1LA1A` is probably the VVEL (valve-lift) control module.

## ECM (VK56VD, software 11LS2E)

### Read method

- [O] The ECM accepts the Armada ECM's Nissan boot-loader read unchanged: diagnostic sessions
  `10 C0` then `10 FB`, then `23` reads with a 4-byte address and 2-byte length on `7E0`/`7E8`.
  **No security access.**
- [O] Reset vectors at 0x0: start `0x00002614`, stack `0xFFFF7FFC`, stored twice (the Armada's
  start is `0x00002470`). [I] An SH-family reset vector table — same layout, so the same processor
  family and Patina's SH-2 analysis tools apply.

### Image

- [O] Whole image 0x180000 bytes (1.5 MB), `images/ecm-11LS2E.bin`. SHA-256
  `40fc34f72bbc1cfd6c4d790a5931500747fe38fcb0c202f1fd4a217d61673ad3`.
- [O] `SH705927N` at 0x50D2 and 0x27786 (the Armada's 9GC4B reads `SH705828`), `LOADER80` at 0x50B4.
  [I] A Renesas/Hitachi **SH7059**, 1.5 MB flash, 0x0–0x17FFFF.
- [O] `11LS2E` at 0x8204 (the mode-09 calibration id).
- [O] Checksums, all holding — same kinds and places as the 9GC4B's:

  | Kind | Range | Stored at |
  |---|---|---|
  | sum32 + xor32 | 0x2040C–0x22B98 | 0x20404 / 0x20408 |
  | sum32 + xor32 | 0x8200–0x180000 (word at 0x20000 left out) | 0x993C / 0x992C |
  | sum16 | 0x8200–0x1FFFF | 0x8200 |
  | sum16 | 0x20000–0x17FFFF | 0x20000 |

  Not covered by any sum: the boot area 0x0–0x81FF.
- [O] Program ends ~0x15CB00 (blank FF after), but for the boot start magic `4E4855F9` near the
  very end of flash (~0x17FF84), as on the 9GC4B.

### Integrity of the read

The read was taken in 4 KB pieces; the last bytes of each piece were requested a second time and
had to match before the piece was kept, so a late or shifted answer could not go unnoticed. A
32 KB read of the emulated ECM, interrupted and resumed, reproduced the ROM image exactly.

## TCM (RE7R01B / Jatco JR711E)

- [W] Hardware reported by a parts seller as Hitachi `ETC94-110N` (maktrans.net); unconfirmed.
- [O] The TCM enters diagnostic sessions **81, 85, 86** (86 only from 85), and **C0** (only as the
  first request after reset). It was mapped with `patina flash probe --module 7E9`.
- [O] Service `23` (ReadMemoryByAddress, the ECM's dump mechanism) is refused in **every** session:

  | Session | Answer to `23` |
  |---|---|
  | C0 | code 12 (bad format) |
  | 81 | code 7F (not supported in this session) |
  | 85 | code 11 (not supported) |
  | 86 | code 7F (not supported in this session) |

  Tried 4/3/2-byte addresses with 1/2-byte lengths, plain and with a UDS addressAndLengthFormat
  byte. None read.
- [O] Security access (service `27`), probed read-only on 2026-12-19 (`patina flash probe
  --module 7E9`, seed requested only, **no key ever sent**): offered in **session 85 alone**.
  There `27 81` (the Nissan loader-style request-seed) returns a 6-byte reply `67 81` + a
  **4-byte seed** (`8A C9 99 AE`, one sample), and `27 01` (UDS) answers code 12
  (sub-function/format). In sessions 81, 86 and C0 both `27 01` and `27 81` answer code 11
  (service not supported). No session answered `33` (security denied) or imposed a delay.
  Transcript: `captures/tcm-security-1.txt`.
- [I] So the TCM does not expose the Nissan ECM's memory read on any session reachable without
  security access; its ROM comes out only via an **upload** (34–37) or **boot-loader entry**,
  both gated by that service-27 access. The `27 81` / session-85 / 4-byte-seed shape is exactly
  what the Nissan NCS loader (`vendors/patina-nissan/src/ncs.rs`, which drives the VK56DE ECM)
  expects, so the TCM most likely speaks that loader. That loader accepts **any** key in `27 82`
  while its key slots are factory-erased (`W = 0xFFFF`) and punishes a wrong key with a lockout
  only when a slot is programmed — and whether *this* TCM's slots are erased cannot be known
  without reading it (its image is the thing we are after), so a blind `27 82` is unsafe. Patina's
  emulator settled the risk first (running the VK56DE ECM's real loader firmware): a wrong key is a
  volatile security lockout a key cycle clears, not a brick, and one key cannot trip any attempt
  counter — so a single, self-stopping attempt was built as `patina flash unlock-probe ... --confirm
  one-key` and tested on the truck.
- [O] **One-shot key on the truck, 2026-12-19: the slots are PROGRAMMED.** `flash unlock-probe
  --module 7E9 --confirm one-key` entered session 85, took a 4-byte seed, and the single
  `27 82 00 00 00 00` returned `7F 27 35` (invalidKey); the probe stopped, no second key. So this
  unit is not an erased-slot freebie — the CAN unlock needs its real key, which cannot be computed
  without the ROM, and the **CAN-over-security-access read path is closed** for this TCM. Module
  unharmed; `27` stays locked until an ignition cycle. Transcript `captures/tcm-unlock-1.txt`.
  What is left to read it: a reference image or commercial-tool trace, an off-car read, or K-line
  if this CAN-era TCM has it (probably not).

## Published

`images/ecm-11LS2E.bin` (the ECM ROM) and the files in `captures/` (the candump log `key-on-1.*`,
the power-on log `power-on-1.mf4`, and the request/response transcripts, including the TCM
security probe `tcm-security-1.txt` and the one-shot unlock attempt `tcm-unlock-1.txt`) are in the
repository, and so on GitHub.

## Patina capabilities built for this work

All committed to the Patina repository, with tests and docs:

- `patina identify <URI>` — list a bus's modules and the software each reports.
- `patina flash memory <URI> --controller <ID>` — read a span of a controller Patina has no
  definition for, through a known family's method, without assuming its software. `--out` reads a
  long, **resumable** stretch into a file (re-read and checked per 4 KB); `--module` aims it at
  another module; `--param` reshapes the request (`read_address_bytes`, `read_length_bytes`,
  `read_alfid`, `read_sessions`).
- `patina flash probe <URI> --module <ID>` — map a module's diagnostic sessions and whether it
  reads in each.
- MCP `read_memory` (vehicle tier) with the same options.
- The Nissan `nissan-ncs-can` read is now configurable for other modules, request formats and
  session sequences.

## Next steps

1. **ECM** — name its tables and enhanced data against the 9GC4B's work; it is an SH7059, close kin
   to the SH7058 Patina already analyses.
   - Reference for table names: **[Pytrex/NissanDefinitions](https://github.com/Pytrex/NissanDefinitions)**
     [W], RomRaider engine-ECU definitions for SH7055/SH7058 Nissan/Infiniti ECMs (~2001–2010),
     from an official Nissan/Renault A2L: ~221 named tables, scaling, full DTC lists. Closest
     sibling is `QX56/7S875.xml` (2004 QX56, VK56**DE**, 5AT, SH7055) plus the Armada/Titan VK56
     defs. Use for table *names and structure*, not addresses: ours is newer and direct-injected
     (VK56VD, 11LS2E, SH7059), so injection/timing maps won't line up one-for-one. **Before any
     names or scaling enter `defs/`**, check the repo's license (no LICENSE file seen) and grade
     honestly — [W], or [M] only where traced to the A2L itself.
2. **TCM** — obtain a RE7R01B / ETC94-110N image, or a Consult-III / commercial-tool trace, to learn
   its read protocol (likely security access + an upload service), then add it to Patina as a flash
   method or `[flash.params]` the same way. This is off-vehicle work; blind probing on the truck is
   a dead end and a risk.
