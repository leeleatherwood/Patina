# AGENTS.md — orientation for anyone working on Patina

Patina is an open-source, AI-first tuning and powertrain-integration suite (Rust). This page is
for anyone changing the code, whether a person or an AI coding agent of any kind. The
documentation is the mdBook site in `site/src/` (start at `site/src/introduction.md`). Read the
page you need rather than guessing:

| You need | Read |
|---|---|
| What works, what is simulator-only, what is planned | `site/src/start/what-works-today.md` |
| Which crate and module does what | `site/src/contributing/crate-map.md` |
| The design and why | `site/src/concepts/` |
| Every MCP tool and CLI command (generated from the code) | `site/src/reference/generated/` |
| The definition-file format, key by key | `site/src/reference/definitions/` |
| Every known controller fact, with grades and sources (the full log) | `notes/KNOWLEDGE.md` (`site/src/kb/` summarises it) |
| Bringing a controller up in the simulator: phases, exit tests, symptom → cause | `site/src/howto/bring-up.md` |
| What each OBD monitor needs from the simulator | `site/src/howto/monitors.md` |
| Conventions for MCP tools (names, arguments, tiers) | `site/src/contributing/mcp-tools.md` |
| Reflashing through a controller's own boot loader | `site/src/howto/reflash.md` |
| After bring-up: sourcing images, checking a virtual car as a technician would, integrating a swap | `notes/INTEGRATION-PLAYBOOK.md` |
| Plans and open work | `site/src/roadmap.md`, `notes/TODO.md` |
| How to write docs, and what never goes on the public site | `site/src/contributing/style-guide.md` |
| Patina's material vs. a user's (images, builds, scripts), the active project, `.patina/` state | `projects/README.md`, `site/src/concepts/projects.md` |

## Rules

1. **Code knows families; data knows members.** The core and generic crates never name a
   specific engine, transmission, controller or vendor. Facts go in `defs/` (TOML); behaviour
   that must execute goes in a vendor crate (`patina-nissan`, …) and is selected by name from
   the data. Never hard-code a message layout, ratio, timeout or DTC in Rust.
2. **Evidence grades on every fact**: [M] manual, [O] observed, [I] inferred, [D] derived,
   [W] web-unverified — the `evidence` field in definitions, comments in code. Never upgrade a
   grade without new evidence; corrections are new entries, not silent edits.
3. **No flash without a prediction; decode before drive.** Nothing has flashed a real
   controller yet. The core runs the steps and enforces the safety checks
   (`patina_flash::method`); vendor crates only supply steps.
4. **Simulations invent only what is not known.** Invented values (torque curves, shift
   calibration, converter, vehicle, hypothetical monitors) are graded [I] and say so.
5. Code that will run inside controllers is C / assembly (SuperH), not Rust.
6. **The chat directs the GUI, never the reverse.** No chat panel in the GUI; people talk to
   their AI in their own MCP client (Claude Code, VS Code, Claude Desktop, …), which drives
   Patina over MCP.
7. **Permissions live in the AI client, not in Patina.** The client's own permission settings
   or tool approval decide which tools an AI may call and whether it asks. Patina's job:
   one tool per kind of risk, honest MCP annotations (`readOnlyHint`, `destructiveHint`),
   arguments that show in the prompt exactly what will happen, and execution refused unless it
   matches what was shown (`prepare_write` → `write_controller`). The core still enforces facts
   (limits, backups, validation, preconditions), never who may act.
8. Write files as UTF-8. On Windows, run Python with `-X utf8` (the default code page
   corrupts non-ASCII text).
9. **Keep the docs true.** A change in behaviour updates the site page that describes it, and
   a new crate or module updates the crate map. The generated reference comes from the code:
   regenerate it with `PATINA_BLESS=1 cargo test -p patina-cli docs` (a plain `cargo test`
   fails when it is stale). A new controller fact goes into `notes/KNOWLEDGE.md` with its grade
   first, then into the knowledge-base page. After a commit that changes code or definitions,
   the docs check (`python -X utf8 .claude/hooks/docs_check.py --git`, run for you by the
   `.githooks/post-commit` hook) lists the pages to check: read them against the diff and fix
   what is untrue in a follow-up commit, or say nothing needs to change.
