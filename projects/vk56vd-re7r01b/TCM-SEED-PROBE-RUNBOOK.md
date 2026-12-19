# RE7R01B TCM seed probe — runbook for the laptop agent

Hand this to the agent on the laptop that has the CANable connected to the truck. It is a
**read-only** diagnostic probe of the transmission controller on a 2011 Infiniti QX56 (VK56VD /
RE7R01B 7-speed). The goal is to learn **whether the TCM's ROM can be read via security access**
— nothing in this runbook reads, writes, or erases flash. It passively logs a power-on cycle,
then enters diagnostic sessions and requests a security *seed*. Nothing it does changes the
vehicle.

The owner has authorized this on their own vehicle.

---

## Hard safety rules — read before doing anything

- **Key ON, engine OFF, vehicle parked.** Do not probe a running or moving vehicle.
- **Run only the two commands in "Steps" below.** Nothing else.
- **Never send a security key** (`27 02` / `27 82`). This probe requests a *seed only*. Do not
  add a key step, do not "try" a key. A wrong key can start a lockout/delay timer on the module.
- **Never run any write, erase, or flash operation**: not `flash read`, `flash memory`,
  `flash write`, `flash recover`, not `prepare_write` / `write_controller`, not any
  routineControl / erase / program service. None of these are part of this task.
- **If anything asks to write or flash, or shows a confirmation to change the controller —
  STOP.** Do not confirm it. Unplugging is safe. Report what you saw.
- **One clean run is enough.** Do not repeatedly poke the live truck.

## Why it is safe (you can verify this)

- Patina opens every CAN channel **listen-only** unless the URI contains `mode=normal`. Step 1
  (`identify`) is listen-only and physically cannot transmit.
- `flash probe` sends only three services: `10` (enter a diagnostic session), `23` (read
  memory — which this TCM refuses anyway), and `27 01` / `27 81` (request a security seed). It
  issues **no** write/erase/program service and **never** sends a key. A bug can only garble the
  arguments to those three services; it cannot emit an erase command the code never calls.
- Erasing this chip's flash requires either an explicit reprogramming sequence (not run here) or
  the chip's hardware boot mode (physical pins, not reachable over the OBD/CAN connection).

## Prerequisites

1. **The Patina repo on the laptop, up to date.** The `flash probe` command must be the version
   that also sends `27` (added 2026-12-19). You will know it is current if the probe's output
   shows `27 01 -> ...` and `27 81 -> ...` columns per session. **If it shows only
   `read 23 -> ...` with no `27` columns, the code is stale** — `git pull` and rebuild before
   probing.
2. **CANable 2.0 on its stock firmware**, plugged into the OBD-II port. Bus is HS-CAN,
   500 kbit/s. (The stock CANable firmware cannot open listen-only, so every URI below uses
   `?mode=normal`; that is expected and still sends only the read-only services above.)
3. **Find the COM port.** Windows Device Manager → Ports (COM & LPT), or it is the new `COMx`
   that appears when the CANable is plugged in. Replace `COM3` in the commands with the real
   port.

## What is already known (from an earlier probe — do not re-derive)

- The TCM answers at request id `7E1` / response id `7E9`.
- It enters diagnostic sessions **C0, 81, 85, 86** (86 only reachable from 85; C0 only as the
  very first request after a reset).
- It **refuses service `23` (read memory) in every session** — so the ROM does not come out that
  way. That is settled; this probe is not about `23`.
- **Unknown, and the whole point of this probe:** does it offer security access (`27`), in which
  session, and what does the seed look like.

## Steps

### 1. Listen-only sanity check (cannot transmit)

```powershell
cargo run -p patina-cli -- identify "slcan:COM3?mode=normal"
```

Confirm the bus comes up and the module list includes the transmission controller (around
`7E9` / `7E1`). If the TCM is not listed, stop and recheck the cable and COM port — do not
continue.

### 2. Capture a power-on cycle (listen-only — cannot transmit)

A passive log across a key-off → key-on cycle. `monitor` only receives; it never sends a frame,
so this is the safest possible connection.

Start it with the key **OFF**, then turn the key **ON** (engine off is fine):

```powershell
cargo run -p patina-cli -- monitor "slcan:COM3?mode=normal" --log projects\vk56vd-re7r01b\captures\power-on-1.mf4
```

Let it run ~30 s after key-on, to catch the modules waking up, then stop it (Ctrl-C). It saves
an MDF4 log at that path.

What to expect, honestly: a routine power-up most likely does **not** contain a `27` seed/key
exchange — security access is a diagnostic-tool interaction, not normal runtime traffic between
the ECM and TCM. So this capture is for (a) ruling in or out any authentication exchange at
power-on, (b) the TCM's normal message map (IDs, periods, payloads), and (c) the fact that the
TCM's session `C0` is only reachable as the first request after a reset — so how it behaves right
after power-on matters for the probe. It is not expected to hand us the key, but it is free and
read-only, so capture it.

### 3. The seed probe (read-only)

```powershell
cargo run -p patina-cli -- flash probe "slcan:COM3?mode=normal" --module 7E9
```

Let it run to the end. It steps through diagnostic sessions and, for each one it enters, prints
the `23` read result and the `27 01` / `27 81` answers. A few seconds total.

### 4. Save the probe output

Save the entire console output of Step 3 (including the header lines) to:

```
projects/vk56vd-re7r01b/captures/tcm-security-1.txt
```

Create the `captures/` folder if it does not exist. Keep the whole transcript verbatim. (The
power-on log from Step 2 is already saved as `captures/power-on-1.mf4`.)

## How to read the result, and what to report back

For each session the probe prints `27 01 -> ...` and `27 81 -> ...`. Classify what came back:

| TCM answer to `27 01` / `27 81` | Meaning |
|---|---|
| A **seed** (e.g. 4 or 6 bytes) to **`27 81`** in some session | The Nissan boot-loader door — the path reachable with what we have. Note the session and seed length. |
| A **seed** to **`27 01`** only | UDS security access; the key may be proprietary. Note session and seed length. |
| `12` / `11` / `7F` in every session | `27` is not offered on any reachable session — likely boot-loader-only. |
| `33`, or a growing delay | Security is present but already throttled. Note it and stop. |
| `-` (no answer) | `27` is not handled on that session. |

**Report back to the main session:**

1. Whether any session returned a **seed**, and to which sub-function (`27 01` or `27 81`).
2. The **seed length** in bytes and **which session** it came from.
3. The saved probe transcript (paste it, or give the path `projects/vk56vd-re7r01b/captures/tcm-security-1.txt`).
4. From the power-on log (Step 2): whether anything looked like an **authentication exchange** at
   key-on (an unusual request/response pair beyond the normal periodic powertrain messages), and
   the log path `projects/vk56vd-re7r01b/captures/power-on-1.mf4`.

**Do not** attempt to compute or send a key — turning a seed into a key is the next step and it
happens off the vehicle, not here.

## Do not (summary)

- Do not send `27 02` / `27 82` (a key).
- Do not run any read/write/erase/flash command beyond the probe in Step 2.
- Do not confirm any prompt that would write to or reprogram the controller.
- Do not probe repeatedly — one clean run, then stop and report.
