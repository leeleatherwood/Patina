# Drive capture — the ECM↔TCM exchange on the move

The one thing a key-on log can't give, and the real unlock for running the RE7R01B behind the
VK56DE in the simulator: the **dynamic** ECM↔TCM conversation — forward gear codes, shaft
speeds, and the torque-cut handshake during a shift. [`FINDINGS.md`](FINDINGS.md) lists exactly
these three as "not yet characterised (engine was off)".

This does **not** need either ROM. It needs the bus, idling and through every gear.

## What we already know, and its grade

The frame decode below comes from the AllDogs VQ40DE work (`notes/KNOWLEDGE.md` §2), taken on a
Frontier ECM. It is **[I] for this truck** — expected to hold for the VK56VD but unconfirmed.
The QX56's standing-still frames already matched the `nissan-legacy-pt` layout [O]. **The point
of this capture is to raise these from [I] to [O] on the VK56VD / RE7R01B, and to measure what
is still unknown** (the per-gear ratios, the shift sequence).

| Id | Dir | Period | What to confirm on the move |
|---|---|---|---|
| `0x160` | ECM→TCM | ~10 ms | pedal + complement, rpm (7 B on this truck [O]) |
| `0x180` | ECM→TCM | ~10 ms | rpm; **demand vs. actual torque** (12-bit raw·5−4000, 0.1 Nm); 10-bit pedal; counter. The **demand dip = the torque cut** |
| `0x182` | ECM→TCM | ~10 ms | (role not yet decoded) |
| `0x1F9` | ECM→TCM | ~10 ms | rpm |
| `0x174` | TCM→ECM | ~10 ms | **B3 low nibble = engaged gear, high nibble = target gear** (equal = no shift); B4[3:0] counter. Was `AA` in park [O]; confirm 1–7 and P/R/N codes |
| `0x176` | TCM→ECM | ~10 ms | **B0:B1 output-shaft speed, B2:B3 turbine speed**; B6[3:0] counter. Turbine/output at steady state = **the gear ratio** |
| `0x177` | TCM→ECM | ~10 ms | **B4 = torque-reduction level on upshift** (ECM retards spark, B4/256 of net torque); B5[6:3] = shift type, 0xF = none (8 B on this truck [O]) |
| `0x560` | TCM→ECM | 100 ms | B0 ATF temp (°C + 50) [I]; pages 0x10–0x17 = cal id + CVN (`GH0572` / `02DB` [O]) |

No checksums on the TCM→ECM frames [O]. Loss of `0x174`/`0x176`/`0x177` → U1001; loss of
`0x560` → U0101 [O].

## Setup

- **CANable 2.0, HS-CAN, 500 kbit/s, engine running.** Confirm the COM port first (`patina
  identify`); it may not be COM3.
- Listen with Patina's monitor, logging to MDF 4 (decoded signals + raw frames, from the moment
  each is seen):

```powershell
cargo run -p patina-cli -- monitor "slcan:COM3?mode=normal" --log captures/drive-1.mf4
```

- The CANable's stock firmware **cannot listen silently** — it link-level ACKs while open, which
  is why the URI needs `?mode=normal`. Patina itself sends **no application frames** while
  monitoring; it only observes. (See [Monitor a CAN bus](../../site/src/howto/monitor-can.md).)
- Load the project's definitions so `nissan-legacy-pt` / `nissan-tcu-re7r01b` decode the signals
  into the log.
- **Two people.** One drives; one runs the laptop and keeps a written time-log of events ("t≈12 s
  shifted to 3rd", "t≈40 s kickdown"). Do it where it is safe to run through the gears. Never
  work the laptop while driving.

## The drive, phase by phase

Keep it one continuous log; note the clock time of each event so the MDF 4 timestamps line up.

0. **Idle in Park, ~15 s.** Baseline with the engine *running* (the key-on log had it off):
   `0x174` gear nibbles at rest, `0x176` speeds ≈ 0, `0x560` ATF temp cold. Confirms the torque
   values decode sanely once the engine is actually turning.
1. **Selector sweep, foot on brake:** P → R → N → D (and into manual/DS if fitted), pausing a few
   seconds each. → the `0x174` codes for each position (confirm park/neutral, reverse, drive).
2. **Gentle accelerate through all 7 forward gears**, light throttle, let it upshift on its own
   1→2→…→7. **This is the core.** Each upshift should show, together: `0x174` target nibble
   leading the engaged nibble, `0x177` shift-type + torque-reduction level, the `0x180` demand-
   torque dip (the cut), and the `0x176` turbine/output step. → the **shift handshake sequence**.
3. **Steady cruise, hold each gear** a few seconds (manual mode if available, else steady
   throttle on the level). → clean per-gear `0x176` turbine÷output = **the actual gear ratios**,
   to replace the invented `re7r01b` ratios [I]→[O].
4. **Downshifts:** a gentle coast-down through the gears, then one **kickdown** (WOT at ~40 mph).
   → downshift shift-type codes and any torque handling on the way down.
5. **Optional, if safe:** one or two near-WOT upshifts → the maximum `0x177` torque-reduction
   levels under real load.

## What comes out of it

- **Gear ratios** per gear (`0x176`), measured not invented → correct `defs/` for `re7r01b` [O].
- **Gear-code table** (`0x174` nibble → gear) confirmed for 1–7 and P/R/N [O].
- **The torque-cut handshake** — the timing of `0x174` target≠engaged, `0x177` reduction level,
  and the `0x180` demand dip — i.e. the shift sequence the behavioural TCU must reproduce.
- **Shift-type codes** (`0x177` B5[6:3]).
- **ATF temp scaling** (`0x560` B0) checked against a real reading.
- Confirmation (or correction) of the whole `nissan-legacy-pt` powertrain decode on the VK56VD.

## Files

Save the raw log as `captures/drive-1.mf4` (published with the repo); if a text tool is wanted,
also keep a candump `captures/drive-1.log` (pass a non-`.mf4` `--log` name). Add a row to
[`captures/README.md`](captures/README.md) and fold the results into `FINDINGS.md`. Working
notes and the event time-log stay in `notes/` (local only).

## A reference to compare against

Patina can play the simulated version of this same drive for side-by-side decode, no hardware:

```powershell
cargo run -p patina-cli -- monitor drive:jr913e
```

(The `jr913e` scenario is the Armada 5-speed; it shows what the decoded frames *should* look
like structurally. The `re7r01b` 7-speed is what the real capture will let us build and check.)