10. **Patina's material and a user's stay apart.** Images, a vehicle build, scripts written for
    one image, captures and build notes go in a project (`projects/<name>/`, tracked in
    Patina's public repository, images included; a project's `notes/` is gitignored and never
    committed), never in `crates/`, `defs/` or `notes/`; a build's definitions go in the
    project's `defs/`, which loads over the library. Patina's tests use stock vehicles
    (`nissan-armada-2011`, `gm-2500-2004-lq4`), never a user's build. State Patina keeps
    between runs goes in the active project's `.patina/`: find it with `patina_defs::place`,
    never a hard-coded `.patina` path.
11. **Keep the code graph current.** If you use the codebase-memory MCP server, re-index after
    every commit: `index_repository` with this repository's root (`mode: full`), and check it
    reports `status: indexed`. It is one graph, `D-workspaces-Patina`, holding Patina and its
    projects together: never index a project as a graph of its own.

Turn the git hooks on once per clone: `git config core.hooksPath .githooks` (`post-commit` runs
the docs check; `pre-push` clears `target/` in the background once it passes 10 GB).

## Crates

One line each; `site/src/contributing/crate-map.md` has the modules.

| Crate | What |
|---|---|
| `patina-core` | CAN frame, signal codec (with CRC-8), canonical signals, gear coding and reports, evidence grades. No dependencies |
| `patina-bus` | Deterministic, traced virtual CAN bus; candump export |
| `patina-defs` | Schema and loader for `defs/`: controllers, engines, transmissions, vehicles, message sets, tables, patches, `[flash]`, `[sim]` |
| `patina-log` | Logs as ASAM MDF 4 files: CAN frames in the bus-logging layout and decoded signals, written as they happen |
| `patina-transport` | Channel traits (CAN, K-line, J1850), adapters by URI: SLCAN, `tcp:`, `vpw:`, loopback |
| `patina-sim` | Generic engine / gearbox / vehicle models and the behaviour plug-in traits; scenarios |
| `patina-vendor` | The `Vendor` trait: the one interface a vendor crate implements (behaviours, flash methods, enhanced diagnostics) |
| `vendors/patina-nissan` | Vendor crate: Nissan ECM / TCU behaviours, Consult enhanced data, the `nissan-ncs-can` flash method |
| `patina-session` | The shared session: draft, edit ops, proposals, write plans bound to a hash; a replayable event log |
| `patina-engine` | The engine process: session, journal, MCP server and its tool catalogue, the diagnostic connection, flash, simulation sessions, image analysis tools |
| `patina-cal` | Images and calibration maps: codecs, checksums, decode to standard tables, build with checks, patches |
| `patina-project` | Tune projects in git: stock image, tables, versions, variants, builds, flash records |
| `patina-gui` | The desktop app (egui): tables, 3D view, history, projects, scan tool, log playback, pages, Read / Write Vehicle; `patina_gui::run(vendors)` |
| `patina-flash` | Read / Write Vehicle interfaces, and the core flash engine that enforces the checks around a vendor's steps |
| `patina-romraider` | RomRaider images and XML definitions as an interface |
| `patina-tunerpro` | TunerPro images and XDF definitions as an interface |
| `patina-re` | Reverse engineering and emulation: SH-2 / SH-2A / CPU32 decode and analysis, SH7058 and MC68336 boards, the digital engine, drivetrain, bring-up reports |
| `patina-virtual` | The virtual car's runtime: a controller image on its rig in its vehicle, paced or unpaced, checks, simulation sessions, lockstep channel |
| `patina-obd` | OBD-II client over CAN or J1850, vendor enhanced-data plug-ins |
| `patina-bench` | The virtual car as a program, reached over its diagnostic wire; its own MCP endpoint; `patina_bench::run(vendors)` |
| `patina-cli` | The `patina` binary; `patina_cli::run(vendors)` |

`defs/` holds the data; `site/src/reference/generated/known-hardware.md` lists what is in it.

## Commands

