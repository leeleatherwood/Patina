# Adding an MCP tool

How Patina's MCP tools are grouped, named and given their arguments, and where a new one
goes in the code. Follow it for every tool you add or change, in the engine and on the
bench. If a new tool cannot follow it, change this page first.

The [MCP tools](../reference/mcp-tools.md) reference lists every tool the engine serves.
It is generated from the code. Why the tools are split by risk is explained in
[Permissions and tool tiers](../concepts/permissions.md).

## Where tools live

The engine's tools are one catalogue, `tools::all()`: the groups in
`crates/patina-engine/src/tools/` (each file's `TOOLS`: `session`, `image`, `project`,
`diagnostics`, in that order), then the simulation tools `SIM_TOOLS`. Each entry is a
`Tool` with a `name`, a `title`, a `tier`, a `description`, a `schema` function and a `run`
function. The work itself is mostly done in other files:

| File (under `crates/patina-engine/src/`) | What it holds |
|---|---|
| `tools/mod.rs` | the catalogue (`all`), `Tier`, `list` and `call` |
| `tools/session.rs` | the session tools, `list_definitions`, `read_definition`, `simulate_drive` and the flash tools' entry points |
| `tools/image.rs` | the image-analysis, definition and `create_project` entries and their schemas |
| `tools/project.rs`, `tools/diagnostics.rs` | the project and diagnostic entries |
| `diag.rs` (module `tool`) | the diagnostic tools: `connect_vehicle`, `list_modules`, `read_pids`, `clear_trouble_codes` and the rest |
| `flash.rs` | the flash engine behind `read_controller`, `read_memory`, `prepare_write` and `write_controller` |
| `discover.rs` | image analysis, `check_board`, the lookups, `find_references`, the definition and project tools; the shared `image_schema()` and `addr_schema()` |
| `discover32.rs` | routes the code tools by CPU; `sh_only` refuses CPU32 images for SH-2-only tools |
| `pidmap.rs` | `map_obd_pids`, `map_analog_inputs` |
| `project.rs` | the project tools: `list_versions`, `save_version`, `restore_version`, `create_variant`, `switch_variant` |
| `sim_session.rs` | `SIM_TOOLS`, the session registry (`Sims`) and the `SimRunner` trait each tool calls; the vehicle runner (an SH7058 image in its vehicle) |
| `sim_board.rs` | the board runner (a CPU32 rig, a controller named by hand, or `"bare"`) |

The bench's tools are separate. They live in `crates/patina-bench/src/mcp.rs` and are served
only when the bench runs with `--mcp PORT`. They are not in the catalogue, not in the
generated reference and not in `patina permissions`. Each sets its own hints there, and none
is destructive.

## Add a tool to the engine

1. Find the tool's group and name (below). Check the reference: if a tool already does the
   job, extend it instead.
