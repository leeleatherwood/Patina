# Getting the RE7R01B TCM ROM — plan

The TCM (RE7R01B / Jatco JR711E [W], reportedly Hitachi `ETC94-110N` [W]) on the stock 2011
QX56 has **not** been read. It refuses the ECM's boot-loader dump (service `23`) in every
session it exposes, so its image must come out another way. See
[`FINDINGS.md`](FINDINGS.md#tcm-re7r01b--jatco-jr711e) for the full probe result.

**The transmission does not come apart in this plan.** Every step is over the OBD connector,
non-invasively, with the unit bolted in the truck. Grades: [O] observed, [I] inferred,
[W] web-unverified.

## What we already know, and what the next test asks

The first probe (`patina flash probe --module 7E9`) mapped the TCM's sessions and tried a
memory read (`23`) in each:

| Session | Answer to `23` | Meaning |
|---|---|---|
| C0 | code 12 | bad format |
| 81 | code 7F | not supported in this session |
| 85 | code 11 | not supported |
| 86 | code 7F | not supported in this session |

None answered `33` (security denied). So **security access does not gate service `23` here** —
`23` is simply absent. That rules out "unlock, then dump with the read we already have." The
TCM's image therefore comes out via **requestUpload (`35`)** or **boot-loader entry**, and
either of those is gated behind **security access (`27`)**.

**So the open question tomorrow is narrow and safe to ask:** *does the TCM offer security
access (`27`) at all, in which session, and what does its seed look like?* Answering it costs
nothing and changes nothing — requesting a seed does not unlock anything and does not write.
It tells us exactly what we then have to find off-vehicle (the key algorithm), instead of
guessing.

## Safety rules for the bench session (read them first)

- **Key on, engine off.** The TCM is not mid-drive; a dropped frame or a session change can't
  upset a moving truck.
- **Request the seed only (`27 01` / `27 81`). Never send a key (`27 02` / `27 82`).** A wrong
  key is what starts a lockout / delay timer. We are only knocking on the door, not trying it.
- **No `34` (requestDownload) and no `36`/`37`.** Those are the write direction. Nothing in
  this plan writes.
- Stop at the first sign the TCM stops answering the ECM (watch for U0101 on the bus) and
  re-key.
- This is the owner's own truck, over its OBD port; it is still an outward action. Run only the
  commands below, in order.

## Step 0 — today, so tomorrow is pure bench time

There is **no command today** that asks a module for a security seed for probing — `flash
probe` tries `10` then `23` only. The seed request has to be added. It is a small, read-only
extension of the existing probe:

> In `probe_sessions` (`crates/patina-cli/src/commands/flash.rs`), for each session the module
> enters, after the `23` attempt also send `27 01` and `27 81` (the UDS and the Nissan
> loader-style request-seed sub-functions) and print the answer — a seed (with its length) or
> the negative code. Reads nothing from memory, sends no key. The mechanics already exist:
> `patina_obd::Obd::request` sends any service, and `ncs.rs` already does a `27 81` seed
> exchange for the ECM loader.

Decision: **build this extension today** (a `patina flash probe` that also reports the seed),
test it against a module in the simulator, commit it. Then the commands below are real.

## Step 1 — tomorrow, at the truck

Connection as before: CANable 2.0 on its stock firmware, HS-CAN 500 kbit/s, key on, engine
off. **Confirm the COM port first** (it may not be COM3 tomorrow); `patina identify` lists the
bus and names the modules.

```powershell
cargo run -p patina-cli -- identify "slcan:COM3?mode=normal"
```

Then the seed probe (the Step 0 build), aimed at the TCM at `7E9`:

```powershell
cargo run -p patina-cli -- flash probe "slcan:COM3?mode=normal" --module 7E9
```

Save the full transcript into `captures/` as `tcm-security-1.txt`, the same way the earlier
probes were kept.

## Step 2 — read the answer

| What the TCM returns to `27 01` / `27 81` | What it means | Next |
|---|---|---|
| A **seed** (e.g. 4 or 6 bytes) in some session | Security access is the door; we know the seed length and which session | Hunt the **key algorithm** for that seed off-vehicle (Step 3). Do **not** send a key blind. |
| Code **12 / 11 / 7F** in every session | `27` is not offered on any reachable session | The read is boot-loader-only; it needs a reference image or a tool trace to learn the entry (Step 3), not more probing. |
| Code **33** / a delay | Security is present but already throttled | Stop; note it; it still confirms the door. |
| No answer (`-`) | `27` not handled on that session | Treat as "not offered" for that session. |

Either way the probe is done after this: it has told us whether the door is `27` + upload, or
the boot loader, and we stop probing the live truck.

## Step 3 — off-vehicle, to turn a seed into a dump

Whatever Step 2 shows, the live truck has given all it safely can. The rest is reference work,
no truck involved:

1. **A Consult-III / Consult-III Plus or NERS trace** of a RE7R01B (or any Jatco JR711E /
   Nissan 7AT TCM) read or reprogram, captured as a candump. One trace reveals the session
   sequence, the `27` **seed→key** pair, and the `35`/upload framing. This is the single most
   valuable thing to get hold of.
2. **A raw `ETC94-110N` image** (a community dump, or a bench/donor unit — not this truck's).
   With bytes in hand, disassemble the security and upload handlers to derive the key, and
   emulate the unit to prove the read, the same chain that brought up the ECM
   ([`BRING-UP.md`](BRING-UP.md)). First confirm the processor: if it is a Renesas/Hitachi
   **SH-2 family** part (likely for a Jatco/Hitachi TCU of this era), Patina's SH-2 tooling and
   the ZF 8HP SH7254R experience (`notes/KNOWLEDGE.md` §3a) apply directly.
3. **Encode it in Patina**: a `nissan-tcu-re7r01b` read method or `[flash.params]` in
   `patina-nissan`, with the seed/key and upload framing, graded — the way `nissan-ncs-can` was
   made configurable for the ECM.
4. **Validate off-vehicle**, then read a real unit — a bench/donor one first; this truck last,
   if ever.

## What's on the internet (web search, 2026-12-18)

No free, downloadable ROM (`.bin`) for the ETC94-110N / RE7R01A/B / JR711E turned up. What
exists is tool-gated reads and community reverse-engineering groundwork — which is what we
actually need, because a stranger's dump of a different calibration is useless (and a wrong one
is dangerous) to us. Grades all [W].

**Commercial tools that already read this exact TCM** — the fastest route to both an image *and*
the read protocol (capture the tool's session on the bus and it becomes the reference trace
Step 3 wants):

- **Alientech KESS3**, Upgrade 3.74 — adds **OBD *and* BENCH** read/write for the Hitachi
  `ETC94-110N`, named for Nissan 3.7 V6 / 5.6 V8 and Renault. Confirms a non-invasive OBD read
  exists. ([alientech-tools.com](https://www.alientech-tools.com/en/upgrade-3-74),
  [alttune.com](https://alttune.com/upgrade-3-74-from-alientech))
- **OBDSTAR DC706** (with the **MP001** adapter) — documented **bench** read/write of the
  RE7R01A TCM; video demos exist. Cheaper than KESS3.
  ([youtube](https://www.youtube.com/watch?v=TWxTzcQciHY))
- **MMCFlash** — a RomRaider poster reports RE7 "reads and writes via CAN-bus" with it.
  ([romraider RE7R01A thread](https://www.romraider.com/forum/viewtopic.php?f=65&t=16961&start=30))
- **KT200 / KTM-Bench** — generic Renesas bench/boot tools with large pinout libraries, if we go
  the bench route.

**Community reverse-engineering resources** (Nissan SH ECUs, adjacent to this TCM):

- **nissanecu.miraheze.org** — the Nissan-SH RE wiki. Its
  [Bootmode](https://nissanecu.miraheze.org/wiki/Bootmode) page and
  [Communication Protocols](https://nissanecu.miraheze.org/wiki/Communication_Protocols) page
  (lists the TCM as address `0x18` on K-line, ECU `0x10`, on a 2006 350Z 5AT). Focus is engine
  ECUs on `SH705*`, so it may not cover the 7AT TCM directly.
- **fenugrec/nissutils** (GitHub) — Nissan SH ECU tools, same family.
- A RomRaider poster planned to read an RE7R01A with **UDS `23` memory reads over a CAN dumper** —
  the same idea we tried; no completed dump reported there either.

**Two cautions the search surfaced, both important:**

1. **Boot/programming mode ERASES the whole ROM on entry** (miraheze Bootmode: "these mcus
   automatically ERASE the whole ROM when entering programming mode"). So "boot-loader entry"
   is a *write/reflash* path, **not a safe read** — it would wipe the image before we could
   keep it. This pushes us hard toward the OBD `27`+upload read, or a commercial tool that
   knows the safe sequence. Never enter programming mode on this unit without a verified backup.
2. **Variant mismatch.** `ETC94-110N` is listed against RE7R01A *and* newer apps; a hybrid
   variant is `ETC94-140N`. The 2011 QX56's own calibration id is `GH0572` [O]. **Read the
   printed part number off the truck's TCM and match the calibration before trusting any
   external image.**

**Still unconfirmed:** the exact MCU. Every tool treats it as a Renesas/Hitachi part read via
bench/boot, consistent with the `SH705*` family the ECM uses, but no source names the chip.
A teardown photo or a tool that reports the MCU would settle it and open Patina's SH-2 emulate
path.

## Do not

- **Enter boot / programming mode to "read" it** — it erases the ROM on entry. That is a reflash
  path, not a read.
- Send a security key blind (`27 02` / `27 82`) — lockout risk, and we don't have the algorithm.
- Send any write service (`34` / `36` / `37`).
- Trust a random internet dump — wrong calibration/variant; verify the part number and `GH0572`
  first.
- Brute-force addresses or services on the live module. The probe above is the whole safe ask.
