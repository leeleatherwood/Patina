# Projects

A project is one person's work on one vehicle or controller: their images, their builds and
what they found. Patina is the tool; a project is what it is used on. Each folder here is a
project, tracked in Patina's repository with everything in it, images included. Controller
images are their makers' copyright. A project's own `.gitignore` keeps out what should not
be tracked: `reference/` clones, `.patina/` state, and `notes/`, the notes on the owner's
vehicles, which stay on the owner's machine.

| Project | What |
|---|---|
| [`demo/`](#demo) | the invented demo controller the tutorials use |
| [`gm-p59-lq4/`](gm-p59-lq4/README.md) | a 2004 GM 2500's P59 PCM (LQ4, 4L80E), run on the emulated MC68336 board |
| [`vk56de-8hp/`](vk56de-8hp/README.md) | the 2011 Armada's VK56DE and ECM with a ZF 8HP70, and scripts that probe its 9GC4B software on the emulator |
| [`vk56de-jr913e/`](vk56de-jr913e/README.md) | the VK56DE with Nissan's 9-speed (Jatco JR913E): the virtual-gears plan |
| [`tribeca-5eat/`](tribeca-5eat/README.md) | a 2014 Subaru Tribeca's 5EAT transmission controller (Denso, SH7058S), booted on the emulator; its image kept out of git |
| [`vk56vd-re7r01b/`](vk56vd-re7r01b/README.md) | a stock 2011 Infiniti QX56: VK56VD, 7-speed RE7R01B: its bus logged key on, its ECM read in full and idling in the virtual car; its TCU not yet read |

## What goes where

The test: would it help someone with the same hardware but a different build? Then it belongs
to Patina (`defs/` for facts, a vendor crate for behaviour), not to a project. A vehicle build
is the project's: its `defs/vehicles/`. Patina's own `defs/vehicles/` holds stock vehicles.

| In a project | In Patina |
|---|---|
| your images, reads and backups | definitions of hardware anyone may own (`defs/`) |
| your vehicle build, its patches and wiring | the code that understands a family (vendor crates) |
| scripts written for one image | tools that work on any image (CLI, MCP tools) |
| captures, notes, your build's plans | the documentation of Patina itself |

## Layout

```text
<project>/
  patina.toml    the tune project's manifest, once a controller has been read into it
  defs/          definitions of this build, loaded over Patina's (same folders as defs/)
  images/        images: stock reads, files found elsewhere (found by their software)
  <slot>/        a tune project's controller (ecm/, tcu/): stock.bin, tables/
  scripts/       programs written for this project: a Cargo crate of its own
  captures/      bus logs (.mf4, candump), bench recordings
  notes/         what this build is and what was found (gitignored: kept local)
  .patina/       Patina's state for this project (not versioned)
```

Only what a project uses needs to exist. Patina's tests that need an image find it in the
projects' `images/` by the software it holds (`patina_re::rig::find_image`).

Rust in a project is a Cargo crate of its own (`[workspace]` in its `Cargo.toml`, Patina's
crates as path dependencies, `[build] target-dir` in `.cargo/config.toml` pointing at Patina's
`target/`). A vendor crate only this project needs implements `patina_vendor::Vendor`, and the
project builds its own program with it: `patina_cli::run(&[&patina_nissan::Nissan, &mine])`. A tune project (`patina.toml`, the slots, versions in
git) is described in [Tune projects](../site/src/concepts/tune-projects.md).

## The active project, and where Patina keeps its state

Patina works in one project at a time: the folder given with `--project`, else `$PATINA_PROJECT`,
else the nearest folder at or above the current directory that holds a `patina.toml` or sits
directly in this `projects/` folder. Its `defs/` is loaded over Patina's, and its state goes in
its `.patina/`:

| In `.patina/` | What |
|---|---|
| `session.jsonl` | the session journal (the engine resumes from it) |
| `session.jsonl.lock` | held by the engine keeping the journal: one engine per project |
| `backups/` | the images a flash reads first and keeps |
| `ecus/<name>/` | a simulated controller's EEPROM and RAM between runs |
| `captures/` | the bench's saved captures |
| `pages.json` | the desktop app's pages: the tabs on each and how they are arranged |

With no project, the state goes in a folder of your own: `%LOCALAPPDATA%\Patina` on Windows,
`~/Library/Application Support/Patina` on macOS, `$XDG_STATE_HOME/patina` (else
`~/.local/state/patina`) elsewhere.

## `demo/`

The demo controller's files, invented and free to publish: `images/demo-ecm.bin`, the stock
image of the `demo-ecm` definition, and `demo-calibration.json`, the tables `--demo` loads. The
tutorials use them.