2. Choose its tier (see [Tier = worst case](#tier--worst-case)).
3. Write its schema: an object with `additionalProperties: false`. Use the argument names
   from the [glossary](#arguments). Reuse `image_schema()` and `addr_schema()`.
4. Write its `run` function: `fn(&Engine, ClientId, &Value) -> Result<Value, String>`. Parse
   the arguments into a struct with `#[serde(deny_unknown_fields)]`. Return `Err` with a
   message that says why: the client gets it as an error result the AI can read.
5. Add the `Tool` entry to `TOOLS`, or to `SIM_TOOLS` for a simulation tool.
6. Regenerate the reference:

   ```sh
   PATINA_BLESS=1 cargo test -p patina-cli docs
   ```

   Without `PATINA_BLESS`, `cargo test -p patina-cli` fails while the reference is out of
   date. `patina permissions` needs no change: it reads each tool's tier.
7. Add tests in `crates/patina-engine/tests/`, then run `cargo test` and
   `cargo clippy --all-targets`.

## Groups

Each tool belongs to one group. Two tools in a group never do the same job. When a new tool
overlaps an old one, one absorbs the other.

| Group | Tools | What it works on |
|---|---|---|
| Session | `status`, `list_tables`, `read_table`, `read_selection`, `read_activity`, `edit_table`, `undo_change`, `propose_edits`, `accept_proposal`, `reject_proposal`, `focus`, `add_note` | the shared session: the draft, its views, its activity |
| Definitions and projects | `list_definitions`, `read_definition`, `port_definition`, `check_definition`, `update_definition`, `create_project`, `list_versions`, `save_version`, `restore_version`, `create_variant`, `switch_variant` | `defs/` and tune projects |
| Vehicle | `diagnostics_status`, `connect_vehicle`, `disconnect_vehicle`, `list_modules`, `read_supported_pids`, `read_pids`, `read_trouble_codes`, `read_freeze_frame`, `read_readiness`, `read_vehicle_info`, `open_enhanced_session`, `read_enhanced`, `close_enhanced_session`, `clear_trouble_codes`, `read_controller`, `read_memory`, `prepare_write`, `write_controller` | a real or virtual vehicle over its diagnostic connector |
| Image | `inspect_image`, `read_image`, `disassemble`, `find_tables`, `find_checksums`, `find_can_messages`, `find_references`, `trace_variable`, `decode_lookup`, `evaluate_lookup`, `compare_images`, `run_routine` | an image file, read as it is or one routine at a time |
| Board | `check_board` | an image booted once on its board, to find what the board model is missing |
| Simulation | `sim_*` | a whole image on its rig, in its vehicle, run by run |
| Bench | `status`, `set_controls`, `read_recording`, `record_log`, `save_state`, `run_checks` | the running virtual car, as the person at the bench |

Three tools sit outside these groups:

- `simulate_drive` runs the generic simulator built from definitions alone, with no image.
- `map_obd_pids` boots an image on its rig, like `check_board`, but it reports on the
  firmware (each PID's RAM variable), not on the board.
- `map_analog_inputs` boots it the same way and reports what the firmware reads on each
  analog input (the PIDs that follow it), to check or find the board's sensor wiring.

Inside the simulation group, each job has one tool:

| Job | Tool |
|---|---|
| start and end a session; list the open ones | `sim_open`, `sim_close`, `sim_list` |
| set inputs and run, a line per interval | `sim_run` (`set`, `schedule`, `until`) |
| choose what each line shows: values, the engine's truth, burns, who writes or reads an address, stops, pins, fault records | `sim_probe` |
| read the state now: values, a dump, faults, named values, registers, mailboxes, interrupts, the accesses kept | `sim_read` |
| ask a diagnostic request and gather the answer (ISO-TP on CAN, or J1850) | `sim_obd` |
| put raw frames on the diagnostic wire, with no protocol | `sim_send` |
| keep a point and go back to it | `sim_checkpoint`, `sim_restore` |
| key off and keep the controller's state for the next session | `sim_save_state` |

## Names

- `verb_object` in snake case, verb first: `read_pids`, `find_tables`, `trace_variable`.
- The simulation tools put the prefix `sim_` first: `sim_run`.
- A verb that several tools use keeps one meaning:
  - `list_`: many items, briefly. `read_`: the values of one thing. `inspect_`: a first look.
  - `find_`: a search of an image. `trace_`: follows data through code. `decode_` /
    `evaluate_`: work out one construct.
  - `run_`: executes code. `check_`: judges against a rule.
  - `edit_` / `update_` / `create_`: change the session or files. `write_` / `clear_`:
    change a controller.
- Other verbs name one job each: `simulate_drive`, `disassemble`, `compare_images`,
  `port_definition`, `map_obd_pids`, `map_analog_inputs`, `prepare_write`, `connect_` / `disconnect_vehicle`,
  `open_` / `close_enhanced_session`, the proposal tools, `focus`, `add_note`, and for a
  project's versions `save_version`, `restore_version`, `switch_variant`.
- No synonyms: one name per concept across every tool.

Existing exceptions: `status` (engine and bench) and `diagnostics_status` are nouns, not
`verb_object`.

## Arguments

| Name | Means | Do not call it |
|---|---|---|
| `image` | path of a controller image file | `path`, `file` |
| `other_image` | a second image to compare with | `other` |
| `controller` | a controller definition id, or `"bare"` where a chip alone is allowed | TOML text, a role |
| `definition` | a definition's TOML text | `controller` |
| `catalogue` | a table catalogue's TOML text | `tables_catalogue` |
| `role` | a controller's role in a vehicle or project: `ecm`, `tcu` | `slot`, `target`, `controller` |
| `version` | a project version: its number on the current variant, or its id | |
| `variant` | a project variant, by its name | `branch` |
| `project` | a tune project's folder | |
| `module` | a diagnostic address as `list_modules` gives it: `7E8`, `18DAF110`, `J1850-10` | `to`, a bare CAN id |
| `channel` | a channel URI, used exactly as given | |
| `vehicle` | a vehicle definition id, or `"none"` | |
| `session`, `checkpoint` | a simulation session's or checkpoint's name | `name` |
| `name` | only a label for something being created (a definition, a project) | an id to look up |
| `state` | a saved controller state: a name under `ecus/` in the project's `.patina/`, a folder, or `"none"` | |
| `fresh` | `"battery"` (RAM lost) or `"unit"` (EEPROM too) | |
| `cpu` | `sh2`, `sh2a` or `cpu32` (some tools also take a chip, such as `sh7058`); by default worked out from the image | |
| `address`, `size` | an address (a number, or hex text such as `"0x9b3c"`) and a width or length in bytes | `at`, `from` / `len`, `length` |
| `rationale` | why, on tools that change the draft or a definition | `reason`, `message` |
| `prediction` | what the next drive, log or write should show | |
| `limit` | at most this many results | `max`, `max_rows` |
| `count` | how many items to read or decode | |

Existing exceptions in the code:

- `check_board` takes `board` (a controller id, or `bare`) where `controller` would do.
- `read_definition` takes `id`, and `create_project` takes `definition_id`, for a definition
  id.
- `create_project` takes `vehicle` as free text (`2007 Titan, VK56DE`), not a definition id.
- `start` is an address in `run_routine` and a yes / no in `sim_open`.

### A value in memory

A value in memory uses the same names everywhere: `address`, `size`, `signed`, `scale`,
`offset`, `name`, `unit`. The value is raw × `scale` + `offset`. `sim_probe`'s `watch` takes
all seven. Other tools take the fields they need, under the same names:

| Where | Fields |
|---|---|
| `sim_probe` `watch` | `address`, `size`, `signed`, `scale`, `offset`, `name`, `unit` |
| `sim_read` `values` | `address`, `size`, `signed`, `scale`, `offset` |
| `sim_run` `until` | `address`, `size`, `signed`, or `name` instead of an address; plus `op` and `value` |
| `sim_run` `set.hold` | `address`, `value`, `mask` |
| `decode_lookup` / `evaluate_lookup` `inputs` | `address`, `size`, `value` |

The default `size` differs between tools. Each schema says its own.

A range is an address alone (one byte) or `{ address, size }`, as `sim_probe` takes in
`writes` and `reads`.

### Times and units

Times are in milliseconds of emulated time unless the description says otherwise. A time
argument carries `_ms` in its name: `duration_ms`, `every_ms`, `at_ms`, `timeout_ms`,
`boot_ms`. No seconds, no bare `ms`. Inside a `schedule`, each point is `[ms, value]`.

A value with a unit carries it in its name: `_c`, `_kpa`, `_v`, `_a`, `_nm`, `_kmh`,
`_rpm`, `_mpa`, `_mm2`. A fraction from 0 to 1 has no suffix: `pedal`, `throttle`, `brake`.
A road grade is rise over run: `grade`.

### Bytes

Bytes are hex text, two digits per byte. Separate bytes with spaces for readability: `"01 0c"`.
The tools also read them without spaces (`"010c"`).

### The driver's controls

The driver's controls have the same names and units wherever they appear. Three places take
them, and each takes a different set: `sim_run` `set` on a vehicle session, `sim_run` `set`
on the board runner, and the bench's `set_controls`. Each refuses a name it does not take.

| Control | `sim_run`, vehicle session | `sim_run`, board runner | bench `set_controls` |
|---|---|---|---|
| `key` | | yes | yes |
| `start` (crank until it runs) | yes | yes | yes |
| `starter` (held) | yes | yes | yes |
| `pedal`, `brake` | yes | yes | yes |
| `selector`: P R N D | yes | yes | yes |
| `selector`: another position the transmission has (3, 2, 1) | | yes | yes |
| `grade` | yes | yes | yes |
| `coolant_c`, `intake_c` | yes | yes | yes |
| `fuel_c`, `battery_v`, `baro_kpa`, `load_nm` | | yes | yes |
| `battery_rest_v`, `battery_a`, `steering_mpa` | | | yes |
| `throttle`, `hold_rpm` | | yes | |
| `speed_kmh` (a driver holding a road speed) | yes | | |
| `evap_leak_mm2` | yes | | |
| `pins`, `hold` | yes | yes | |
| `analog`, `frequency` | | yes | |
| `connect` | | a list of `{ node, on }` | one `{ node, on }` |

`sim_open` picks the runner. A vehicle session runs an SH7058 image that its signature
identifies, opened without `controller`. The board runner runs a CPU32 rig, a controller
named with `controller`, or `"bare"`.

## Tier = worst case

A tool's tier is the worst it can do, whatever its arguments. The tier sets the tool's MCP
hints. The tiers and their hints are listed in the reference under
[Tiers](../reference/mcp-tools.md#tiers).

- Observe and analyze tools write nothing. A simulation that starts from a saved state never
  saves it: saving is `sim_save_state`, a draft-tier tool, because it writes local files.
- Vehicle and write tools carry in their arguments what the approval must show: the channel
  or module they act on. `clear_trouble_codes` also carries the exact codes and what is
  erased. `write_controller` carries the whole plan: image, SHA-256, backup file and more. See
  [Permissions and tool tiers](../concepts/permissions.md).
