<!-- Generated from the code by `PATINA_BLESS=1 cargo test -p patina-cli docs`. Do not edit: change the code and generate it again. -->

68 tools, by tier.

## Observe tier

Reads the session, the definitions or a vehicle. A vehicle only answers; nothing on it changes.

MCP hints: `readOnlyHint: true`, `idempotentHint: true`.

| Tool | What it does |
|---|---|
| [`status`](#status) | Engine status |
| [`list_tables`](#list_tables) | List calibration tables |
| [`read_table`](#read_table) | Read a calibration table |
| [`read_selection`](#read_selection) | Read the person's selection |
| [`read_activity`](#read_activity) | Read session activity |
| [`list_definitions`](#list_definitions) | List definitions |
| [`read_definition`](#read_definition) | Read a definition |
| [`list_versions`](#list_versions) | List a project's versions |
| [`diagnostics_status`](#diagnostics_status) | Diagnostic connection status |
| [`list_modules`](#list_modules) | List the modules on the bus |
| [`read_supported_pids`](#read_supported_pids) | List supported OBD-II PIDs |
| [`read_pids`](#read_pids) | Read OBD-II PIDs |
| [`read_trouble_codes`](#read_trouble_codes) | Read trouble codes |
| [`read_freeze_frame`](#read_freeze_frame) | Read the freeze frame |
| [`read_readiness`](#read_readiness) | Read readiness monitors |
| [`read_vehicle_info`](#read_vehicle_info) | Read vehicle information |
| [`read_enhanced`](#read_enhanced) | Read enhanced parameters |

### `status`

**Engine status**

What the engine has loaded: definitions, draft tables, connected clients (and where each is focused), pending proposals and write plans.

No arguments.

### `list_tables`

**List calibration tables**

The draft's calibration tables: id, name, unit, axes, size and limits.

No arguments.

### `read_table`

**Read a calibration table**

Values of a table (or a rectangle of cells), with axis breakpoints, limits and the latest changes to it.

| Argument | Type | Required | Description |
|---|---|---|---|
| `cells` | object |  | A rectangle of cells: `rows` x `cols` starting at (`row`, `col`), counted from 0. Rows follow the y axis, columns the x axis. Omit for the whole table. |
| `table` | string | yes | — |

### `read_selection`

**Read the person's selection**

The cells the person last selected in the Patina GUI, with their values. Use when they say "this" or "what I selected".

No arguments.

### `read_activity`

**Read session activity**

Session events (edits, undos, proposals, notes, focus, write plans) by anyone, newest last. Use `since` with the last event number you saw.

| Argument | Type | Required | Description |
|---|---|---|---|
| `limit` | integer ≥ 1, ≤ 500 |  | At most this many (default 50, the latest). |
| `since` | integer ≥ 0 |  | Events after this number. |

### `list_definitions`

**List definitions**

Engines, transmissions, controllers, vehicles and CAN message sets Patina has definitions for.

| Argument | Type | Required | Description |
|---|---|---|---|
| `kind` | `"engines"` \| `"transmissions"` \| `"controllers"` \| `"vehicles"` \| `"messages"` |  | — |

### `read_definition`

**Read a definition**

The definition file (TOML) for one engine, transmission, controller, vehicle or message set, found by id or name. Facts carry evidence grades.

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Id or name. |
| `kind` | `"engines"` \| `"transmissions"` \| `"controllers"` \| `"vehicles"` \| `"messages"` | yes | — |

### `list_versions`

**List a project's versions**

A tune project's saved versions on its current variant (newest first), its variants, what was flashed, and how the session's draft differs from the latest version. Reads the project only.

| Argument | Type | Required | Description |
|---|---|---|---|
| `project` | string | yes | The tune project's folder. |

### `diagnostics_status`

**Diagnostic connection status**

The engine's diagnostic connection to a vehicle: whether one is open, its channel URI and adapter, who connected, and whether a vendor's enhanced session is open; also the adapters that can be opened and the vendor enhanced-diagnostics providers registered. The desktop app's scan tab uses the same connection.

No arguments.

### `list_modules`

**List the modules on the bus**

Which modules answer OBD-II on the connected bus (engine controller, transmission controller…): each by its CAN id (answers from 7E8–7EF, requests to 7E0–7E7; on a 29-bit vehicle answers from 18DAF1xx, requests to 18DAxxF1), or on J1850 by its node (J1850-10, requests to header 6C 10 F1), with the name it reports (mode 09). It tries 11-bit addressing, then 29-bit if nothing answers, and keeps the one the vehicle uses (diagnostics_status shows it). The other diagnostic tools take one of these ids as module; without it they broadcast and read the first module (7E8, or 18DAF110). Sends OBD requests the modules only answer.

No arguments.

### `read_supported_pids`

**List supported OBD-II PIDs**

The mode-01 PIDs a module reports as supported, with names and units where the standard catalogue has them. Sends OBD requests the module only answers.

| Argument | Type | Required | Description |
|---|---|---|---|
| `module` | string |  | Which module to ask, by its id from list_modules (e.g. "7E9", or "18DAF118" on a 29-bit vehicle; its request id works too). Default: a broadcast request, read from the first module (7E8, or 18DAF110 on a 29-bit vehicle; usually the engine controller). |

### `read_pids`

**Read OBD-II PIDs**

Read live mode-01 PIDs (engine speed, coolant temperature, fuel trims…) from a module: decoded value and unit, and the raw bytes. A PID the ECU refuses comes back with its error. Sends OBD requests the ECU only answers.

| Argument | Type | Required | Description |
|---|---|---|---|
| `module` | string |  | Which module to ask, by its id from list_modules (e.g. "7E9", or "18DAF118" on a 29-bit vehicle; its request id works too). Default: a broadcast request, read from the first module (7E8, or 18DAF110 on a 29-bit vehicle; usually the engine controller). |
| `pids` | array of integer or string | yes | Mode-01 PIDs: numbers (12) or hex strings ("0x0C"). read_supported_pids lists the ones the ECU has. |

### `read_trouble_codes`

**Read trouble codes**

A module's diagnostic trouble codes: stored (confirmed, mode 03), pending (mode 07) and permanent (mode 0A), each with a short standard meaning where known. Sends OBD requests the ECU only answers.

| Argument | Type | Required | Description |
|---|---|---|---|
| `kinds` | array of `"stored"` \| `"pending"` \| `"permanent"` |  | Which lists; default all three. |
| `module` | string |  | Which module to ask, by its id from list_modules (e.g. "7E9", or "18DAF118" on a 29-bit vehicle; its request id works too). Default: a broadcast request, read from the first module (7E8, or 18DAF110 on a 29-bit vehicle; usually the engine controller). |

### `read_freeze_frame`

**Read the freeze frame**

A module's freeze frame (mode 02): the code that triggered it and the PID values the ECU captured at that moment. Sends OBD requests the ECU only answers.

| Argument | Type | Required | Description |
|---|---|---|---|
| `frame` | integer ≥ 0, ≤ 255 |  | Frame number; default 0, the standard one. |
| `module` | string |  | Which module to ask, by its id from list_modules (e.g. "7E9", or "18DAF118" on a 29-bit vehicle; its request id works too). Default: a broadcast request, read from the first module (7E8, or 18DAF110 on a 29-bit vehicle; usually the engine controller). |

### `read_readiness`

**Read readiness monitors**

A module's I/M readiness monitors (mode 01 PID 01): MIL state, confirmed-code count, and which emissions monitors are supported and have run to completion since codes were last cleared. Sends OBD requests the module only answers.

| Argument | Type | Required | Description |
|---|---|---|---|
| `module` | string |  | Which module to ask, by its id from list_modules (e.g. "7E9", or "18DAF118" on a 29-bit vehicle; its request id works too). Default: a broadcast request, read from the first module (7E8, or 18DAF110 on a 29-bit vehicle; usually the engine controller). |

### `read_vehicle_info`

**Read vehicle information**

A module's identity (mode 09): VIN, calibration IDs, calibration verification numbers and ECU name; missing items come back empty. Sends OBD requests the module only answers.

| Argument | Type | Required | Description |
|---|---|---|---|
| `module` | string |  | Which module to ask, by its id from list_modules (e.g. "7E9", or "18DAF118" on a 29-bit vehicle; its request id works too). Default: a broadcast request, read from the first module (7E8, or 18DAF110 on a 29-bit vehicle; usually the engine controller). |
| `vin` | boolean |  | Ask for the VIN too (default true). With false it is never requested: use it when the answer will be shared. |

### `read_enhanced`

**Read enhanced parameters**

Read the manufacturer-enhanced parameters through the open enhanced session, from the module it is open on (open_enhanced_session first): named and decoded where identified, raw bytes otherwise. Keeps that session alive; changes nothing else.

No arguments.

## Analyze tier

Computes without changing anything: image analysis, simulation.

MCP hints: `readOnlyHint: true`, `idempotentHint: true`.

| Tool | What it does |
|---|---|
| [`simulate_drive`](#simulate_drive) | Simulate a drive |
| [`inspect_image`](#inspect_image) | Inspect an image |
| [`disassemble`](#disassemble) | Disassemble |
| [`find_tables`](#find_tables) | Find tables |
| [`find_checksums`](#find_checksums) | Find checksums |
| [`read_image`](#read_image) | Read an image's values |
| [`find_can_messages`](#find_can_messages) | Find CAN messages |
| [`check_board`](#check_board) | Check a board |
| [`run_routine`](#run_routine) | Run a routine |
| [`map_obd_pids`](#map_obd_pids) | Map OBD-II PIDs to RAM |
| [`map_analog_inputs`](#map_analog_inputs) | Map analog inputs to PIDs |
| [`decode_lookup`](#decode_lookup) | Decode a table lookup |
| [`evaluate_lookup`](#evaluate_lookup) | Evaluate a table lookup |
| [`find_references`](#find_references) | Find references |
| [`trace_variable`](#trace_variable) | Trace a RAM variable |
| [`compare_images`](#compare_images) | Compare two images |
| [`port_definition`](#port_definition) | Port a definition |
| [`check_definition`](#check_definition) | Check a definition |
| [`sim_open`](#sim_open) | Open a simulation session |
| [`sim_run`](#sim_run) | Run a simulation session |
| [`sim_probe`](#sim_probe) | Set a session's probes |
| [`sim_checkpoint`](#sim_checkpoint) | Checkpoint a session |
| [`sim_restore`](#sim_restore) | Restore a checkpoint |
| [`sim_read`](#sim_read) | Read a session's memory |
| [`sim_obd`](#sim_obd) | Ask a session over OBD |
| [`sim_send`](#sim_send) | Send a frame to a simulation |
| [`sim_list`](#sim_list) | List simulation sessions |
| [`sim_close`](#sim_close) | Close a simulation session |

### `simulate_drive`

**Simulate a drive**

Run the launch-and-cruise drive in the simulator for a vehicle (optionally with another transmission) and report shifts, torque cuts, what the ECM understood, DTCs and faults. Built from definitions; touches nothing.

| Argument | Type | Required | Description |
|---|---|---|---|
| `ratio_plausibility` | boolean |  | Turn the ECM's hypothetical ratio-plausibility monitor on or off. |
| `transmission` | string |  | Put this transmission in instead (its id in defs/transmissions/). |
| `true_gears` | boolean |  | TCU reports real gear numbers. |
| `vehicle` | string |  | Vehicle definition (default: the first whose transmission has a controller of its own). |
| `virtual_cap` | integer ≥ 1 |  | TCU reports gears above this as this gear. |

### `inspect_image`

**Inspect an image**

Size, fill bytes, the ID-like text and the processor of a controller image file: the first look at an image no definition describes. Reads the image file only.

| Argument | Type | Required | Description |
|---|---|---|---|
| `image` | string | yes | Path of the controller image file (a whole flash image, e.g. a .bin read from the controller). |
| `min_length` | integer ≥ 3 |  | Shortest text run listed (default 5). |

### `disassemble`

**Disassemble**

Decode the code of a controller image from an address: Renesas SH-2 / SH-2A (constants loaded from literal pools shown with their values) or Motorola CPU32 (MC68332 / MC68336). The CPU is the one given, else the one of the controller definition that identifies the image, else the one its vector table shows (cpu_reason says which). Reads the image file only.

| Argument | Type | Required | Description |
|---|---|---|---|
| `address` | integer or string | yes | Where to start: a number, or hex text such as "0x9b3c". |
| `count` | integer ≥ 1, ≤ 400 |  | Instructions (default 40). |
| `cpu` | `"sh2"` \| `"sh2a"` \| `"cpu32"` |  | The instruction set: sh2 (SH-2 / SH-2E: SH7055, SH7058), sh2a (SH7254R) or cpu32 (MC68332 / MC68336). Default: the controller definition that identifies the image, else its vector table. |
| `image` | string | yes | Path of the controller image file (a whole flash image, e.g. a .bin read from the controller). |

### `find_tables`

**Find tables**

Every table the code of a controller image looks up through a lookup routine, with its axes (address, element size, values), the values it is looked up with, and how each routine takes its arguments. CPU32 images: routines most of whose calls pass a pointer into the data in one register (each pointer a table, with the call's constants such as a row length and the RAM values looked up), and tables read by tbl instructions. The starting point for a definition. Reads the image file only.

| Argument | Type | Required | Description |
|---|---|---|---|
| `address` | integer or string |  | Only tables in a range: its first address (default 0): a number, or hex text such as "0x9b3c". |
| `cpu` | `"sh2"` \| `"sh2a"` \| `"cpu32"` |  | The instruction set: sh2 (SH-2 / SH-2E: SH7055, SH7058), sh2a (SH7254R) or cpu32 (MC68332 / MC68336). Default: the controller definition that identifies the image, else its vector table. |
| `image` | string | yes | Path of the controller image file (a whole flash image, e.g. a .bin read from the controller). |
| `size` | integer |  | Only tables in a range: its bytes from address (default: to the end). |

### `find_checksums`

**Find checksums**

Checksums that hold on a controller image, found from the stored values alone (32-bit sum and exclusive-or pairs, over the whole image or a range). Reads the image file only.

| Argument | Type | Required | Description |
|---|---|---|---|
| `image` | string | yes | Path of the controller image file (a whole flash image, e.g. a .bin read from the controller). |

### `read_image`

**Read an image's values**

Raw values from a controller image: bytes, 16- or 32-bit big-endian values, optionally in rows; optionally whether an axis (a rising run) starts there. Reads the image file only.

| Argument | Type | Required | Description |
|---|---|---|---|
| `address` | integer or string | yes | First value: a number, or hex text such as "0x9b3c". |
| `axis` | boolean |  | Also report the rising run (axis) starting here. |
| `columns` | integer ≥ 1 |  | Values per row. |
| `count` | integer ≥ 1, ≤ 4096 | yes | — |
| `image` | string | yes | Path of the controller image file (a whole flash image, e.g. a .bin read from the controller). |
| `size` | `1` \| `2` \| `4` |  | Bytes per value, big-endian (default 1). |

### `find_can_messages`

**Find CAN messages**

Which CAN messages a controller's image sends and receives: tables of identifiers (plain or in HCAN register layout) found from the messages Patina's message sets know, with each entry's direction and length learned from those known messages and applied to the rest. With trace (or ids / direction), also what the code does with them. Received: each message's buffer, the routines unpacking it, and for every byte the RAM variables it is stored in (with the arithmetic) and the constants it is compared with. Sent: the routine filling the message and its signals — the bits each occupies and the RAM variables, calibration values and arithmetic that fill them, like a message database built from the code. With other_image, the same for another image and the differences (per message; traced, per byte received and per signal sent), e.g. an ECM built for one transmission against one built for another. SH-2 images. Reads the image files only.

| Argument | Type | Required | Description |
|---|---|---|---|
| `direction` | `"received"` \| `"sent"` \| `"both"` |  | Which of the table's messages to follow by default (default both). |
| `ids` | array of integer or string |  | Messages to follow (default: every message in the controller's message table). |
| `image` | string | yes | Path of the controller image file (a whole flash image, e.g. a .bin read from the controller). |
| `message_set` | string |  | Start from this message set only (default: all). |
| `other_image` | string |  | Another image file to compare with. |
| `role` | string |  | The image's controller role, as a message set names senders: ecm, tcu (default ecm). |
| `trace` | boolean |  | Also follow what the code does with each message (default false; implied by ids or direction). |

### `check_board`

**Check a board**

What a controller image is missing from its simulated board, in one run: boot it on its rig (any board the definitions describe, SH7058 or CPU32; or a bare SH7058) for an emulated time and report the loops the CPU spins in (with the instructions, the masks they test and each address they poll, marked when it is a peripheral register the chip model keeps as plain storage: hardware not modelled), the vectors with a handler of their own whose interrupt never came (a timer, capture or serial source not raised), the peripheral registers used that no model behaves for, the gaps between the board watchdog's feeds (and when it would reset the processor), the frames sent per identifier, and the OBD-II trouble codes it reports (modes 03 / 07 on its diagnostic wire). Give it frames on the way (e.g. a diagnostic request that hands it to its boot loader) and, on an SH7058, timers to take off the chip to see what depends on them. With a capture of the real vehicle's bus, compares the frames it sent with the real controller's. The first step of bringing a controller up (the bring-up guide, site/src/howto/bring-up.md). Reads the image file (and the capture) only; a fresh unit, nothing kept.

| Argument | Type | Required | Description |
|---|---|---|---|
| `board` | string |  | The board: by default the rig whose software signature the image holds (defs/); a controller id to use that controller's board; bare for an SH7058 with nothing around it. |
| `capture` | string |  | A candump log (candump -l) of the real vehicle's bus: each identifier the run sent is compared with the log's (period, length, the bytes that hold one value), and the log's other identifiers listed. Checks the emulated controller against the real one. |
| `codes` | boolean |  | Ask for its trouble codes (modes 03 and 07) after the run (default true). |
| `duration_ms` | number |  | Emulated milliseconds to run from reset (default 2000, at most 60000). |
| `frames` | array of object |  | Frames to give the controller during the run, on its diagnostic wire. CAN: id (default 0x7e0) and data (hex, up to 8 bytes), or request (service and bytes, hex, sent as one ISO-TP single frame padded to 8), controller (default the diagnostic one). J1850: data (the whole frame, header first, no CRC) or request (after the functional header 68 6A F1). |
| `image` | string | yes | Path of the controller image file (a whole flash image, e.g. a .bin read from the controller). |
| `without_timers` | array of string |  | SH7058: timers (ATU channels by name: 1, 1B, 3, 4, 5, 11 …) taken off the chip for the run, to see what needs them. |

### `run_routine`

**Run a routine**

Run one routine of a controller image in an SH-2/SH-2E or CPU32 interpreter (the image's CPU, as disassemble settles it), from the registers and memory you give, and report what it did: where it stopped, final registers, the memory it wrote (final values and in order), the memory it read that nothing set (its inputs, read as fill), the calls it made, and optionally an instruction trace with the registers each changed. Use it to see what code does with given values (e.g. a CAN handler fed a gear code), to check what static tracing inferred, or to compare a patched routine with stock (memory inside the image patches a copy). Calls run in full unless stubbed; chip hardware is not modelled. Reads the image file only.

| Argument | Type | Required | Description |
|---|---|---|---|
| `cpu` | `"sh2"` \| `"sh2a"` \| `"cpu32"` |  | The instruction set: sh2 (SH-2 / SH-2E: SH7055, SH7058), sh2a (SH7254R) or cpu32 (MC68332 / MC68336). Default: the controller definition that identifies the image, else its vector table. |
| `fill` | integer |  | What memory nothing set reads as (default 0). |
| `image` | string | yes | Path of the controller image file (a whole flash image, e.g. a .bin read from the controller). |
| `max_steps` | integer |  | Most instructions to run (default 200000). |
| `memory` | array of object |  | Memory to set before the run: RAM, hardware registers, or (inside the image) a patch to a copy. |
| `registers` | object |  | Starting registers: r0-r15 (sp is r15, by default from the image's reset vector), pr, gbr, vbr, mach, macl, fpul, fr0-fr15 (bits), sr. Arguments go in r4-r7. |
| `start` | integer or string | yes | Where the routine starts: a number, or hex text such as "0x9b3c". |
| `stop_at` | array of integer or string |  | End the run when one of these is reached. |
| `stubs` | array of object |  | Called addresses not to run: the call returns at once with r0 set. |
| `trace` | integer |  | Keep this many executed instructions with the registers each changed (default 0, at most 5000). |

### `map_obd_pids`

**Map OBD-II PIDs to RAM**

Which RAM variable each OBD-II mode 01 PID of a controller image answers from, and its scale in the PID's standard unit — engine speed, coolant, air flow, throttle and the rest named in the controller's own memory in one call. Runs the image on its rig (key on, engine stopped) and asks it over its diagnostic bus (CAN or J1850), logging which code reads which RAM while it answers and holding candidates at chosen values to see the answer move, then fitting value = per_count × raw + offset. Works on any rig the definitions describe (SH7058 or CPU32). Takes from seconds to a few minutes of host time (all supported PIDs; give pids to ask fewer). Reads the image file only.

| Argument | Type | Required | Description |
|---|---|---|---|
| `boot_ms` | number |  | Emulated ms to run before asking (default 2000). |
| `image` | string | yes | Path of the controller image file (a whole flash image, e.g. a .bin read from the controller). |
| `pids` | array of integer |  | The PIDs to map (numbers, e.g. 12 for 0C); default every supported one but the support bitmaps. |
| `vehicle` | string |  | A vehicle definition id to run the controller in (its bus carries the diagnostic wire), or "none" (default: the one vehicle whose definition runs this controller). |

### `map_analog_inputs`

**Map analog inputs to PIDs**

What a controller reads on each of its analog inputs, asked of the controller itself: runs the image on its rig (key on, engine stopped), sets one A/D input at a time low and high in place of the definition's sensor there (on an input behind the board's analog multiplexer, every position at once, then each alone), and reports the OBD-II mode 01 PIDs whose answers follow it, each read across the input's range (volts against the PID's value: the sensor's curve as the controller sees it), beside what the controller's definition wires to that input. Use it to find a board's sensor wiring, or to check a definition copied from another board. Works on any rig the definitions describe (SH7058 or CPU32) that answers mode 01 over CAN or J1850. Takes a minute or more of host time for every input (give channels to sweep fewer). Reads the image file only.

| Argument | Type | Required | Description |
|---|---|---|---|
| `boot_ms` | number |  | Emulated ms to run before the sweep (default 2000). |
| `channels` | array of integer |  | The analog inputs to sweep, by number (5 for AN5); default every one the chip has. |
| `image` | string | yes | Path of the controller image file (a whole flash image, e.g. a .bin read from the controller). |
| `pids` | array of integer |  | The PIDs to ask (numbers, e.g. 73 for 49); default every supported one but the support bitmaps and status PIDs. |
| `vehicle` | string |  | A vehicle definition id to run the controller in (its bus carries the diagnostic wire), or "none" (default: the one vehicle whose definition runs this controller). |

### `decode_lookup`

**Decode a table lookup**

What one table lookup of a controller image is: given the call to the interpolation routine (or the table's address), the table's address, rows, columns, element size and sign and its values, and for each axis the RAM inputs moving it with the raw input value at every breakpoint and a linear fit. On CPU32 images learned by running the firmware (caller, interpolation on synthetic tables, inputs swept), following position variables to the routines computing them — there the breakpoints are in the physical inputs (speed, load…) and the axis length is the code's clamp; on SH-2E images from the breakpoint arrays find_tables finds. Use it to name a table and its axes, to check a definition, or before evaluate_lookup. Values are raw. Reads the image file only.

| Argument | Type | Required | Description |
|---|---|---|---|
| `call` | integer or string |  | The call to the interpolation routine, e.g. 0x39fd4 (find_references on the routine lists its calls): a number, or hex text such as "0x9b3c". |
| `cpu` | string |  | sh2 or cpu32 (or a chip); default: from the image's definition. |
| `image` | string | yes | Path of the controller image file (a whole flash image, e.g. a .bin read from the controller). |
| `inputs` | array of object |  | RAM inputs set before the caller runs (others read 0): to reach the call, or the values to evaluate at. |
| `table` | integer or string |  | Instead of call: the table's address (the first call passing it is used; the others are listed). |

### `evaluate_lookup`

**Evaluate a table lookup**

The value the firmware's own code computes at a table lookup for stated RAM inputs: the caller run from its start with them, then the interpolation routine — clamps, rounding and interpolation exactly as the controller does them — with where it looked (row and column, fractions included). CPU32 images. Reads the image file only.

| Argument | Type | Required | Description |
|---|---|---|---|
| `call` | integer or string |  | The call to the interpolation routine, e.g. 0x39fd4 (find_references on the routine lists its calls): a number, or hex text such as "0x9b3c". |
| `cpu` | string |  | sh2 or cpu32 (or a chip); default: from the image's definition. |
| `image` | string | yes | Path of the controller image file (a whole flash image, e.g. a .bin read from the controller). |
| `inputs` | array of object |  | RAM inputs set before the caller runs (others read 0): to reach the call, or the values to evaluate at. |
| `table` | integer or string |  | Instead of call: the table's address (the first call passing it is used; the others are listed). |

### `find_references`

**Find references**

Every instruction of a controller image that uses an address or a range: reads, writes, read-modify-writes, its address taken (an immediate, a literal pool, lea / pea), calls and jumps into it — with the routine each sits in, how the address is formed (an address register holding a constant, indexed from a table base, a pointer a caller passes, GBR), the values known in registers and stack slots at each call (a lookup routine's table and size, RAM values read just before), and the instructions around it. Works on SH-2E and CPU32 (68k) images; the processor comes from the image's definition, or give cpu. Use it to find what writes a RAM variable, who reads a calibration value or table, who calls a routine and with what (give the routine's address). Reads the image file only.

| Argument | Type | Required | Description |
|---|---|---|---|
| `address` | integer or string | yes | The address (RAM, calibration, chip register or routine), e.g. "0xFFA0E6". |
| `context` | integer |  | Instructions shown before and after each (default 2, at most 8). |
| `cpu` | string |  | sh2, sh2a or cpu32 (or a chip: sh7058, mc68336…); default: from the image's definition. |
| `image` | string | yes | Path of the controller image file (a whole flash image, e.g. a .bin read from the controller). |
| `limit` | integer |  | At most this many references (default 100, at most 500). |
| `offset` | integer |  | Skip this many references first (default 0): the next page of a truncated answer. |
| `size` | integer |  | Bytes from the address that count (default 1): 2 for a word variable, a table's length for any access inside it. |

### `trace_variable`

**Trace a RAM variable**

Where a RAM variable's value comes from: every routine storing to it, what each stored value is computed from (RAM variables, calibration values, routine results, and the arithmetic), and the routines reading it with what each does with the value (its tests, optionally of one bit, and where it stores what it makes from it). With depth, the RAM variables it is computed from are traced the same way, back toward sensors and calculations. Use it to learn what a variable is (a signal a message carries, a table's input) or what a patch would have to compute. Reads the image file only. CPU32 images: every instruction writing the variable (with the value a plain store puts there) and reading it (with the instructions that follow), instruction by instruction rather than as expressions.

| Argument | Type | Required | Description |
|---|---|---|---|
| `address` | integer or string | yes | The variable's RAM address: a number, or hex text such as "0x9b3c". |
| `bit` | integer |  | Show only the readers' tests of this bit of the variable (0 = lowest). |
| `cpu` | `"sh2"` \| `"sh2a"` \| `"cpu32"` |  | The instruction set: sh2 (SH-2 / SH-2E: SH7055, SH7058), sh2a (SH7254R) or cpu32 (MC68332 / MC68336). Default: the controller definition that identifies the image, else its vector table. |
| `depth` | integer |  | Levels of source variables to follow (default 1, at most 4). |
| `image` | string | yes | Path of the controller image file (a whole flash image, e.g. a .bin read from the controller). |
| `size` | `1` \| `2` \| `4` |  | Its width in bytes (default 2). |

### `compare_images`

**Compare two images**

Which tables one image's code looks up have no counterpart in another image (a sibling calibration, an older version): each is searched for by identical bytes, the same lookup, or its position between tables found. The ones without a counterpart, with their axes and inputs, are what the first image adds or changed beyond recognition. Reads the image files only.

| Argument | Type | Required | Description |
|---|---|---|---|
| `image` | string | yes | Path of the controller image file (a whole flash image, e.g. a .bin read from the controller). |
| `list_matched` | boolean |  | Also list each table's counterpart. |
| `other_image` | string | yes | The image file to compare with. |

### `port_definition`

**Port a definition**

Carry a definition made for one image (a tune project's, or a definition file with its image) over to a related image: each table and axis is found again (identical bytes, the same lookup, or its position between tables already found), checksums are found on the new image, and the result is checked as a project would check it. Returns the new definition text, how each table was placed, and what was left out and why. Reads files only.

| Argument | Type | Required | Description |
|---|---|---|---|
| `from_catalogue` | string |  | …its table catalogue TOML file, if any… |
| `from_definition` | string |  | Instead of a project: a controller definition TOML file… |
| `from_image` | string |  | …and the image it was made for. |
| `from_project` | string |  | Tune project whose definition (and stock image) to carry over. |
| `id_at` | integer or string |  | Where the new image keeps its calibration ID (see inspect_image): a number, or hex text such as "0x9b3c". |
| `id_len` | integer ≥ 1, ≤ 32 |  | Length of the calibration ID. |
| `image` | string | yes | Path of the controller image file (a whole flash image, e.g. a .bin read from the controller). |
| `name` | string |  | Name for the new definition. |
| `role` | string |  | The project's controller by role (ecm, tcu), when it has several. |

### `check_definition`

**Check a definition**

Check a controller definition (TOML) against an image the way a project checks its stock image: size, checksums, decoding every table, and the round trip. Returns each table's shape and value range, or the first problem. Reads files only.

| Argument | Type | Required | Description |
|---|---|---|---|
| `catalogue` | string |  | Table catalogue TOML for tables the library does not have. |
| `definition` | string | yes | The controller definition, TOML text (with a [calibration] section). |
| `image` | string | yes | Path of the controller image file (a whole flash image, e.g. a .bin read from the controller). |

### `sim_open`

**Open a simulation session**

Boot a controller image on its rig (the board, wiring and engine its definition gives) inside its vehicle (the buses, transmission and other modules), from the ECM's saved state, and keep it open for sim_run / sim_probe / sim_obd / sim_checkpoint. Every chip Patina emulates: an SH7058 image the definitions identify runs in its vehicle (runner "vehicle": checkpoints are copies of the machine); a CPU32 image (with its J1850 link and the transmission it shifts), a controller named by hand, or controller "bare" (the chip alone, for an image no definition describes yet) runs on the board runner (runner "board": checkpoints replay the inputs). Emulated time moves only in sim_run, so every session is exactly repeatable. Gives the session's name and, in a vehicle, the fault records set at boot with their trouble codes. A session is for working towards something: reach a moment once, checkpoint it, then probe and try things from there.

| Argument | Type | Required | Description |
|---|---|---|---|
| `controller` | string |  | A controller definition's id to run the image on instead of the one its software signature picks, or "bare" (the chip alone: an image no definition describes yet). Either opens the board runner. |
| `fresh` | `"battery"` \| `"unit"` |  | Start the state over: as after a battery disconnect (RAM lost) or as a new unit (EEPROM too). |
| `gear_report` | string |  | How the vehicle's transmission reports gears: "true" or "virtual:N" (default: its definition's). |
| `image` | string | yes | Path of the controller image file (a whole flash image, e.g. a .bin read from the controller). |
| `session` | string |  | A name for the session (default s1, s2, ...). |
| `start` | boolean |  | Start the engine after boot: key on for 2 s, then the starter turns until the engine runs (at most 4 s). Default: true on the vehicle runner, false on the board runner. false: key on, engine stopped, as for protocol work or reprogramming. |
| `state` | string |  | The ECM's saved state to start from: a name (ecus/&lt;name&gt; in the project's .patina folder), a folder, or "none" (a fresh unit). Default: ecus/&lt;image file name&gt; there. Only read here; sim_save_state writes it. |
| `vehicle` | string |  | The vehicle definition around the controller (its buses, transmission and modules), or "none" for the controller alone. Default: the one vehicle definition that runs this controller. |

### `sim_run`

**Run a simulation session**

Run an open session for a time (or only set inputs, duration_ms 0), as fast as the emulator goes, with the driver's inputs set and scheduled (pedal, brake, selector, road grade, a held road speed, coolant and intake temperatures, port input bits, RAM bytes held, the starter (a restart after a stall); on the board runner also the key, analog inputs, frequency inputs, engine load and the vehicle's modules plugged or pulled), optionally until a RAM value, a named value or the engine speed meets a condition. Gives a line every interval: engine speed, pedal, plate, throttle duty, lambda, advance, air, load, road speed, cam phasers, catalyst oxygen, the transmission's state, and what the probes saw (sim_probe: the controller's own variables scaled and named beside the engine's true state by name — its estimates against the truth through a start, a pedal step, a shift —, the burns of each interval, writers of an address, registers at a pc, output pins, fault records that changed with their codes).

| Argument | Type | Required | Description |
|---|---|---|---|
| `duration_ms` | number | yes | Emulated ms to run (at most 600000; 0: only set the inputs). |
| `every_ms` | number |  | A line every this many emulated ms (default duration_ms / 20, at least 100). |
| `schedule` | object |  | Changes during the run, each from its time (ms from the run's start) on. |
| `session` | string | yes | The session's name, from sim_open. |
| `set` | object |  | Inputs set before the run, held until changed. A vehicle session takes start, starter, pedal, brake, selector, grade, speed_kmh, coolant_c, intake_c, evap_leak_mm2, pins and hold; the board runner all but speed_kmh and evap_leak_mm2. |
| `until` | object |  | End the run early when this holds (checked every emulated ms on the board runner, at each line on a vehicle session). |

### `sim_probe`

**Set a session's probes**

Choose what each sim_run line shows: the controller's variables to watch (RAM, on-chip or external chip registers, scaled and named: value = raw x scale + offset), the simulated engine's true state by name (speed, manifold pressure, air flow, mixture, a cylinder's air, wall film…) to put beside them, the burns of each interval (summary or each), addresses whose writers (instruction and value) to report, instruction addresses to stop at and show registers, output pin activity, and fault record changes with their trouble codes. Gives the probes now set.

| Argument | Type | Required | Description |
|---|---|---|---|
| `burns` | `"none"` \| `"summary"` \| `"each"` |  | The burns of each line's interval: summary (count, misfires, mean lambda and advance), each (also every burn: cylinder, fuel and air mg, the injector pulses that made its fuel in ms, lambda, advance, misfire) or none (default). |
| `clear` | boolean |  | Drop the watches, written addresses and stops set so far first. |
| `engine` | array of `"rpm"` \| `"maf_gps"` \| `"throttle"` \| `"pedal"` \| `"map_kpa"` \| `"lambda"` \| `"air_mg"` \| `"film_mg"` \| `"load_nm"` \| `"coolant_c"` \| `"intake_c"` \| `"port_c"` \| `"battery_v"` \| `"battery_a"` \| `"injector_dead_ms"` \| `"baro_kpa"` \| `"fuel_c"` \| `"steering_mpa"` \| `"rail_mpa"` \| `"pump_share"` |  | The simulated engine's true state shown on every line, by name (replaces the list): beside the controller's own estimates in watch. |
| `pins` | boolean |  | Show the output pins that changed on each line (not injectors and coils): busy ones as a count and share of time high, quiet ones as each change. |
| `reads` | array of integer or string or object |  | Addresses or ranges whose reads are reported the same way (device registers too, as the code reads them): who reads a flag, a sensor input, a register. |
| `records` | boolean |  | Show the fault records that changed on each line, with their trouble codes (the software definition's [sim.software.faults]). |
| `session` | string | yes | The session's name, from sim_open. |
| `stops` | array of integer or string |  | Instruction addresses: on each line, the registers the last time each was reached in the interval. |
| `watch` | array of object |  | The controller's variables shown on every line (RAM, on-chip or, on CPU32 boards, external chip registers): value = raw x scale + offset. |
| `writes` | array of integer or string or object |  | Addresses or ranges ({address, size} up to 65536 bytes) whose writes are reported with the instruction (pc) that made each: on a vehicle session's lines, per address and pc with the last value and a count; on a board session kept in time order for sim_read (watched_since_ms). |

### `sim_checkpoint`

**Checkpoint a session**

Keep the session as it is now under a name — on a vehicle session a copy of the whole machine (processor, memory, chip and its devices, the engine, the vehicle's buses and nodes, inputs and probes), on the board runner a point in its input log. sim_restore goes back to it as often as needed: reach a rare moment (a monitor's test minutes into a drive) once, then try each probe or change from there (in seconds from a copy; a board session replays to it). Either way it runs on exactly as the original would.

| Argument | Type | Required | Description |
|---|---|---|---|
| `checkpoint` | string | yes | The checkpoint's name (replaces one of that name). |
| `session` | string | yes | The session's name, from sim_open. |

### `sim_restore`

**Restore a checkpoint**

Put a session back to one of its checkpoints (the checkpoint is kept for later restores). What the session did since is dropped.

| Argument | Type | Required | Description |
|---|---|---|---|
| `checkpoint` | string | yes | — |
| `session` | string | yes | The session's name, from sim_open. |

### `sim_read`

**Read a session's memory**

Read an open session now: memory or on-chip register values, a block of memory as hex, every fault record set with its trouble code, and the RAM values its software definition names.

| Argument | Type | Required | Description |
|---|---|---|---|
| `can` | boolean |  | Board runner: CAN frames sent per id with their period, J1850 frames sent, and each vehicle bus's nodes and traffic. |
| `cylinders` | boolean |  | Board runner: the engine's last two firings of each cylinder (advance, dwell, fuel, air, lambda, work). |
| `dump` | object |  | A block of memory as hex lines (at most 16384 bytes). |
| `faults` | boolean |  | Every fault record not clear, with its trouble code. |
| `interrupts` | boolean |  | The interrupts taken, per vector. |
| `mailboxes` | boolean |  | SH7058: the CAN controllers' mailboxes in use (identifier, send or receive). |
| `named` | boolean |  | The RAM values the software definition names, scaled. |
| `pins` | boolean |  | Board runner: every output pin with its level, changes and last edges. |
| `registers` | boolean |  | The CPU's registers. |
| `session` | string | yes | The session's name, from sim_open. |
| `values` | array of object |  | Memory or on-chip registers to read (big-endian), optionally signed and scaled (value = raw × scale + offset). |
| `watched_since_ms` | number |  | Board runner: the accesses kept (sim_probe writes and reads, each with its pc, value and time) after this emulated time; without it, all kept (the last 2000). |

### `sim_obd`

**Ask a session over OBD**

Send an OBD-II / diagnostic request on the simulated vehicle's diagnostic connector, as a scan tool would, and run until the answers are in: CAN for an SH7058 vehicle session (single-frame request; multi-frame answers gathered with flow control), J1850 VPW for a CPU32 board (functional 68 6A F1, or to one node). Decodes monitors (01 01), trouble codes (03 / 07 / 0A) and negative answers. The vehicle runs on meanwhile with its inputs as they are.

| Argument | Type | Required | Description |
|---|---|---|---|
| `module` | string |  | The one module to ask, as the diagnostic tools name it: CAN 7E0-7E7 (or its answer id 7E8-7EF), J1850 a node (J1850-10, the engine controller). Default: all modules (CAN 7DF, J1850 functional 68 6A F1). |
| `request` | string | yes | The request's bytes in hex, 1 to 7 (a single frame), e.g. "01 01" (monitors), "03" (stored codes), "07" (pending), "01 0c" (rpm), "09 02" (VIN). |
| `session` | string | yes | The session's name, from sim_open. |
| `timeout_ms` | number |  | Emulated ms to wait (default 1000). |

### `sim_send`

**Send a frame to a simulation**

Put one raw frame, any identifier and bytes, on an open session's diagnostic wire, as a tester would for protocol work that sim_obd does not form (a frame to another identifier, a consecutive or flow-control frame, a boot loader's own frames), and with timeout_ms run until the controller answers. CAN on an SH7058 vehicle session (multi-frame answers get flow control); J1850 on a CPU32 board (the whole frame, header first). Returns the answers with their emulated time and the other frames counted per identifier. Diagnostic requests (a session switch, security access, OBD-II) are sim_obd's. Changes only the simulation.

| Argument | Type | Required | Description |
|---|---|---|---|
| `answer_id` | integer or string |  | CAN: the identifier its answer comes with (default the request's + 8; 0x7E8-0x7EF for 0x7DF): a number, or hex text such as "0x9b3c". |
| `data` | string | yes | The frame's bytes, hex: CAN up to 8 (an ISO-TP single frame starts with its length, e.g. "02 10 85"); J1850 the whole frame, header first (no CRC). |
| `id` | integer or string |  | CAN identifier (default 0x7E0): a number, or hex text such as "0x9b3c". |
| `session` | string | yes | The session's name, from sim_open. |
| `timeout_ms` | number |  | Then run until the controller answers, at most this long, emulated ms (default 0: only send). |

### `sim_list`

**List simulation sessions**

The open simulation sessions: image, vehicle, controller, emulated time and checkpoints.

No arguments.

### `sim_close`

**Close a simulation session**

Close a session and drop its checkpoints (nothing is saved; sim_save_state first to keep the ECM's state).

| Argument | Type | Required | Description |
|---|---|---|---|
| `session` | string | yes | The session's name, from sim_open. |

## Draft tier

Changes the session's draft, its views or a project's files. Never touches a vehicle.

MCP hints: `readOnlyHint: false`, `destructiveHint: false`.

| Tool | What it does |
|---|---|
| [`edit_table`](#edit_table) | Edit the draft |
| [`undo_change`](#undo_change) | Undo a change |
| [`propose_edits`](#propose_edits) | Propose edits |
| [`accept_proposal`](#accept_proposal) | Accept a proposal |
| [`reject_proposal`](#reject_proposal) | Reject a proposal |
| [`focus`](#focus) | Show where you are working |
| [`add_note`](#add_note) | Add a note |
| [`prepare_write`](#prepare_write) | Prepare a write |
| [`update_definition`](#update_definition) | Correct a project's definition |
| [`create_project`](#create_project) | Create a project |
| [`save_version`](#save_version) | Save a version |
| [`restore_version`](#restore_version) | Restore a version |
| [`create_variant`](#create_variant) | Create a variant |
| [`switch_variant`](#switch_variant) | Switch variants |
| [`sim_save_state`](#sim_save_state) | Key off and save a session's state |

### `edit_table`

**Edit the draft**

Apply an operation (set, fill, add, scale, interpolate, smooth) to cells of a draft table. Changes only the draft, never a vehicle. Values outside the table's limits are refused. Say why; add a prediction when the result is measurable.

| Argument | Type | Required | Description |
|---|---|---|---|
| `cells` | object |  | A rectangle of cells: `rows` x `cols` starting at (`row`, `col`), counted from 0. Rows follow the y axis, columns the x axis. Omit for the whole table. |
| `op` | object | yes | The operation. set: `values` row by row; fill: `value`; add: `delta`; scale: `factor` (1.04 = +4 %); interpolate: `direction` horizontal (along rows, by x breakpoints) or vertical; smooth: `passes` 1-10. |
| `prediction` | string |  | What the next log should show. |
| `rationale` | string | yes | Why: the evidence for this edit. |
| `table` | string | yes | — |

### `undo_change`

**Undo a change**

Undo a change to the draft (by number), or your own latest change. Refused if those cells were changed since. Undoing an undo redoes.

| Argument | Type | Required | Description |
|---|---|---|---|
| `change` | integer |  | Change number; default: your latest. |
| `rationale` | string |  | — |

### `propose_edits`

**Propose edits**

Suggest a set of edits without applying them: a title, the rationale, evidence and a prediction. Shown in the GUI with a preview; accept_proposal applies it.

| Argument | Type | Required | Description |
|---|---|---|---|
| `edits` | array of object | yes | — |
| `evidence` | array of string |  | — |
| `prediction` | string |  | — |
| `rationale` | string | yes | — |
| `title` | string | yes | — |

### `accept_proposal`

**Accept a proposal**

Apply a pending proposal to the draft, all of it or chosen edits. Applied together or not at all.

| Argument | Type | Required | Description |
|---|---|---|---|
| `edits` | array of integer ≥ 0 |  | Which edits (by index); default all. |
| `proposal` | integer | yes | — |

### `reject_proposal`

**Reject a proposal**

Reject a pending proposal, with a reason.

| Argument | Type | Required | Description |
|---|---|---|---|
| `proposal` | integer | yes | — |
| `rationale` | string | yes | Why it is rejected. |

### `focus`

**Show where you are working**

Point the GUI at a table (and cells) or another view; the person's GUI shows it and can follow you.

| Argument | Type | Required | Description |
|---|---|---|---|
| `cells` | object |  | A rectangle of cells: `rows` x `cols` starting at (`row`, `col`), counted from 0. Rows follow the y axis, columns the x axis. Omit for the whole table. |
| `table` | string |  | A table id. |
| `view` | string |  | Another view, e.g. log:drive-3 or definition:ID. |

### `add_note`

**Add a note**

Pin a note to a table, cells or another view (a log, a definition).

| Argument | Type | Required | Description |
|---|---|---|---|
| `cells` | object |  | A rectangle of cells: `rows` x `cols` starting at (`row`, `col`), counted from 0. Rows follow the y axis, columns the x axis. Omit for the whole table. |
| `table` | string |  | A table id. |
| `text` | string | yes | — |
| `view` | string |  | Another view, e.g. log:drive-3 or definition:ID. |

### `prepare_write`

**Prepare a write**

Lay out writing an image file to the controller on the connected vehicle (connect_vehicle first): target, summary and a prediction of the outcome. Touches no vehicle. Finds the controller definition whose [flash] applies to the image (or the one named), checks the image is whole (its software and every sum the controller checks) and picks where the backup goes. Returns a plan: the controller, its flash method, the channel, the image and its SHA-256, the backup file; pass those fields unchanged to write_controller.

| Argument | Type | Required | Description |
|---|---|---|---|
| `backup` | string |  | Where to store the backup read from the controller before anything is erased (a new file); in backups/ in the project's .patina folder when omitted. |
| `controller` | string |  | The controller definition id; found from the image's size and software when omitted. |
| `image` | string | yes | Path of the image file to write: the controller's whole image (e.g. from `patina patch` or a project build). |
| `prediction` | string | yes | What the next drive or log should show. |
| `role` | string | yes | The controller to write, by its role: ecm or tcu. |
| `summary` | string | yes | What changes, in a sentence a person can check. |

### `update_definition`

**Correct a project's definition**

Replace the definition a tune project keeps for a controller (TOML: the project's &lt;slot&gt;/definition/controller.toml, edited) to correct names, scalings or add tables, saved as a new version of the project. Refused unless it still describes the stock image, keeps every table the project has, and reads every saved version. Table values are not changed; touches no vehicle.

| Argument | Type | Required | Description |
|---|---|---|---|
| `catalogue` | string |  | New table catalogue TOML (default: keep the project's). |
| `definition` | string | yes | The whole new controller definition, TOML text. |
| `project` | string | yes | The tune project's folder. |
| `rationale` | string |  | What changed and why, for the version history. |
| `role` | string |  | The controller by role (ecm, tcu), when the project has several. |

### `create_project`

**Create a project**

Start a tune project from an image file and a definition (TOML, e.g. from port_definition): the image is kept as stock (version 0) and the definition stays in the project. Writes a new folder only; touches no vehicle and refuses a folder that is not empty.

| Argument | Type | Required | Description |
|---|---|---|---|
| `catalogue` | string |  | Table catalogue TOML, if any. |
| `definition` | string | yes | The controller definition, TOML text. |
| `definition_id` | string |  | Id for the definition (default own-definition). |
| `image` | string | yes | Path of the controller image file (a whole flash image, e.g. a .bin read from the controller). |
| `name` | string |  | — |
| `project` | string | yes | Folder for the new project (must not exist or be empty). |
| `role` | string |  | The controller's role in the project (default from the definition's kind, e.g. ecm). |
| `vehicle` | string |  | The vehicle, as free text: year, model and engine. |

### `save_version`

**Save a version**

Save the session's draft of a tune project's tables, with the session's history, as a new version of the project (its git repository), with rationale as the message. Nothing is saved when the draft is the latest version. Writes the project only; touches no vehicle.

| Argument | Type | Required | Description |
|---|---|---|---|
| `project` | string | yes | The tune project's folder. |
| `rationale` | string | yes | What changed and why: the version's message. |

### `restore_version`

**Restore a version**

Bring a saved version's table values into the session's draft, one change per table that differs (each undoable with undo_change); the project's tables are loaded into the session first when they are not there. Saves nothing.

| Argument | Type | Required | Description |
|---|---|---|---|
| `project` | string | yes | The tune project's folder. |
| `rationale` | string |  | Why, for the draft's history (default: "Restored version N"). |
| `version` | string | yes | The version's number on the current variant, or its id (list_versions gives both). |

### `create_variant`

**Create a variant**

Start a variant of a tune project (a branch of its versions, e.g. a race fuel tune beside the street one) from its current version, and make it the project's variant. Writes the project only.

| Argument | Type | Required | Description |
|---|---|---|---|
| `name` | string | yes | The new variant's name. |
| `project` | string | yes | The tune project's folder. |

### `switch_variant`

**Switch variants**

Make another variant the project's and bring its latest version into the session's draft (one change per table that differs). Refused while the draft has unsaved changes. Writes the project only.

| Argument | Type | Required | Description |
|---|---|---|---|
| `project` | string | yes | The tune project's folder. |
| `variant` | string | yes | The variant to switch to (list_versions lists them). |

### `sim_save_state`

**Key off and save a session's state**

Turn the key off, let the ECM finish its after-run until it powers down (at most 60 s), and save its EEPROM and RAM as the state the next drive starts from (in ecus/ in the project's .patina folder). Writes only that local state.

| Argument | Type | Required | Description |
|---|---|---|---|
| `session` | string | yes | The session's name, from sim_open. |
| `state` | string |  | Where to save: a name (ecus/&lt;name&gt; in the project's .patina folder) or a folder (default: the state it was opened from). |

## Vehicle tier

Connects to a vehicle or changes a controller's diagnostic session. Erases and writes nothing.

MCP hints: `readOnlyHint: false`, `destructiveHint: false`.

| Tool | What it does |
|---|---|
| [`read_controller`](#read_controller) | Read a controller's image |
| [`read_memory`](#read_memory) | Read a few bytes of a controller's memory |
| [`connect_vehicle`](#connect_vehicle) | Connect to a vehicle |
| [`disconnect_vehicle`](#disconnect_vehicle) | Disconnect from the vehicle |
| [`open_enhanced_session`](#open_enhanced_session) | Open the enhanced diagnostic session |
| [`close_enhanced_session`](#close_enhanced_session) | Close the enhanced diagnostic session |

### `read_controller`

**Read a controller's image**

Read the whole image (program and calibration) of the controller on the connected vehicle through its flash method, into a new file, and check it holds the controller's software and every sum the controller checks. The controller is the one named, or found by asking each definition's flash method for its software. Erases and writes nothing in the controller, but moves it into the sessions its reading needs; key on, engine stopped. Takes minutes; the connection is busy meanwhile.

| Argument | Type | Required | Description |
|---|---|---|---|
| `channel` | string | yes | The connected channel, exactly as diagnostics_status shows it: the approval shows which vehicle is read. |
| `controller` | string |  | The controller definition id; found by its software when omitted. |
| `image` | string | yes | A new image file to store it in. |

### `read_memory`

**Read a few bytes of a controller's memory**

Read up to 4096 bytes at an address of the controller on the connected vehicle, using the flash method of a controller definition you name, without assuming the controller is that one: for finding out whether a controller Patina does not know yet is read the same way as one it does. A refusal comes back with the request refused and its code. Erases and writes nothing, but moves the controller into the diagnostic sessions the method's reading needs; it leaves them by itself when it is no longer asked. Key on, engine stopped: refused if the vehicle reports engine speed. Stay in flash and RAM: reading a peripheral's registers can have effects. For a whole image of a known controller, use read_controller.

| Argument | Type | Required | Description |
|---|---|---|---|
| `address` | integer or string | yes | The first byte's address: a number, or hex text such as "0x9b3c". |
| `channel` | string | yes | The connected channel, exactly as diagnostics_status shows it: the approval shows which vehicle is read. |
| `controller` | string | yes | The controller definition whose flash method and diagnostic ids to read with; it need not be the controller on the vehicle. |
| `module` | string |  | Ask this module instead, by its id from list_modules (e.g. "7E9"); by default the one the controller definition names. |
| `params` | object |  | Settings of the flash method to use in place of the definition's [flash.params], to try another form of the read; the method refuses one it does not know. |
| `size` | integer ≥ 1, ≤ 4096 | yes | How many bytes. |

### `connect_vehicle`

**Connect to a vehicle**

Open a channel to a vehicle for OBD-II diagnostics, using the channel URI exactly as given: CAN (slcan:, tcp:, …), or J1850 VPW for an older GM vehicle (vpw:, e.g. a virtual car's wire). Diagnostics transmit: every request is a frame on the vehicle's bus, so the URI must say mode=normal (the adapter then also acknowledges other modules' frames). There is one connection, shared with the person's scan tab; connecting to another channel is refused until disconnect_vehicle. Reads and changes nothing in the controller by itself.

| Argument | Type | Required | Description |
|---|---|---|---|
| `channel` | string | yes | Channel URI, used exactly as given. It must allow transmitting (mode=normal): every OBD request is a frame on the bus. E.g. slcan:COM5?bitrate=500k&mode=normal. diagnostics_status lists the adapters. |

### `disconnect_vehicle`

**Disconnect from the vehicle**

Take the diagnostic adapter off the vehicle's bus (also for the person's scan tab, which shares the connection). An open enhanced session lapses on its own.

No arguments.

### `open_enhanced_session`

**Open the enhanced diagnostic session**

Open the manufacturer's enhanced diagnostic session on one module (by its id from list_modules), through the first registered vendor provider that recognizes it (diagnostics_status lists them). The requests are addressed to that module alone; other modules stay in their default session. This moves the module out of its default diagnostic session — a session switch, not security access — and on some ECUs its standard PIDs stop answering while it is held. One enhanced session at a time. Then read_enhanced reads the vendor's parameters from that module; close_enhanced_session lets it lapse.

| Argument | Type | Required | Description |
|---|---|---|---|
| `module` | string | yes | The one module to open it on, by its id from list_modules (e.g. "7E8"). The session switch is addressed to it alone; other modules stay in their default session. |

### `close_enhanced_session`

**Close the enhanced diagnostic session**

Stop holding the enhanced session; the module it was open on returns to its default session when it times out (a few seconds without enhanced requests), and its standard PIDs answer again.

No arguments.

## Write tier

Changes or erases what a controller stores. Destructive.

MCP hints: `readOnlyHint: false`, `destructiveHint: true`.

| Tool | What it does |
|---|---|
| [`write_controller`](#write_controller) | Write to a controller |
| [`clear_trouble_codes`](#clear_trouble_codes) | Clear trouble codes |

### `write_controller`

**Write to a controller**

Reprogram a controller with an image, exactly as planned by prepare_write: the call must carry every field of the plan (controller, method, channel, image, image_sha256, backup, role, summary, prediction), the image file must still hash to image_sha256 and the connection must be that channel; otherwise nothing is sent. Destructive: it erases the controller's program and calibration and writes the image through the controller's own reprogramming code. First it reads the controller's whole image as the backup, checks the controller holds the software the image is for, and stores the backup in the backup file; afterwards it reads the controller back and checks it holds the image. Takes minutes; key on, engine stopped, a steady supply. A plan runs once, whatever the outcome.

| Argument | Type | Required | Description |
|---|---|---|---|
| `backup` | string | yes | Where the controller's backup is stored before anything is erased. |
| `channel` | string | yes | The connection the write goes over. |
| `controller` | string | yes | The controller definition the write follows. |
| `image` | string | yes | The image file written. |
| `image_sha256` | string | yes | The image's SHA-256; the file must still hash to it. |
| `method` | string | yes | The flash method that writes it. |
| `plan` | integer | yes | — |
| `prediction` | string | yes | — |
| `role` | string | yes | — |
| `summary` | string | yes | — |

### `clear_trouble_codes`

**Clear trouble codes**

Clear one module's trouble codes (mode 04, addressed to that module alone). Destructive and not undoable: it erases the module's stored and pending codes, its freeze frame (the record of the conditions when a code set), and resets its readiness monitors to not ready — the vehicle then fails an emissions inspection until the monitors run again over drive cycles. Permanent codes stay until the module erases them. The call must carry the connected channel, the module (from list_modules), exactly the stored and pending codes that module reports now (read_trouble_codes) and erases: [trouble_codes, freeze_frame, readiness_monitors]; otherwise nothing is cleared. Many modules refuse with the engine running.

| Argument | Type | Required | Description |
|---|---|---|---|
| `channel` | string | yes | The connected channel URI (from diagnostics_status), so the approval shows which vehicle is cleared. |
| `codes` | array of string | yes | Exactly the stored and pending codes that module reports now (read_trouble_codes with the same module), e.g. ["P0171"]; [] when there are none. Nothing is cleared if they differ. Permanent codes are not cleared by this; the ECU erases them itself. |
| `erases` | array of `"trouble_codes"` \| `"freeze_frame"` \| `"readiness_monitors"` | yes | Must name all three: trouble_codes, freeze_frame, readiness_monitors — what the clear erases. |
| `module` | string | yes | The one module to clear, by its id from list_modules (e.g. "7E8"). The request is addressed to it alone; other modules keep their codes. |

