//! Image analysis: what an image holds when no definition describes it, definitions made
//! or checked from it, and projects started from one.

use crate::args::{addr_schema, image_schema, obj};
use crate::discover;
use crate::discover32;
use serde_json::{Value, json};

use super::{Tier, Tool};

pub(super) static TOOLS: &[Tool] = &[
    Tool {
        name: "inspect_image",
        title: "Inspect an image",
        tier: Tier::Analyze,
        description: "Size, fill bytes, the ID-like text and the processor of a controller image file: the first look at an image no definition describes. Reads the image file only.",
        schema: schema_inspect_image,
        run: |e, _, a| discover32::inspect_image(&e.library, a),
    },
    Tool {
        name: "disassemble",
        title: "Disassemble",
        tier: Tier::Analyze,
        description: "Decode the code of a controller image from an address: Renesas SH-2 / SH-2A (constants loaded from literal pools shown with their values) or Motorola CPU32 (MC68332 / MC68336). The CPU is the one given, else the one of the controller definition that identifies the image, else the one its vector table shows (cpu_reason says which). Reads the image file only.",
        schema: schema_disassemble,
        run: |e, _, a| discover32::disassemble(&e.library, a),
    },
    Tool {
        name: "find_tables",
        title: "Find tables",
        tier: Tier::Analyze,
        description: "Every table the code of a controller image looks up through a lookup routine, with its axes (address, element size, values), the values it is looked up with, and how each routine takes its arguments. CPU32 images: routines most of whose calls pass a pointer into the data in one register (each pointer a table, with the call's constants such as a row length and the RAM values looked up), and tables read by tbl instructions. The starting point for a definition. Reads the image file only.",
        schema: schema_find_tables,
        run: |e, _, a| discover32::find_tables(&e.library, a),
    },
    Tool {
        name: "find_checksums",
        title: "Find checksums",
        tier: Tier::Analyze,
        description: "Checksums that hold on a controller image, found from the stored values alone (32-bit sum and exclusive-or pairs, over the whole image or a range). Reads the image file only.",
        schema: schema_find_checksums,
        run: |_, _, a| discover::find_checksums(a),
    },
    Tool {
        name: "read_image",
        title: "Read an image's values",
        tier: Tier::Analyze,
        description: "Raw values from a controller image: bytes, 16- or 32-bit big-endian values, optionally in rows; optionally whether an axis (a rising run) starts there. Reads the image file only.",
        schema: schema_read_image,
        run: |_, _, a| discover::read_image(a),
    },
    Tool {
        name: "find_can_messages",
        title: "Find CAN messages",
        tier: Tier::Analyze,
        description: "Which CAN messages a controller's image sends and receives: tables of identifiers (plain or in HCAN register layout) found from the messages Patina's message sets know, with each entry's direction and length learned from those known messages and applied to the rest. With trace (or ids / direction), also what the code does with them. Received: each message's buffer, the routines unpacking it, and for every byte the RAM variables it is stored in (with the arithmetic) and the constants it is compared with. Sent: the routine filling the message and its signals — the bits each occupies and the RAM variables, calibration values and arithmetic that fill them, like a message database built from the code. With other_image, the same for another image and the differences (per message; traced, per byte received and per signal sent), e.g. an ECM built for one transmission against one built for another. SH-2 images. Reads the image files only.",
        schema: schema_find_can_messages,
        run: |e, _, a| discover::find_can_messages(&e.library, a),
    },
    Tool {
        name: "check_board",
        title: "Check a board",
        tier: Tier::Analyze,
        description: "What a controller image is missing from its simulated board, in one run: boot it on its rig (any board the definitions describe, SH7058 or CPU32; or a bare SH7058) for an emulated time and report the loops the CPU spins in (with the instructions, the masks they test and each address they poll, marked when it is a peripheral register the chip model keeps as plain storage: hardware not modelled), the vectors with a handler of their own whose interrupt never came (a timer, capture or serial source not raised), the peripheral registers used that no model behaves for, the gaps between the board watchdog's feeds (and when it would reset the processor), the frames sent per identifier, and the OBD-II trouble codes it reports (modes 03 / 07 on its diagnostic wire). Give it frames on the way (e.g. a diagnostic request that hands it to its boot loader) and, on an SH7058, timers to take off the chip to see what depends on them. With a capture of the real vehicle's bus, compares the frames it sent with the real controller's. The first step of bringing a controller up (the bring-up guide, site/src/howto/bring-up.md). Reads the image file (and the capture) only; a fresh unit, nothing kept.",
        schema: schema_check_board,
        run: |e, _, a| discover::check_board(e, a),
    },
    Tool {
        name: "run_routine",
        title: "Run a routine",
        tier: Tier::Analyze,
        description: "Run one routine of a controller image in an SH-2/SH-2E or CPU32 interpreter (the image's CPU, as disassemble settles it), from the registers and memory you give, and report what it did: where it stopped, final registers, the memory it wrote (final values and in order), the memory it read that nothing set (its inputs, read as fill), the calls it made, and optionally an instruction trace with the registers each changed. Use it to see what code does with given values (e.g. a CAN handler fed a gear code), to check what static tracing inferred, or to compare a patched routine with stock (memory inside the image patches a copy). Calls run in full unless stubbed; chip hardware is not modelled. Reads the image file only.",
        schema: schema_run_routine,
        run: |e, _, a| discover32::run_routine(&e.library, a),
    },
    Tool {
        name: "map_obd_pids",
        title: "Map OBD-II PIDs to RAM",
        tier: Tier::Analyze,
        description: "Which RAM variable each OBD-II mode 01 PID of a controller image answers from, and its scale in the PID's standard unit — engine speed, coolant, air flow, throttle and the rest named in the controller's own memory in one call. Runs the image on its rig (key on, engine stopped) and asks it over its diagnostic bus (CAN or J1850), logging which code reads which RAM while it answers and holding candidates at chosen values to see the answer move, then fitting value = per_count × raw + offset. Works on any rig the definitions describe (SH7058 or CPU32). Takes from seconds to a few minutes of host time (all supported PIDs; give pids to ask fewer). Reads the image file only.",
        schema: schema_map_obd_pids,
        run: |e, _, a| crate::pidmap::map_obd_pids(e, a),
    },
    Tool {
        name: "map_analog_inputs",
        title: "Map analog inputs to PIDs",
        tier: Tier::Analyze,
        description: "What a controller reads on each of its analog inputs, asked of the controller itself: runs the image on its rig (key on, engine stopped), sets one A/D input at a time low and high in place of the definition's sensor there (on an input behind the board's analog multiplexer, every position at once, then each alone), and reports the OBD-II mode 01 PIDs whose answers follow it, each read across the input's range (volts against the PID's value: the sensor's curve as the controller sees it), beside what the controller's definition wires to that input. Use it to find a board's sensor wiring, or to check a definition copied from another board. Works on any rig the definitions describe (SH7058 or CPU32) that answers mode 01 over CAN or J1850. Takes a minute or more of host time for every input (give channels to sweep fewer). Reads the image file only.",
        schema: schema_map_analog_inputs,
        run: |e, _, a| crate::pidmap::map_analog_inputs(e, a),
    },
    Tool {
        name: "decode_lookup",
        title: "Decode a table lookup",
        tier: Tier::Analyze,
        description: "What one table lookup of a controller image is: given the call to the interpolation routine (or the table's address), the table's address, rows, columns, element size and sign and its values, and for each axis the RAM inputs moving it with the raw input value at every breakpoint and a linear fit. On CPU32 images learned by running the firmware (caller, interpolation on synthetic tables, inputs swept), following position variables to the routines computing them — there the breakpoints are in the physical inputs (speed, load…) and the axis length is the code's clamp; on SH-2E images from the breakpoint arrays find_tables finds. Use it to name a table and its axes, to check a definition, or before evaluate_lookup. Values are raw. Reads the image file only.",
        schema: schema_lookup,
        run: |e, _, a| discover::decode_lookup(e, a),
    },
    Tool {
        name: "evaluate_lookup",
        title: "Evaluate a table lookup",
        tier: Tier::Analyze,
        description: "The value the firmware's own code computes at a table lookup for stated RAM inputs: the caller run from its start with them, then the interpolation routine — clamps, rounding and interpolation exactly as the controller does them — with where it looked (row and column, fractions included). CPU32 images. Reads the image file only.",
        schema: schema_lookup,
        run: |e, _, a| discover::evaluate_lookup(e, a),
    },
    Tool {
        name: "find_references",
        title: "Find references",
        tier: Tier::Analyze,
        description: "Every instruction of a controller image that uses an address or a range: reads, writes, read-modify-writes, its address taken (an immediate, a literal pool, lea / pea), calls and jumps into it — with the routine each sits in, how the address is formed (an address register holding a constant, indexed from a table base, a pointer a caller passes, GBR), the values known in registers and stack slots at each call (a lookup routine's table and size, RAM values read just before), and the instructions around it. Works on SH-2E and CPU32 (68k) images; the processor comes from the image's definition, or give cpu. Use it to find what writes a RAM variable, who reads a calibration value or table, who calls a routine and with what (give the routine's address). Reads the image file only.",
        schema: schema_find_references,
        run: |e, _, a| discover::find_references(e, a),
    },
    Tool {
        name: "trace_variable",
        title: "Trace a RAM variable",
        tier: Tier::Analyze,
        description: "Where a RAM variable's value comes from: every routine storing to it, what each stored value is computed from (RAM variables, calibration values, routine results, and the arithmetic), and the routines reading it with what each does with the value (its tests, optionally of one bit, and where it stores what it makes from it). With depth, the RAM variables it is computed from are traced the same way, back toward sensors and calculations. Use it to learn what a variable is (a signal a message carries, a table's input) or what a patch would have to compute. Reads the image file only. CPU32 images: every instruction writing the variable (with the value a plain store puts there) and reading it (with the instructions that follow), instruction by instruction rather than as expressions.",
        schema: schema_trace_variable,
        run: |e, _, a| discover32::trace_variable(&e.library, a),
    },
    Tool {
        name: "compare_images",
        title: "Compare two images",
        tier: Tier::Analyze,
        description: "Which tables one image's code looks up have no counterpart in another image (a sibling calibration, an older version): each is searched for by identical bytes, the same lookup, or its position between tables found. The ones without a counterpart, with their axes and inputs, are what the first image adds or changed beyond recognition. Reads the image files only.",
        schema: schema_compare_images,
        run: |e, _, a| discover::compare_images(&e.library, a),
    },
    Tool {
        name: "port_definition",
        title: "Port a definition",
        tier: Tier::Analyze,
        description: "Carry a definition made for one image (a tune project's, or a definition file with its image) over to a related image: each table and axis is found again (identical bytes, the same lookup, or its position between tables already found), checksums are found on the new image, and the result is checked as a project would check it. Returns the new definition text, how each table was placed, and what was left out and why. Reads files only.",
        schema: schema_port_definition,
        run: |e, _, a| discover::port_definition(&e.library, a),
    },
    Tool {
        name: "check_definition",
        title: "Check a definition",
        tier: Tier::Analyze,
        description: "Check a controller definition (TOML) against an image the way a project checks its stock image: size, checksums, decoding every table, and the round trip. Returns each table's shape and value range, or the first problem. Reads files only.",
        schema: schema_check_definition,
        run: |e, _, a| discover::check_definition(&e.library, a),
    },
    Tool {
        name: "update_definition",
        title: "Correct a project's definition",
        tier: Tier::Draft,
        description: "Replace the definition a tune project keeps for a controller (TOML: the project's <slot>/definition/controller.toml, edited) to correct names, scalings or add tables, saved as a new version of the project. Refused unless it still describes the stock image, keeps every table the project has, and reads every saved version. Table values are not changed; touches no vehicle.",
        schema: schema_update_definition,
        run: |e, _, a| discover::update_definition(&e.library, a),
    },
    Tool {
        name: "create_project",
        title: "Create a project",
        tier: Tier::Draft,
        description: "Start a tune project from an image file and a definition (TOML, e.g. from port_definition): the image is kept as stock (version 0) and the definition stays in the project. Writes a new folder only; touches no vehicle and refuses a folder that is not empty.",
        schema: schema_create_project,
        run: |e, _, a| discover::create_project(&e.library, a),
    },
];

