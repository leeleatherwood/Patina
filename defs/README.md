# Definitions

Everything Patina knows about specific hardware that can be written down lives here, as TOML.
The code is generic; these files are what make it about a particular engine, transmission,
controller or vehicle.

- One file per definition; **the file name (without `.toml`) is its id**.
- **Unknown keys are errors**, so a typo fails loudly instead of being ignored.
- **Every fact group carries `evidence`** (`M` manual, `O` observed, `I` inferred, `D` derived,
  `W` web, unverified) and usually a `note` saying where it came from. Never raise a grade
  without new evidence.
- Check everything with `patina defs` (or `cargo test -p patina-defs`).

| Folder | One file describes | Reference |
|---|---|---|
| `messages/` | a message set: the CAN messages a group of controllers exchange | [Message sets](../site/src/reference/definitions/messages.md) |
| `controllers/` | a controller: identity, message set, profile, calibration map, `[flash]` | [Controllers](../site/src/reference/definitions/controllers.md) |
| | its `[sim]`: running its images on an emulated board | [Controllers: simulation](../site/src/reference/definitions/controller-sim.md) |
| `tables/` | a group of standard tables | [Standard table files](../site/src/reference/definitions/tables.md) |
| `engines/` | an engine, and how the simulator turns it | [Engines](../site/src/reference/definitions/engines.md) |
| `transmissions/` | a transmission's ratios, elements, solenoids, converter and shift calibration | [Transmissions](../site/src/reference/definitions/transmissions.md) |
| `vehicles/` | a build: chassis, engine, controllers, and its buses in the simulator | [Vehicles](../site/src/reference/definitions/vehicles.md) |
| `patches/` | byte edits to one software version's image | [Patches](../site/src/reference/definitions/patches.md) |
| `dtcs/` | trouble codes and what they mean: the generic ones, or one make's own | [Trouble codes](../site/src/reference/definitions/dtcs.md) |

Definitions of your own build, or that should not be published, go in your project's `defs/`
(same folders; see `projects/README.md`): Patina loads them over these while that project is
active. These are the shared library: hardware anyone may own. Other tools' definitions
(RomRaider, TunerPro XDF) never come here.

The full reference, key by key, is [Definition files](../site/src/reference/definitions/index.md)
on the documentation site; [Write a definition](../site/src/howto/write-definition.md) walks
through adding one.
