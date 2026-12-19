# RE7R01B TCM one-shot unlock probe — runbook for the laptop agent

Hand this to the agent on the laptop with the CANable connected to the truck. It follows the
read-only seed probe (`TCM-SEED-PROBE-RUNBOOK.md`), which already found that the TCM offers
security access (`27 81`) a **4-byte seed in session 85**. This runbook takes the one next step
the owner has authorized: send **exactly one** security-access key and see whether the TCM's
boot loader unlocks (its key slots are factory-erased) or rejects the key (a slot is programmed).

The owner has authorized this on their own vehicle. This is **not a flash** — nothing here
writes, erases, or programs. It sends at most one key, then only reads.

---

## Why one key is bounded risk, not a brick (this was verified, not assumed)

We ran the VK56DE ECM's **real NCS loader firmware** in Patina's emulator and watched what a wrong
`27 82` key does (see `notes/KNOWLEDGE.md` §2d, examples `loader_sids.rs` / `loader_key.rs`):

- **Erased key slots** (the loader is meant to be reflashed) accept **any** key → `67 82`. The one
  key unlocks it. This is the good outcome.
- **Programmed slot**: the first wrong key returns `7F 27 35` (invalidKey); after that the `27`
  service latches to `7F 27 22` and refuses more seeds/keys — but `10 85` still answers `50 85`.
  **The module stays alive. Nothing is written or erased.** It is a volatile security-access
  lockout that a **key/ignition cycle clears**.

The only thing we cannot verify without the ROM is whether the TCM's Jatco firmware keeps a
*non-volatile* attempt counter (the ECM loader has none). That residual unknown is why the rule
is **exactly one key, ever — then stop, whatever happens.** One key cannot trip a counter that
needs several tries.

## Hard safety rules — read before doing anything

- **Key ON, engine OFF, vehicle parked.**
- **Run the command with `--confirm one-key` at most ONCE.** One clean run. Do **not** repeat it,
  do **not** "try another key." If you need to re-run, run it **without** `--confirm` (that sends
  no key).
- **If the key is rejected (`35` / `invalidKey`, or the probe says "did not unlock"): STOP.** Do
  not run it again. Cycle the ignition (key off, wait ~10 s, key on) before anything else.
- **Never run any write/erase/flash command**: not `flash write`, `flash recover`, `flash memory`
  (read) is only suggested *by the probe itself* if `23` answered — see below. No
  `prepare_write` / `write_controller`, no routineControl erase/program.
- **If anything shows a confirmation to change or reprogram the controller — STOP.** Do not
  confirm. Unplugging is safe. Report what you saw.

## Prerequisites

1. **Patina up to date on the laptop.** The `flash unlock-probe` verb was added 2026-12-19.
   Confirm it exists:
   ```powershell
   cargo run -p patina-cli -- flash unlock-probe
   ```
   If that prints a usage error naming `unlock-probe`, you are current. If it says
   `flash unlock-probe: read, memory, probe, ...` is unknown, `git pull` and rebuild first.
2. **CANable 2.0 on stock firmware**, in the OBD-II port, HS-CAN 500 kbit/s. Stock firmware
   cannot open listen-only, so the URI uses `?mode=normal` (expected).
3. **COM port**: Device Manager → Ports (COM & LPT). Replace `COM3` below with the real port.

## Steps

### 1. Dry run — seed only, no key (read-only, repeatable)

```powershell
cargo run -p patina-cli -- flash unlock-probe "slcan:COM3?mode=normal" --module 7E9
```

This enters session 85 and requests a seed. It sends **no key**. Confirm it prints
`10 85 ... -> ... (positive)` and `27 81 ... -> ... (positive)` with a 4-byte seed. If the seed
does not come back, stop and recheck the cable/port — do not go to step 2.

### 2. The one-shot — sends exactly one key

Run this **once**:

```powershell
cargo run -p patina-cli -- flash unlock-probe "slcan:COM3?mode=normal" --module 7E9 --confirm one-key
```

It enters session 85, requests a seed, sends **one** `27 82 00 00 00 00`, and stops. One of:

| What the probe prints | Meaning | What to do |
|---|---|---|
| `27 82 ... -> ... (positive)` then **UNLOCKED** and a read-service list | Key slots are **erased** — the loader unlocked. | Read the read-service lines (next section). Do **not** re-run. |
| `27 82 ... -> 7F .. 35` then **PROGRAMMED (invalidKey)** | A slot is programmed — wrong key, as expected for a locked unit. **No harm done.** | **Stop.** Cycle the ignition. Report. The CAN unlock needs the real key, which we cannot compute. |
| `did not unlock` (any other code) | Key not accepted. | **Stop.** Cycle the ignition. Report the exact code. |

### 3. Save the output

Save the entire console output of step 2 (verbatim, including the header) to:

```
projects/vk56vd-re7r01b/captures/tcm-unlock-1.txt
```

## If it UNLOCKED: reading the read-service probe

When the loader unlocks, the probe immediately tests, **read-only**, which read services the
unlocked loader offers, and prints a line for each:

```
    23 readMemoryByAddress     -> ...
    BD fast-dump               -> ...
    34 80 requestDownload      -> ...
    BF 00 RAMjumpCheck         -> ...
```

- **`23 ... -> ... (positive)` is the jackpot**: the unlocked TCM loader reads memory directly.
  The ROM can then be dumped with `patina flash memory` — but **do not do that in this run.**
  Report the positive `23`, save the transcript, and stop. The dump is the next planned step and
  it will be driven from the main session with a proper backup/size.
- `23 ... -> 7F .. 11` means the loader has no direct read even unlocked (like the ECM's loader).
  Then the read path is a kernel upload, which this CAN loader lacks — report it; that is still a
  real, useful finding.
- `34 80 -> ... (positive)` is expected (requestDownload exists); by itself it is a write-side
  service, not a read. `BD` / `BF` are usually `7F .. 11` here.

## Report back to the main session

1. Did the key **unlock** (`67 82`/positive) or get **rejected** (`35` / other)?
2. If unlocked: the four read-service results verbatim, above all whether **`23` was positive**.
3. The saved transcript path `projects/vk56vd-re7r01b/captures/tcm-unlock-1.txt`.
4. Confirm you ran the `--confirm one-key` form **exactly once**.

## Do not (summary)

- Do not run `--confirm one-key` more than once. One key, ever.
- Do not send a second or different key, by hand or otherwise.
- Do not run any write/erase/flash, and do not dump memory in this run even if `23` is positive.
- Do not confirm any prompt that would write to or reprogram the controller.
- If the key is rejected, cycle the ignition and stop — do not retry.