fn schema_inspect_image() -> Value {
    obj(
        json!({
            "image": image_schema(),
            "min_length": { "type": "integer", "minimum": 3, "description": "Shortest text run listed (default 5)." },
        }),
        &["image"],
    )
}

fn schema_disassemble() -> Value {
    obj(
        json!({
            "image": image_schema(),
            "address": addr_schema("Where to start"),
            "count": { "type": "integer", "minimum": 1, "maximum": 400, "description": "Instructions (default 40)." },
            "cpu": { "type": "string", "enum": ["sh2", "sh2a", "cpu32"], "description": "The instruction set: sh2 (SH-2 / SH-2E: SH7055, SH7058), sh2a (SH7254R) or cpu32 (MC68332 / MC68336). Default: the controller definition that identifies the image, else its vector table." },
        }),
        &["image", "address"],
    )
}

fn schema_find_tables() -> Value {
    obj(
        json!({
            "image": image_schema(),
            "cpu": { "type": "string", "enum": ["sh2", "sh2a", "cpu32"], "description": "The instruction set: sh2 (SH-2 / SH-2E: SH7055, SH7058), sh2a (SH7254R) or cpu32 (MC68332 / MC68336). Default: the controller definition that identifies the image, else its vector table." },
            "address": addr_schema("Only tables in a range: its first address (default 0)"),
            "size": { "type": "integer", "description": "Only tables in a range: its bytes from address (default: to the end)." },
        }),
        &["image"],
    )
}

