# Nissan enhanced (Consult) data

Besides the standard OBD-II values, Nissan engine controllers answer about two hundred values of
their own, Nissan's "Consult" data. This page is what is known about how they are reached and
how each one is named. To read them, see [Read enhanced (vendor) data](../howto/enhanced-data.md).

**In Patina:** the vendor provider `patina_nissan::consult`, used by the scan tool and the
`open_enhanced_session` / `read_enhanced` tools. Every value that answers is shown; named ones
are decoded, the rest shown raw.

**Full notes:** `notes/KNOWLEDGE.md`, "Nissan enhanced (Consult) DID mechanism", in the repository.

## How they are reached [O]

- The values sit behind a diagnostic session switch, `10 C0`, not behind security access.
- Each is read with mode `22` (read data by identifier) and a two-byte identifier (DID).
- On the VK56DE ECM with software 9GC4B, about 196 DIDs answer, in a dense block from `0x1100`
  to `0x13FF`.
- While the session is held, the ECM refuses standard mode `01` requests [O, emulated]. It
  returns to its default session when the session times out without enhanced requests.

## Named so far

| DID | Value | Unit | How it was named | Grade |
|---|---|---|---|---|
| `1209` | mass air flow | 0.01 g/s | its handler reads the same RAM word as standard PID `10`, and both give the same value at idle | [O] |

DID `1218` was also located by its source in RAM, but not named yet [O].

## Why naming them is slow [O]

There is no single table from DID to memory to lift from the image. The diagnostic dispatcher
sends each DID to a small handler of its own, which reads a value from RAM and applies its own
scale and offset, in floating point, before replying. So each DID is its own small piece of
reverse engineering.

Two shortcuts were tried:

- **Matching reply bytes against RAM.** Finds only the DIDs that copy a RAM value unscaled
  (`1209` and `1218`). Scaled values do not match.
- **Recording the memory each request reads.** Defeated by noise: the ECM's control loop keeps
  running during each exchange, so each request appears to read hundreds of addresses.

What works: find the DID's handler, read the RAM address and the scale constant it uses, and
name the RAM address from what is known about the ECM's variables. Then the DID joins the named
list in `patina_nissan::consult`. Patina has no tool that does this in one step yet: it is done
with the code tools (`find_references`, `disassemble`, `run_routine`) on the image.

## Related

- [Nissan VK56DE ECM (9GC4B)](nissan-vk56de-ecm.md)
- [Decipher an image with no definition](../howto/decipher-image.md)
