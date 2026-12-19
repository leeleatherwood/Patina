# Definition files

The definition files in `defs/` hold every fact Patina knows about specific hardware, as TOML.
This section is the reference for their format: each page covers one folder, with an
example, every key and what Patina checks. Why facts live in files rather than in code is
explained in [Definitions and vendor crates](../../concepts/definitions.md). Every definition
there is today is listed in [Known hardware](../known-hardware.md).

## Folders

| Folder | One file describes | Reference |
|---|---|---|
| `tables/` | a group of standard tables: what a calibration table means, for any controller | [Standard table files](tables.md) |
| `messages/` | a message set: the CAN messages a group of controllers exchange | [Message sets](messages.md) |
| `controllers/` | a controller: what it is, what it says on the bus, where its tables are in its image, how it is reflashed | [Controllers](controllers.md) |
| `controllers/`, its `[sim]` section | how the simulator runs the controller's own software on an emulated board | [Controllers: simulation](controller-sim.md) |
| `engines/` | an engine: speeds, torque curve, and its model in the simulator | [Engines](engines.md) |
| `transmissions/` | a transmission: ratios, its controller, solenoids, converter, and its model in the simulator | [Transmissions](transmissions.md) |
| `vehicles/` | a build: a chassis with its engine, engine controller and transmission, and its buses in the simulator | [Vehicles](vehicles.md) |
| `patches/` | byte edits to one software version's image | [Patches](patches.md) |
| `dtcs/` | trouble codes and what they mean: the generic ones, or one make's own | [Trouble codes](dtcs.md) |

Patina loads the folders in the order of this list, standard tables first, so a controller
can refer to them.

## Ids and names

- **The file name, without `.toml`, is the definition's id.** `defs/controllers/gm-pcm-p59.toml`
  defines the controller `gm-pcm-p59`. Other files refer to it by that id.
- Most definitions also have a `name`, shown to people. Where you type a controller, engine,
  transmission, vehicle or patch on the command line, Patina accepts its id or its name, in
  any case: `patina patch nissan-9gc4b-8gear`.
- Message sets are found by id only.
- Standard table files are the exception: the file name only groups tables. Each table
  inside carries its own `id`, and that id must be unique across every table file.

### How ids are formed

Ids are lower case, words joined by `-`. Nothing parses them: an id only has to be unique in
its folder. The library uses these patterns, and a new file should follow the closest one:

| Folder | Pattern | Examples |
|---|---|---|
| `controllers/` | maker, kind (`ecm`, `pcm`, `tcu`), then what tells it apart: its hardware, the engine and vehicle it was built for, a part number, or the controller it is paired with | `gm-pcm-p59`, `nissan-ecm-vk56de-armada-2011`, `zf-8hp70-tcu-1034420267`, `zf-8hp70-tcu-nissan` |
| `vehicles/` | maker, model, and the model year; a build that differs by engine adds it | `nissan-armada-2011`, `gm-2500-2004-lq4` |
| `engines/`, `transmissions/` | the maker's code for the unit, alone | `vk56de`, `lq4`, `4l80e`, `zf-8hp70` |
| `messages/` | maker and the network or family of controllers | `nissan-legacy-pt`, `fca-8hp-pt` |
| `patches/` | maker, the software version patched, what it does | `nissan-9gc4b-8gear` |
| `dtcs/` | the standard (`sae-j2012`) or the make (`nissan`) | `sae-j2012`, `nissan` |

## Unknown keys are errors

Every table of keys Patina reads from a definition refuses a key it does not know, so a typo
fails loudly instead of being ignored:

```text
  - messages/nissan-legacy-pt.toml: TOML parse error at line 25, column 1
   |
25 | periode_ms = 10
   | ^^^^^^^^^^
unknown field `periode_ms`, expected one of `name`, `id`, `extended`, `sender`, `dlc`, `period_ms`, `evidence`, `note`, `counter`, `crc8`, `data`, `signal`
```

Some sections are passed on untouched when the files load, because other parts of Patina own
their keys. `patina defs` asks each of those parts to check them:

| Section | Read by | Unknown keys |
|---|---|---|
| `[sim]` in a controller, engine or vehicle | the simulator, when it builds a board, an engine or a vehicle | refused by `patina defs`, which builds each one without running it |
| `[flash.params]` in a controller | the flash method the controller names | refused by `patina defs`, which asks the method |
| the keys of a `[[calibration.checksum]]` or a patch's `[[checksum]]` beyond `algorithm`, `range`, `at` and `skip` | the checksum algorithm | refused by `patina defs`: each algorithm says which settings it takes |
| `[params]` in a controller | the simulated behaviour the controller names | ignored if the behaviour does not use them |

## Your own definitions: a project's `defs/`

A [project](../../concepts/projects.md) can have a `defs/` folder with the same folders as
Patina's. Use it for definitions that are yours rather than everyone's: your vehicle build, or
facts from a source whose terms do not allow sharing them. They stay in the
project, apart from the library.

- Patina loads each folder from `defs/`, then from the active project's `defs/`. `patina defs`
  names the project and marks its definitions with `*`.
- An id defined in both places is an error, never an override:

  ```text
    - my-truck/defs/messages/nissan-legacy-body.toml: 'nissan-legacy-body' is defined twice
  ```

- A standard table id defined in both places is an error too.
- When Patina picks a vehicle for a controller by itself (the virtual car opened without
  `--vehicle`), a vehicle of the project's comes before the library's.

