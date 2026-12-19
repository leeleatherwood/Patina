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

**Done (2026-12-19):** `patina flash probe` now also sends `27 01` (UDS) and `27 81` (NCS
loader) in every session it enters and prints the seed (length + bytes) or the negative code —
read-only, no key ever sent (`crates/patina-cli/src/commands/flash.rs`). Built, lints clean, and
run end-to-end against the 9GC4B bench over its wire. So the commands below are real.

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

**Done (2026-12-19), at the truck** (owner's QX56, CANable on COM3, key on / engine off).
`identify` listed the ECM (`11LS2E`, `GH0572`, `V1LA1A`); the TCM does not answer mode 09 but was
confirmed live on its 0x560 broadcast throughout the power-on capture. `flash probe --module 7E9`
gave the **top row of the table above**: security access is the door, in **session 85**, a
**4-byte seed** (`8A C9 99 AE`) to `27 81` — `27 01` there is code 12, and sessions 81 / 86 / C0
refuse `27` (code 11); no `33`, no delay. A 60 s power-on log (`captures/power-on-1.mf4`) shows no
`27` at key-on, only a `10 81` → `50 81` session-enter burst on 71D–71F / 72D–72F. Full transcript
in `captures/tcm-security-1.txt`. The seed shape matches the NCS loader `ncs.rs` already drives
(Step 3), so the live truck has given all it safely can — on to Step 3, off-vehicle.

## Step 3 — off-vehicle, using only what we have

Whatever Step 2 shows, the live truck has given all it safely can. The rest is work on the
images and tools already in hand — the SH7059 ECM and 5EAT images, Patina's disassembler and
emulator. No outside trace or donor dump: we cannot get one, so nothing here depends on it.

The processor is confirmed: the RE7R01B/RE7R01A is a Renesas **SH705x** (owner, 2026-12-19) —
the same family as this truck's SH7059 ECM and the Subaru 5EAT's SH7058S. So Patina's SH-2
tooling and the read kernel below apply, and a dump will emulate on the SH7058 model as the ECM
image does.

**The honest problem with the `27` key.** The key algorithm is specific to the TCM's own
firmware — which is what we are trying to read. It cannot be derived from the ECM or 5EAT
images: those are different firmware with different keys. There is no "reverse-engineer the key
from images we already have."

**What is in reach is the Nissan boot loader's own weakness.** `patina-nissan`'s `ncs.rs` (the
NCS loader: `10 85` / `27 81` seed / `27 82` key) records that the loader **accepts any key
while its key slots are factory-erased** (`W = 0xFFFF`); only a *programmed* slot needs a secret
word that lives in the unit's own image. Stock modules often ship with erased slots — it is how
the community reflashes them. So:

1. If Step 1 shows the TCM answers `27 81`, it speaks the loader `ncs.rs` already drives. The
   live question is then whether its key slots are erased. We cannot read them yet, but the
   loader's own behaviour decides it: with erased slots `27 82 <any key>` is accepted with no
   lockout; a *programmed* slot punishes a wrong key with a delay. So an any-key unlock is only
   attempted once there is reason to believe the slots are erased, and only with the user's go.
2. If it answers only `27 01` (UDS) with a proprietary Jatco key, or its loader slots are
   programmed, the key lives solely in the TCM's own unread firmware. With only what we have,
   that is the wall — better to say so than invent a path.

Encode whatever opens in Patina: a `nissan-tcu-re7r01b` read method or `[flash.params]` in
`patina-nissan` (session, seed/key handling, upload or loader framing, the read kernel), graded,
the way `nissan-ncs-can` was made configurable for the ECM. Prove the unlock + kernel in the
emulator first (`examples/reflash` already drives the 9GC4B through its NCS loader), then the
truck.

## The read kernel (built, emulator-validated 2026-12-19)

The *payload* for the dump already exists and is tested, so Step 3 is about the *path*, not the
read itself. On an SH705x the user flash is memory-mapped from 0 and the core reads it with
ordinary loads — only erase/program need the flash controller — so the read is a tiny routine:
`patina_re::sh::read_kernel::READ_KERNEL`, 18 bytes of SH-2 that, run from RAM, streams flash
out a channel with a running integrity sum. It does **not** erase, unlike entering the chip's
own boot mode, so it preserves the stock image.

It is validated in Patina's emulator against the Subaru 5EAT's real 1 MB image (same SH705x
family): it reconstructs the flash byte for byte, chunk by chunk, and its sum matches
(`crates/patina-re/tests/read_kernel.rs`). The RE7R01B runs on the same model, so the kernel
transfers unchanged.

What is still missing is **delivery** — getting the kernel into the TCM's RAM and running it.
That is the one gated step, and it is exactly what Step 1's `27` probe and Step 3's reference
trace are for:

- **Reprogramming download**: security access (`27` seed→key) → `34` requestDownload a RAM
  buffer → `36` transferData (the kernel) → a routine/`31` to run it. The TCM refusing `23`
  (ReadMemoryByAddress) does not close this; many controllers open the download path while
  `23` is absent.
- **Boot-loader entry**: the TCM's own loader (the SH7059 ECM has `LOADER80`), reached by its
  entry sequence, can run a supplied kernel.

Either path needs the `27` unlock, which Step 3 pins to the NCS loader's erased-slot path — the
one route open with only what we have. Once a path is open, the kernel here is what it carries.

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
