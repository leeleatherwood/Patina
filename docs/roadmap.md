# Roadmap

Where Patina is going next. This is Patina's own plan; a plan for one vehicle build belongs to
that build's [project](concepts/projects.md). For what already works, see
[What works today](start/what-works-today.md).

## Now: a real engine controller, end to end

Take one real controller through every layer once: identify it on the bus, read its image,
describe its tables and checksums, edit, build, flash a spare unit, verify, and log a drive.
The Nissan VK56DE engine controller (software 9GC4B) is the first, because Patina already runs
its software in the [virtual car](howto/virtual-car.md) and reflashes it there through its own
boot loader.

**Done when:** a real controller has been read, flashed and restored reliably, with a recovery
path proven on the bench.

The tactical steps on the way:

- Name the Nissan enhanced diagnostic values (one of about 196 is named today).
- Take a first capture from a real vehicle and play it back against the tables.
- Enforce the remaining write checks in the core: vehicle stopped, engine off, supply voltage,
  a stock read taken twice, the controller's calibration matched against the project.
- Write down the recovery path for each flash method before it is enabled on hardware.

## Next: generalize

Take what the first controllers needed and make it the general case:

- The integration planner (below), from the real swaps.
- More importers for community definition formats.
- More platforms: GM LS engine controllers, the ZF 8HP, and transmissions with no controller
  of their own, such as the 4L80E.
- Body-module configuration.

## Designed, not built

Each of these is a design, not code.

**Integration planner.** Each engine and transmission is described once against Patina's
canonical signals, so N engines and M transmissions need N + M descriptions, not N × M. A
controller's profile says what it sends, what it needs and what it can be changed to do. The
planner pairs two profiles, finds the gaps, decides for each whether the engine controller, the
transmission controller or both must change (fewest and best-understood changes first), states
a prediction for each change, and lists what must be tested on the bench and the vehicle.

**Patches beyond byte edits.** Hooks where an image reads a received value or builds a sent
one, and a table interpreter, so a pairing changes only generated tables. Every patch records
what it uses (RAM, flash, CPU time) and what is left. Today a [patch](howto/apply-patch.md)
changes fixed bytes only.

**Bench tools.** MCP tools that transmit on a bus (simulate signals, replay a capture, run a
test), allowed only inside a declared bench session and refused when a running vehicle is
detected.

**Live tuning.** A per-family patch that points table lookups at RAM, so edits go to the
running engine over CAN and are flashed afterwards.

**Controllers together.** An engine controller's image and a transmission controller's image
on one virtual bus, to see whether they agree on gears, torque requests and faults before
anything is flashed. Today the virtual car runs one controller's software; the others are
Patina's behaviour models.

## Related

- [What works today](start/what-works-today.md)
- [Plan a drivetrain swap](howto/plan-swap.md)
- [Virtual gears](concepts/virtual-gears.md)