fn schema_find_checksums() -> Value {
    obj(json!({ "image": image_schema() }), &["image"])
}

fn schema_read_image() -> Value {
    obj(
        json!({
            "image": image_schema(),
            "address": addr_schema("First value"),
            "count": { "type": "integer", "minimum": 1, "maximum": 4096 },
            "size": { "type": "integer", "enum": [1, 2, 4], "description": "Bytes per value, big-endian (default 1)." },
            "columns": { "type": "integer", "minimum": 1, "description": "Values per row." },
            "axis": { "type": "boolean", "description": "Also report the rising run (axis) starting here." },
        }),
        &["image", "address", "count"],
    )
}

fn schema_find_can_messages() -> Value {
    obj(
        json!({
            "image": image_schema(),
            "trace": { "type": "boolean", "description": "Also follow what the code does with each message (default false; implied by ids or direction)." },
            "ids": { "type": "array", "items": addr_schema("A CAN identifier"), "description": "Messages to follow (default: every message in the controller's message table)." },
            "direction": { "type": "string", "enum": ["received", "sent", "both"], "description": "Which of the table's messages to follow by default (default both)." },
            "role": { "type": "string", "description": "The image's controller role, as a message set names senders: ecm, tcu (default ecm)." },
            "message_set": { "type": "string", "description": "Start from this message set only (default: all)." },
            "other_image": { "type": "string", "description": "Another image file to compare with." },
        }),
        &["image"],
    )
}

