# Definitions and vendor crates

Patina's core is generic: it never names a specific engine, transmission, controller or
maker. What makes it about a VK56DE, a 4L80E or a GM P59 comes from two places.

| Where | What it holds | Example |
|---|---|---|
| **Definitions** (data, in `defs/`) | every fact that can be written down | message layouts, gear codes, ratios, where tables sit in an image, checksums, how to recognise an image |
| **Vendor crates** (code) | behaviour that has to run | how a family of controllers acts on the bus, its reflash steps, its enhanced diagnostic data |

The definitions are the product; the code is the easy part. Most of what Patina knows about a
controller was hard to find out, and a definition keeps it in a form people can read, check
and correct.

## Definitions

A definition is a text file in TOML format, one per thing it describes, in one of eight
folders:

| Folder | One file describes |
|---|---|
| `tables/` | a group of [standard tables](standard-tables.md) |
| `messages/` | a message set: the CAN messages a group of controllers exchange |
| `controllers/` | a controller: what it is, what it says on the bus, where its tables are in its image, how to simulate and reflash it |
| `engines/` | an engine |
| `transmissions/` | a transmission |
| `vehicles/` | a build: a chassis with its engine, engine controller and transmission |
| `patches/` | byte changes to one software version's image |
| `dtcs/` | trouble codes and what they mean |

- The file name, without `.toml`, is the definition's id.
- A key Patina does not know is an error, so a typo fails loudly instead of being ignored.
- Every group of facts carries an [evidence grade](evidence-grades.md).
- `patina defs` checks every definition and lists them.
- [Definition files](../reference/definitions/index.md) describes every key.

A new controller of a family Patina already supports is a new definition file, with no code.
[Known hardware](../reference/known-hardware.md) lists every definition there is.

### Your own definitions

Definitions of your own build, or ones you do not want to publish, go in your
[project's](projects.md) `defs/`, which has the same folders. Patina loads them over its own
whenever that project is the active one.

### Other tools' definitions

RomRaider and TunerPro definitions are not copied into `defs/`. Many come without terms that
allow redistributing them. Instead, those tools are **interfaces**: when you read an image
through one, Patina converts the one definition that identifies the image and keeps that copy
in your tune project.

## Vendor crates

A definition names the code it needs, for example `behavior = "nissan-legacy-ecm"` for the
simulated controller, or a flash method in its `[flash]` section. A vendor crate provides the
code under that name. Each implements one trait, `patina_vendor::Vendor`: its behaviours, its
flash methods and its enhanced diagnostics. Each program is built with a list of vendor crates
(`patina_cli::run`, `patina_gui::run`, `patina_bench::run`); the ones that ship with Patina
live in `vendors/` and are listed in the programs' `main.rs`. A name nothing provides is a clear error, never a silent fallback.

Vendor crates supply steps; the core runs them. When a controller is reflashed, the vendor
crate knows how to unlock, erase and write that family's controllers, and the core enforces
between the steps what no vendor crate can skip: the confirmed image, the backup, the
read-back.

A new family of controllers is a vendor crate plus definitions. A vendor crate that only one
project needs stays in that project, with a binary of its own that lists it next to Patina's:
`patina_cli::run(&[&patina_nissan::Nissan, &my_vendor::Mine])`.

Cargo keeps the direction: no core crate depends on a vendor crate (some of their tests do),
so core code cannot call vendor code. Vendor code reaches the core only through what the front ends register.

## Related

- [Evidence grades](evidence-grades.md)
- [Reading the knowledge base](../kb/index.md): the research behind the definitions
- [How Patina fits together](architecture.md)