RomRaider and TunerPro definitions never go in `defs/`, not even in a project's. Reading an
image through one of those tools converts the one definition that identifies the image, and
the tune project keeps that copy beside the stock image. A copy kept with a project takes the
place of a library controller with the same id while that project is open. See
[Definitions and vendor crates](../../concepts/definitions.md#other-tools-definitions).

## Where Patina finds `defs/`

Every Patina program finds the definitions folder the same way, and uses the first that
applies:

1. The `PATINA_DEFS` environment variable, if it is set. It must name a folder; if it does
   not, Patina stops with an error rather than looking elsewhere.
2. A folder named `defs` holding a `messages/` or `controllers/` folder, in the current
   folder or any folder above it.
3. The same search, starting from the folder of the Patina program itself.

If none is found, Patina stops with `no definitions directory found: run from inside the
Patina repository or set PATINA_DEFS`.

## Evidence and notes

Every group of facts in a definition carries an `evidence` field: how the facts are known.
Most groups also take a `note`: where the facts come from and how they were checked.

| Key | Type | Meaning |
|---|---|---|
| `evidence` | string | The [evidence grade](../../concepts/evidence-grades.md): `M` manual, `O` observed, `I` inferred, `D` derived, `W` web source, not verified. Anything else is an error. |
| `note` | string | Free text for the people who read the file: the source, the reasoning, what is still open. Patina does not interpret it. |

Each page in this section says which tables carry `evidence`, and whether it is required
there. A correction is a new note that says what it corrects (`Correction (2026-12-16): …`),
not a silent edit; never raise a grade without new evidence.

Use TOML comments (`#`) for longer explanations a reader of the file needs, such as how a
layout was decoded. Patina keeps a `note` with the fact it describes, and some tools report
it; a comment is gone once the file is read.

## Checking definitions: `patina defs`

`patina defs` loads every definition, cross-checks them and lists them. Run it after every
change:

```sh
patina defs
```

```text
Definitions in …/defs — all valid
22 standard tables, 3 message sets, 9 controllers, 2 engines, 5 transmissions, 2 vehicles, 1 patches, 2 trouble-code sets

Message sets
  fca-8hp-pt                     64 messages @ 500000 bit/s  FCA CAN-C as the ZF 8HP Gen 1 TCU (1034420267) sees it
  …
Controllers
  …
  nissan-ecm-vk56de-armada-2011  ecm  sim: nissan-legacy-ecm, understands gears 1-7
                                 Nissan ECM, VK56DE (2011 Armada)
  …
```

When something is wrong, it lists every file with a problem (the first problem in each
file), then the references that do not resolve, and exits with an error:

```text
error: 10 problem(s) in the definitions:
  - tables/spark.toml: spark.base values: unknown quantity 'spark_degrees'
  …
  - controllers/demo-ecm.toml: calibration table spark.base: no standard table with that id in defs/tables
  - patches/nissan-9gc4b-8gear.toml: edit S1 at 0xe38a4: old and new differ in length
  - controllers/nissan-ecm-vk56de-armada-2011: message set 'nissan-legacy-pt' not found
  …
```

A problem in one file can cause others: above, one bad table file leaves the demo controller's
map without its `spark.base`, and one bad message set leaves five controllers without theirs.
Fix the first one and run it again.

### What the cross-checks cover

After every file has loaded on its own, Patina checks the references between them:

- A controller's `message_set` names a message set that exists, and every message its
  `[[profile.monitor]]` entries watch is in that set.
- A controller's `[[calibration.table]]` names a standard table that exists (checked as the
  controller loads).
- A transmission's `controller` names a controller of kind `tcu`.
- A vehicle's `engine` and `transmission` exist, and its `ecm` names a controller of kind
  `ecm` or `pcm`.
- Each of these references is an id. A name is refused with the id it stands for:
  `engine 'LQ4' is the name of 'lq4': refer to it by its id`.
- A patch's `controller` exists and, when that controller has a `[calibration]` section,
  both give the same image size.

### What `patina defs` checks beyond loading

Once every file loads and every reference resolves, `patina defs` checks what each definition
asks of this build of Patina, without running anything or reading an image:

- A controller's `behavior`, its map's `codec` and checksum `algorithm`s, and its `[flash]`
  `method` are ones this build has. Each checksum entry's settings are ones its algorithm
  takes, with values it accepts, and `[flash.params]` are what the flash method reads.
- Every controller's `[sim]` loads, once for each of its `[[sim.software]]` entries and once
  without, as the simulator would load it: see
  [Controllers: simulation](controller-sim.md#what-is-checked). Its `[sim.checks]` limits are
  checked too.
- Every vehicle's `[sim]` builds around its controller's board: see
  [Vehicles](vehicles.md#what-is-checked).
- A patch's checksum algorithms and settings, as for a controller's map.

These problems are listed the same way, and `patina defs` exits with an error:

```text
error: 2 problem(s) in …/defs:
  - controllers/demo-ecm: [calibration] checksum at 0xffe: 'sum16' takes no setting 'stroe' (it takes: store)
  - controllers/nissan-ecm-vk56de-armada-2011: [sim.wiring] output pin 'T08B': no such output on the SH7058 or the board's output registers
```

They are checked only after the files load and cross-check cleanly, so fix those first.

A **warning** is something the simulator can run without, such as an engine part the
controller's wiring does not drive. Warnings are printed before the list, and `patina defs`
still succeeds:

```text
warning: controllers/…: engine 'vk56de' has [sim.cam_phaser] and [sim.wiring] no phasers: it runs with its cams fixed
```

## Related

- [Definitions and vendor crates](../../concepts/definitions.md): why facts are data.
- [Evidence grades](../../concepts/evidence-grades.md)
- [Write a definition](../../howto/write-definition.md)
- [Known hardware](../known-hardware.md): every definition there is.
- [Standard tables](../standard-tables.md): every standard table id.