fn schema_map_obd_pids() -> Value {
    obj(
        json!({
            "image": image_schema(),
            "vehicle": { "type": "string", "description": "A vehicle definition id to run the controller in (its bus carries the diagnostic wire), or \"none\" (default: the one vehicle whose definition runs this controller)." },
            "pids": { "type": "array", "items": { "type": "integer" }, "description": "The PIDs to map (numbers, e.g. 12 for 0C); default every supported one but the support bitmaps." },
            "boot_ms": { "type": "number", "description": "Emulated ms to run before asking (default 2000)." },
        }),
        &["image"],
    )
}

fn schema_map_analog_inputs() -> Value {
    obj(
        json!({
            "image": image_schema(),
            "vehicle": { "type": "string", "description": "A vehicle definition id to run the controller in (its bus carries the diagnostic wire), or \"none\" (default: the one vehicle whose definition runs this controller)." },
            "channels": { "type": "array", "items": { "type": "integer" }, "description": "The analog inputs to sweep, by number (5 for AN5); default every one the chip has." },
            "pids": { "type": "array", "items": { "type": "integer" }, "description": "The PIDs to ask (numbers, e.g. 73 for 49); default every supported one but the support bitmaps and status PIDs." },
            "boot_ms": { "type": "number", "description": "Emulated ms to run before the sweep (default 2000)." },
        }),
        &["image"],
    )
}

fn schema_lookup() -> Value {
    obj(
        json!({
            "image": image_schema(),
            "call": addr_schema("The call to the interpolation routine, e.g. 0x39fd4 (find_references on the routine lists its calls)"),
            "table": { "type": ["integer", "string"], "description": "Instead of call: the table's address (the first call passing it is used; the others are listed)." },
            "cpu": { "type": "string", "description": "sh2 or cpu32 (or a chip); default: from the image's definition." },
            "inputs": {
                "type": "array",
                "description": "RAM inputs set before the caller runs (others read 0): to reach the call, or the values to evaluate at.",
                "items": {
                    "type": "object",
                    "properties": {
                        "address": { "type": ["integer", "string"] },
                        "size": { "type": "integer", "enum": [1, 2, 4], "description": "Bytes, big-endian (default 2)." },
                        "value": { "type": "integer", "description": "Raw value." },
                    },
                    "required": ["address", "value"],
                    "additionalProperties": false,
                },
            },
        }),
        &["image"],
    )
}