```
cargo test                                    # all tests
cargo clippy --all-targets                    # must stay clean
cargo run -p patina-cli -- defs               # validate and list definitions
cargo run -p patina-cli -- interfaces         # what Read / Write Vehicle can use
cargo run -p patina-cli -- read romraider --setting DEFS_DIR --file ROM.bin --project DIR
cargo run -p patina-cli -- write romraider --setting DEFS_DIR --file OUT.bin --project DIR [--version N]
cargo run -p patina-cli -- read tunerpro --setting XDF_DIR --file IMAGE.bin --project DIR
cargo run -p patina-cli -- sim --trans jr913e    # simulated drive; --true-gears, --virtual-cap N,
                                              # --plausibility, --vehicle ID, --trace FILE
cargo run -p patina-gui -- --demo             # the desktop app, with demo tables (MCP on 7878)
cargo run -p patina-gui -- --project DIR      # open a tune project
python -X utf8 site/publish.py                # build the docs site into docs/ and commit it (Pages)
PATINA_BLESS=1 cargo test -p patina-cal       # regenerate projects/demo/images/demo-ecm.bin after changing
                                              # the demo tables or demo-ecm.toml
cargo run -p patina-cli -- patch nissan-9gc4b-8gear --file 9GC4B.bin --out OUT.bin   # apply a patch
cargo run -p patina-cli -- flash write URI --file IMG --backup FILE   # prints the SHA-256 to confirm;
                                              # again with --confirm SHA256 to flash
cargo run --release -p patina-virtual --example reflash -- 9GC4B.bin   # D-N5 into the virtual ECM
cargo run -p patina-cli -- engine --demo      # headless engine on 127.0.0.1:7878
cargo run -p patina-cli -- permissions        # a Claude Code permission profile for the MCP tools
cargo run -p patina-cli -- monitor drive:jr913e  # live decoded bus view, no hardware
cargo run -p patina-bench [-- IMAGE]          # the virtual car (file dialog without IMAGE); its
                                              # wire: tcp:127.0.0.1:35000 (--wire URI, --headless S)
cargo run -p patina-bench -- IMAGE --mcp 7879  # the bench's own MCP endpoint (driver's seat,
                                              # inside view, recorder, captures, run_checks)
cargo run --release -p patina-bench -- IMAGE --check   # technician checks, unpaced, printed
cargo run -p patina-cli -- monitor tcp:127.0.0.1:35000              # Patina on the bench's wire
cargo run -p patina-obd --example wire -- "tcp:127.0.0.1:35000?mode=normal"   # live PIDs over it
cargo run -p patina-cli -- monitor slcan:COM5 --log drive.mf4   # SLCAN adapter, listen-only
                                              # (a stock-firmware CANable needs ?mode=normal)
```

New interface = implement the channel trait(s) + register an `AdapterKind`. New controller
of a known family = a definition file. New family = a vendor crate in `vendors/` implementing
`patina_vendor::Vendor`, added to the list in each app's `main.rs` (`patina-cli`, `patina-gui`,
`patina-bench`). Tests needing an image find it by software in the projects' `images/`
(`patina_re::rig::find_image`); nothing to set. Channels stay listen-only unless the URI says
`mode=normal`.

## State (2026-12-18)

Nothing has written to a real controller. Works on real files: tune projects, TunerPro (GM
P01 / P59 with community XDFs) and RomRaider interfaces, table editing, builds, patches, image
analysis over MCP (SH-2, SH-2A, CPU32). Works on a real vehicle: listing its modules
(`patina identify`) and reading an unknown controller (`patina flash memory`): the 2011 QX56's
VK56VD ECM (software 11LS2E, SH7059) read in full, every checksum holding, and in the emulator
starting and idling its engine in its virtual car (`projects/vk56vd-re7r01b/`). Simulator only: reflashing over a bus (the VK56DE ECM, software
9GC4B, through its own boot loader), the OBD-II scan tool (CAN, and J1850
to the virtual P59) and diagnostics over MCP, MDF 4 logs and their playback against tables, the
CANable driver. Controller images run on emulated boards with a simulated engine:
the 9GC4B in its vehicle (`patina-bench`, simulation sessions) and the GM P59 with its LQ4 and
4L80E; a Subaru 5EAT transmission controller (Denso, SH7058S) boots to its main loop on its
chip, sending nothing yet (`projects/tribeca-5eat/`). Details: `site/src/start/what-works-today.md`.

Current threads (`site/src/roadmap.md`, `notes/TODO.md`): the ZF 8HP70 behind the VK56DE ECM (the
D-N5 8-gear patch ported to the 9GC4B, run in the emulator, never flashed; next, read a real
8HP unit and an SH7254R rig); naming the 9GC4B's tables and enhanced data; the QX56 (its ECM's
tables against the 9GC4B's, its RE7R01B TCU's read path, which needs a reference first); a
first real capture of a running vehicle (only a key-on log so far).
