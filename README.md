# Patina

Patina is a suite for tuning engine and transmission controllers and for making controllers
from different vehicles work together. It is written in Rust and licensed GPL-3.0-or-later.

You can use it three ways:

- **The desktop app**: open a calibration, edit its tables by hand, and see every change in
  its history.
- **Your AI client**: Claude Code, VS Code or Claude Desktop drive Patina through its MCP
  server. The AI's edits appear in the desktop app as they happen.
- **The `patina` command**: scripts and quick jobs from a terminal.

> **Patina is early software.** It has never written to a real controller. Reading and
> reflashing over a vehicle bus have been run only against simulated controllers. See
> [What works today](site/src/start/what-works-today.md) and
> [Safety and the law](site/src/start/safety.md).

> **Stock images.** `projects/` holds the stock controller images that the emulator tests
> and the virtual car run on. They are their makers' copyright.

## Quick start

Needs Rust 1.85 or later. On Linux, the desktop app also needs the GTK 3, xkbcommon and xcb
development packages (the list is in [`.github/workflows/ci.yml`](.github/workflows/ci.yml)).

```sh
cargo test
cargo run -p patina-gui -- --demo          # the desktop app, with demo tables
cargo run -p patina-cli -- defs            # what Patina knows, all validated
cargo run -p patina-cli -- sim --trans jr913e --true-gears   # two simulated controllers on a bus
```

The [tutorials](site/src/tutorials/build-and-run.md) walk through each of these.

## Documentation (the wiki)

The documentation is an mdBook site in [`site/`](site/src/introduction.md), published at
<https://leeleatherwood.github.io/Patina/>: `python -X utf8 site/publish.py` builds it into `docs/`
and commits it, and pushing `main` publishes it. To read it locally:

```sh
cargo install --locked mdbook
mdbook serve site --open
```

Where to start:

| You want to | Read |
|---|---|
| Know what Patina does and what works | [What Patina is](site/src/start/what-patina-is.md), [What works today](site/src/start/what-works-today.md) |
| Build it and try it | [Build and run Patina](site/src/tutorials/build-and-run.md), [Your first tune project](site/src/tutorials/first-tune-project.md) |
| Let your AI client use it | [Connect your AI client](site/src/tutorials/connect-ai.md) |
| Know where your images, builds and Patina's state go | [Projects and where Patina keeps things](site/src/concepts/projects.md), [`projects/`](projects/README.md) |
| Get one job done | [How-to guides](site/src/howto/tuning.md) |
| Understand the design | [How Patina fits together](site/src/concepts/architecture.md) |
| Look up a command, tool or term | [Command line](site/src/reference/command-line.md), [MCP tools](site/src/reference/mcp-tools.md), [Glossary](site/src/reference/glossary.md) |
| Read what is known about a controller | [Knowledge base](site/src/kb/index.md) |
| See what is next | [Roadmap](site/src/roadmap.md) |
| Change Patina | [Contributing](site/src/contributing/index.md), [Crate map](site/src/contributing/crate-map.md) |

## Repository layout

| Folder | What |
|---|---|
| `crates/` | the Rust workspace: core, definitions, simulator, emulator, engine, desktop app, CLI ([crate map](site/src/contributing/crate-map.md)) |
| `vendors/` | one crate per maker's families of controllers (today `patina-nissan`) |
| `defs/` | definitions as TOML: controllers, engines, transmissions, vehicles, message sets, tables, patches, trouble codes |
| `projects/` | work on specific vehicles: images, builds, scripts, notes ([`projects/README.md`](projects/README.md)) |
| `site/` | the documentation site (mdBook) |
| `docs/` | the documentation site as built, which GitHub Pages serves: written by `site/publish.py`, never by hand |
| `notes/` | working documents: the full research log (`KNOWLEDGE.md`), open work (`TODO.md`), the integration playbook |
| `.claude/` | Claude Code settings for this repository: after a commit, hooks re-index the codebase memory and list the docs to check |

## Development

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
PATINA_BLESS=1 cargo test -p patina-cli docs   # regenerate site/src/reference/generated/
```

CI (`.github/workflows/`) runs the same checks on every push and pull request, and builds the
documentation site and checks its links. The repository's git hooks list the docs a commit
may have made untrue (after each commit) and clear the Rust build cache with `cargo clean`
(on a push, in the background, once `target/` is over 10 GB: cargo keeps every old build, and
`target/` otherwise grows by gigabytes a day). Turn them on once per clone:

```sh
git config core.hooksPath .githooks
```

## Principles

1. **No flash without a prediction; decode before drive.** Every write is preceded by a stated
   prediction of its outcome, and a patch carries out a decoded recipe, never a guess.
2. **Every fact carries an evidence grade** (manual, observed, inferred, derived or
   web-unverified) and a source. See [Evidence grades](site/src/concepts/evidence-grades.md).
3. **Your chat client decides what the AI may do; Patina makes that decision informed.** Its
   tools separate risks, show exactly what a write will do, and refuse to run anything other
   than what was shown. Safety checks (backups, validation, limits) live in the core, not in
   prompts. See [Permissions and tool tiers](site/src/concepts/permissions.md).
4. **Code knows families; data knows members.** Engines, transmissions, controllers and
   vehicles are definition files in [`defs/`](site/src/reference/definitions/index.md);
   behaviour specific to one maker lives in its own crate.
5. **Software, not hardware.** Nothing is added to the vehicle; the controllers it already has
   are reprogrammed.

## License

GPL-3.0-or-later, as declared in `Cargo.toml`.

## Prior art

Patina learns from:

- AllDogs Offroad: `8hp-tcu-open`, `8hp-teensy-flasher`, `8hp-d40-ecm-flash`, `NissanDBCFilez`.
- fenugrec: `nisprog`, `npkern`, `nissutils`. RomRaider and ECUFlash definitions.
- rnd-ash: OpenVehicleDiag, Ultimate NAG52.
- comma.ai `opendbc`, SavvyCAN.