fn schema_find_references() -> Value {
    obj(
        json!({
            "image": image_schema(),
            "address": { "type": ["integer", "string"], "description": "The address (RAM, calibration, chip register or routine), e.g. \"0xFFA0E6\"." },
            "size": { "type": "integer", "description": "Bytes from the address that count (default 1): 2 for a word variable, a table's length for any access inside it." },
            "cpu": { "type": "string", "description": "sh2, sh2a or cpu32 (or a chip: sh7058, mc68336…); default: from the image's definition." },
            "context": { "type": "integer", "description": "Instructions shown before and after each (default 2, at most 8)." },
            "limit": { "type": "integer", "description": "At most this many references (default 100, at most 500)." },
            "offset": { "type": "integer", "description": "Skip this many references first (default 0): the next page of a truncated answer." },
        }),
        &["image", "address"],
    )
}

fn frames_schema() -> Value {
    json!({
        "type": "array",
        "description": "Frames to give the controller during the run, on its diagnostic wire. CAN: id (default 0x7e0) and data (hex, up to 8 bytes), or request (service and bytes, hex, sent as one ISO-TP single frame padded to 8), controller (default the diagnostic one). J1850: data (the whole frame, header first, no CRC) or request (after the functional header 68 6A F1).",
        "items": {
            "type": "object",
            "properties": {
                "at_ms": { "type": "number", "description": "When, emulated ms from the start." },
                "id": addr_schema("CAN identifier"),
                "data": { "type": "string" },
                "request": { "type": "string" },
                "controller": { "type": "integer" },
            },
            "required": ["at_ms"],
            "additionalProperties": false,
        },
    })
}

fn board_schema() -> Value {
    json!({ "type": "string", "description": "The board: by default the rig whose software signature the image holds (defs/); a controller id to use that controller's board; bare for an SH7058 with nothing around it." })
}

fn schema_check_board() -> Value {
    obj(
        json!({
            "image": image_schema(),
            "duration_ms": { "type": "number", "description": "Emulated milliseconds to run from reset (default 2000, at most 60000)." },
            "board": board_schema(),
            "frames": frames_schema(),
            "without_timers": { "type": "array", "items": { "type": "string" }, "description": "SH7058: timers (ATU channels by name: 1, 1B, 3, 4, 5, 11 …) taken off the chip for the run, to see what needs them." },
            "codes": { "type": "boolean", "description": "Ask for its trouble codes (modes 03 and 07) after the run (default true)." },
            "capture": { "type": "string", "description": "A candump log (candump -l) of the real vehicle's bus: each identifier the run sent is compared with the log's (period, length, the bytes that hold one value), and the log's other identifiers listed. Checks the emulated controller against the real one." },
        }),
        &["image"],
    )
}

fn schema_run_routine() -> Value {
    obj(
        json!({
            "image": image_schema(),
            "cpu": { "type": "string", "enum": ["sh2", "sh2a", "cpu32"], "description": "The instruction set: sh2 (SH-2 / SH-2E: SH7055, SH7058), sh2a (SH7254R) or cpu32 (MC68332 / MC68336). Default: the controller definition that identifies the image, else its vector table." },
            "start": addr_schema("Where the routine starts"),
            "registers": {
                "type": "object",
                "description": "Starting registers: r0-r15 (sp is r15, by default from the image's reset vector), pr, gbr, vbr, mach, macl, fpul, fr0-fr15 (bits), sr. Arguments go in r4-r7.",
                "additionalProperties": addr_schema("A register value"),
            },
            "memory": {
                "type": "array",
                "description": "Memory to set before the run: RAM, hardware registers, or (inside the image) a patch to a copy.",
                "items": {
                    "type": "object",
                    "properties": {
                        "address": addr_schema("Where"),
                        "bytes": { "type": "string", "description": "Bytes as hex text, e.g. \"00a1ff\"." },
                        "value": addr_schema("A value, stored big-endian in size bytes"),
                        "size": { "type": "integer", "enum": [1, 2, 4], "description": "Bytes for value (default 1)." },
                        "float": { "type": "number", "description": "A single-precision float (4 bytes)." },
                    },
                    "required": ["address"],
                    "additionalProperties": false,
                },
            },
            "stubs": {
                "type": "array",
                "description": "Called addresses not to run: the call returns at once with r0 set.",
                "items": {
                    "type": "object",
                    "properties": { "address": addr_schema("The called address"), "r0": addr_schema("What it returns (default 0)") },
                    "required": ["address"],
                    "additionalProperties": false,
                },
            },
            "stop_at": { "type": "array", "items": addr_schema("An address"), "description": "End the run when one of these is reached." },
            "max_steps": { "type": "integer", "description": "Most instructions to run (default 200000)." },
            "trace": { "type": "integer", "description": "Keep this many executed instructions with the registers each changed (default 0, at most 5000)." },
            "fill": { "type": "integer", "description": "What memory nothing set reads as (default 0)." },
        }),
        &["image", "start"],
    )
}

fn schema_trace_variable() -> Value {
    obj(
        json!({
            "image": image_schema(),
            "cpu": { "type": "string", "enum": ["sh2", "sh2a", "cpu32"], "description": "The instruction set: sh2 (SH-2 / SH-2E: SH7055, SH7058), sh2a (SH7254R) or cpu32 (MC68332 / MC68336). Default: the controller definition that identifies the image, else its vector table." },
            "address": addr_schema("The variable's RAM address"),
            "size": { "type": "integer", "enum": [1, 2, 4], "description": "Its width in bytes (default 2)." },
            "depth": { "type": "integer", "description": "Levels of source variables to follow (default 1, at most 4)." },
            "bit": { "type": "integer", "description": "Show only the readers' tests of this bit of the variable (0 = lowest)." },
        }),
        &["image", "address"],
    )
}

fn schema_compare_images() -> Value {
    obj(
        json!({
            "image": image_schema(),
            "other_image": { "type": "string", "description": "The image file to compare with." },
            "list_matched": { "type": "boolean", "description": "Also list each table's counterpart." },
        }),
        &["image", "other_image"],
    )
}

fn schema_port_definition() -> Value {
    obj(
        json!({
            "image": image_schema(),
            "from_project": { "type": "string", "description": "Tune project whose definition (and stock image) to carry over." },
            "role": { "type": "string", "description": "The project's controller by role (ecm, tcu), when it has several." },
            "from_definition": { "type": "string", "description": "Instead of a project: a controller definition TOML file…" },
            "from_catalogue": { "type": "string", "description": "…its table catalogue TOML file, if any…" },
            "from_image": { "type": "string", "description": "…and the image it was made for." },
            "id_at": addr_schema("Where the new image keeps its calibration ID (see inspect_image)"),
            "id_len": { "type": "integer", "minimum": 1, "maximum": 32, "description": "Length of the calibration ID." },
            "name": { "type": "string", "description": "Name for the new definition." },
        }),
        &["image"],
    )
}

fn schema_check_definition() -> Value {
    obj(
        json!({
            "image": image_schema(),
            "definition": { "type": "string", "description": "The controller definition, TOML text (with a [calibration] section)." },
            "catalogue": { "type": "string", "description": "Table catalogue TOML for tables the library does not have." },
        }),
        &["image", "definition"],
    )
}

fn schema_update_definition() -> Value {
    obj(
        json!({
            "project": { "type": "string", "description": "The tune project's folder." },
            "role": { "type": "string", "description": "The controller by role (ecm, tcu), when the project has several." },
            "definition": { "type": "string", "description": "The whole new controller definition, TOML text." },
            "catalogue": { "type": "string", "description": "New table catalogue TOML (default: keep the project's)." },
            "rationale": { "type": "string", "description": "What changed and why, for the version history." },
        }),
        &["project", "definition"],
    )
}

fn schema_create_project() -> Value {
    obj(
        json!({
            "image": image_schema(),
            "definition": { "type": "string", "description": "The controller definition, TOML text." },
            "catalogue": { "type": "string", "description": "Table catalogue TOML, if any." },
            "project": { "type": "string", "description": "Folder for the new project (must not exist or be empty)." },
            "name": { "type": "string" },
            "vehicle": { "type": "string", "description": "The vehicle, as free text: year, model and engine." },
            "definition_id": { "type": "string", "description": "Id for the definition (default own-definition)." },
            "role": { "type": "string", "description": "The controller's role in the project (default from the definition's kind, e.g. ecm)." },
        }),
        &["image", "definition", "project"],
    )
}
