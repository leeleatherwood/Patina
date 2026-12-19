# Controller definitions

A controller definition describes one engine, powertrain or transmission controller: what it
is, the message set it speaks, how it reads gears and other messages, how to recognise its
images, where its tables sit in an image, and how to read and reprogram it over its bus. The
files live in `defs/controllers/`, and the file name without `.toml` is the controller's id.
[Known hardware](../known-hardware.md) lists every controller definition there is. For why
facts go in a definition and behaviour goes in a vendor crate, see
[Definitions and vendor crates](../../concepts/definitions.md).

## Example

The invented demo controller: identity, a checksum and one table (from `demo-ecm.toml`).

```toml
name = "Demo controller (invented)"
kind = "ecm"
note = "Invented for demonstrations and tests; not a real controller."

[calibration]
size = 4096
endian = "big"
id = { at = 0x0010, len = 16, known = ["PATINA-DEMO-0001"] }
evidence = "I"

# A 16-bit sum: the image's big-endian words add up to zero, this one included.
[[calibration.checksum]]
algorithm = "sum16"
range = [0x0000, 0x0FFE]
at = 0x0FFE
store = "negate"

[[calibration.table]]
table = "spark.base"
name = "Spark advance, main"
at = 0x0200
storage = "i16"
scale = 0.1
x = { quantity = "engine_speed", at = 0x0100, storage = "u16", count = 9 }
y = { quantity = "manifold_pressure", at = 0x0120, storage = "u8", count = 9 }
min = -10
max = 50
evidence = "I"
# …
```

A controller recognised by a number and fixed bytes rather than a text ID (from
`gm-pcm-p59.toml`):

```toml
[calibration]
size = 0x100000
endian = "big"
id = { at = 0x504, len = 4, format = "number" }
signature = [{ at = 0x1fffe, bytes = "4afc" }, { at = 0xffffe, bytes = "4afc" }]
evidence = "O"

[[calibration.checksum]]
algorithm = "sum16"
range = [0x0, 0xffffe]
at = 0x500
skip = [[0x4000, 0x20000]]
store = "negate"
```

A controller with a simulated behaviour, a capability profile and a flash method (from
`nissan-ecm-vk56de-armada-2011.toml`, notes and some parameters left out):

```toml
name = "Nissan ECM, VK56DE (2011 Armada)"
kind = "ecm"
family = "nissan-sh705x"
behavior = "nissan-legacy-ecm"
message_set = "nissan-legacy-pt"

[profile]
gear_codes = { park_neutral = [0, 10], reverse = [9], forward_max = 7, unknown_as = 1, evidence = "O" }
torque_cut = { gate = "upshift-only", evidence = "O" }
ratio_table = { ratios = [3.842, 2.353, 1.529, 1.000, 0.839], evidence = "O" }

[[profile.monitor]]
messages = ["TCU_STATUS"]
timeout_ms = 1000
dtc = "U0101"
evidence = "I"

[flash]
method = "nissan-ncs-can"
size = 0x100000
match = [{ at = 0x7000, text = "9GC4B" }]
writes = [0x8200, 0x100000]
kept = [[0x7000, 0x8000], [0x8000, 0x8200]]
evidence = "O"

[[flash.checksum]]
algorithm = "sum16"
range = [0x8200, 0x20000]
at = 0x8200
# …

[flash.params]
request = 0x7e0
response = 0x7e8
block = 128
# …
```

## Keys

### Top level

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | The name shown for the controller. |
| `kind` | string | yes | What it controls: `ecm`, `pcm` (engine and transmission) or `tcu` are the kinds in use. |
| `family` | string | no | The code family it belongs to, such as `nissan-sh705x` or `gm`. Informational; the TunerPro interface uses it to name the definitions it converts. |
| `behavior` | string | no | The simulated behaviour that stands in for the controller, by the name a vendor crate registers: `nissan-legacy-ecm` or `nissan-legacy-tcu`. |
| `message_set` | string | yes with `behavior`, otherwise no | The id of the message set it speaks, a file in `defs/messages/` (see [Message sets](messages.md)). |
| `note` | string | no | Free text: where the facts come from, what is still unknown. |
| `identity` | table | no | How the controller identifies itself. See [`[identity]`](#identity). |
| `profile` | table | no | What the controller accepts and does on the bus. See [`[profile]`](#profile). |
| `params` | table | no | Settings for the simulated behaviour. See [`[params]`](#params). |
| `calibration` | table | no | Where its tables are in its image. See [`[calibration]`](#calibration). |
| `flash` | table | no | How it is read and reprogrammed over its bus. See [`[flash]`](#flash). |
| `sim` | table | no | How the simulator runs its own firmware. See [`[sim]`](#sim). |

### `[identity]`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `part_number` | string | no | The controller's part number. |
| `calibration_id` | string | no | Its software or calibration ID. The `nissan-legacy-tcu` behaviour sends it on the bus and needs exactly 6 ASCII characters. |
| `cvn` | integer | no | Its calibration verification number. The `nissan-legacy-tcu` behaviour sends it and needs it to fit in 16 bits. |
| `cpu` | string | no | The processor, such as `SH7058`. Shown in [Known hardware](../known-hardware.md); the code tools use it to pick the CPU when `[sim]` names none. |
| `evidence` | string | no | The [evidence grade](../../concepts/evidence-grades.md) of these facts. |
| `note` | string | no (default empty) | Where they come from. |

### `[profile]`

The capability profile: what the controller accepts and does. The simulated behaviours act
on it, and the simulator uses it to choose how a transmission reports gears (see
[Virtual gears](../../concepts/virtual-gears.md)).

| Key | Type | Required | Meaning |
|---|---|---|---|
| `gear_codes` | inline table | no | How the controller reads gear codes on the bus. Both Nissan behaviours require it. |
| `torque_cut` | inline table | no | When the controller applies a torque-reduction request. |
| `ratio_table` | inline table | no | The controller's internal gear-ratio table. |
| `ratio_plausibility` | inline table | no | A check of engine speed against output speed × table ratio. |
| `monitor` | array of tables | no (default none) | Communication monitors, written `[[profile.monitor]]`. |

`gear_codes`: forward gear *n* is code *n*, from 1 to `forward_max`. Park / neutral and
reverse codes win over forward numbers, and the first code in each list is the one a sender
puts on the bus.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `park_neutral` | array of integers | yes | Codes read as park or neutral; at least one. |
| `reverse` | array of integers | yes | Codes read as reverse; at least one. |
| `forward_max` | integer | yes | The highest forward gear the controller understands, 1 or more. |
| `unknown_as` | string or integer | yes | What any other code is read as: `"P/N"`, `"R"` or a forward gear from 1 to 15. |
| `evidence` | string | yes | Evidence grade. |
| `note` | string | no (default empty) | Where it comes from. |

`torque_cut`:

| Key | Type | Required | Meaning |
|---|---|---|---|
| `gate` | string | yes | `upshift-only` (applied only while the target gear is above the engaged gear), `always`, or `never`. Without `torque_cut` the Nissan ECM behaviour ignores requests. |
| `evidence` | string | yes | Evidence grade. |
| `note` | string | no (default empty) | Where it comes from. |

`ratio_table`:

| Key | Type | Required | Meaning |
|---|---|---|---|
| `ratios` | array of floats | yes | The ratios, 1st gear first; all positive, at least one. Its length caps virtual gears. |
| `evidence` | string | yes | Evidence grade. |
| `note` | string | no (default empty) | Where it comes from. |

`ratio_plausibility`:

| Key | Type | Required | Meaning |
|---|---|---|---|
| `enabled` | boolean | no (default `false`) | Whether the check runs. The simulator can switch it on for a run. |
| `tolerance` | float | yes | The relative error allowed, such as `0.25`. |
| `min_gear` | integer | yes | The lowest gear checked. |
| `min_output_rpm` | float | yes | The lowest output speed checked, in rpm. |
| `sustain_ms` | integer | yes | How long the error must last before the code sets, in ms. |
| `dtc` | string | yes | The trouble code it sets. |
| `evidence` | string | yes | Evidence grade. |
| `note` | string | no (default empty) | Where it comes from. |

`[[profile.monitor]]`: if any of the messages is not received for `timeout_ms`, the
controller sets `dtc`.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `messages` | array of strings | yes | Message names from the controller's message set; at least one. |
| `timeout_ms` | integer | yes | How long a message may be missing, in ms. |
| `dtc` | string | yes | The trouble code it sets. |
| `action` | string | no (default `dtc`) | `dtc` (set the code only) or `limp` (set the code and fall back to a limp mode). |
| `evidence` | string | yes | Evidence grade. |
| `note` | string | no (default empty) | Where it comes from. |

### `[params]`

Settings for the simulated behaviour, passed to it untouched. `nissan-legacy-ecm` reads none.
`nissan-legacy-tcu` reads:

| Key | Type | Required | Meaning |
|---|---|---|---|
| `pedal_integrity_fault` | string | no | The trouble code it sets when the ECM's pedal position and its complement disagree. |
| `atf_temp_c` | float | no (default `70`) | The fluid temperature it reports, in °C. |

### `[calibration]`

The calibration map: where the controller keeps each [standard table](../standard-tables.md)
in its image, how the numbers are stored, and the checksums a build must fix. A controller
with `[flash]` and no `[calibration]` gets a map with no tables from `[flash]` (see
[`[flash]`](#flash)).

| Key | Type | Required | Meaning |
|---|---|---|---|
| `size` | integer | yes | The image's size in bytes. |
| `endian` | string | yes | The byte order of numbers in the image: `big` or `little`. |
| `id` | inline table | no | Where the image's calibration ID is. See [`id`](#calibrationid). |
| `signature` | array of inline tables | no (default none) | Bytes every image of this controller has at fixed places. See [`signature`](#calibrationsignature). |
| `codec` | string | no (default the generic codec) | A codec Patina knows by this name, for images the generic codec cannot read. Patina has only the generic one so far. |
| `table` | array of tables | no (default none) | The tables, written `[[calibration.table]]`. |
| `checksum` | array of tables | no (default none) | The checksums, written `[[calibration.checksum]]`. |
| `evidence` | string | yes | Evidence grade of the map as a whole. |
| `note` | string | no (default empty) | Where it comes from. |

#### `calibration.id`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `at` | integer | yes | Where the ID starts. |
| `len` | integer | yes | Its length in bytes, 1 or more. |
| `format` | string | no (default `ascii`) | `ascii`: text, with trailing NUL, `0xFF` and spaces dropped. `number`: an unsigned integer of at most 8 bytes in the image's byte order, written in decimal (GM operating system numbers). |
| `known` | array of strings | no (default none) | The IDs this map describes: ASCII text that fits in `len`, or decimal numbers that fit in `len` bytes. Empty means any. |

#### `calibration.signature`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `at` | integer | yes | Where the bytes are. |
| `bytes` | string | yes | Hex digits, two per byte, spaces allowed: `"4afc"`. |

When Patina reads an image file (**Flash › Read Vehicle…** from a file, the TunerPro
interface, the code tools), the controllers it may be for are those whose map has the image's
size, finds every signature, and, when `known` lists IDs, finds one of them at `id`.

#### `[[calibration.table]]`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `table` | string | yes | The standard table's id, such as `spark.base`. |
| `name` | string | no | This controller's name for it, when the standard name does not fit. |
| `quantity` | string | no (default the standard table's first value quantity) | What the values measure; one of the standard table's value quantities. |
| `at` | integer | yes | Where the first value is. |
| `storage` | string | yes | How each value is stored: `u8`, `i8`, `u16`, `i16`, `u32`, `i32` or `f32`. |
| `scale` | float | no (default `1`) | Value = raw × `scale` + `offset`, in `unit`. Not zero. |
| `offset` | float | no (default `0`) | See `scale`. |
| `reciprocal` | boolean | no (default `false`) | Value = `scale` ÷ raw + `offset` instead. Needs `u8`, `u16` or `u32`. |
| `unit` | string | no (default the quantity's canonical unit) | The unit `scale` and `offset` give; see [Units](#units). |
| `mask` | integer | no | The bits of each stored number that hold the value; the other bits belong to something else and are kept. Needs `u8`, `u16` or `u32`, non-zero, within the storage. |
| `order` | string | no (default `rows`) | How a two-dimensional table's cells follow each other: `rows` (row after row) or `columns`. |
| `x` | inline table | yes | The column axis. See [Axes](#axes-x-and-y). |
| `y` | inline table | yes if the standard table has rows, otherwise not allowed | The row axis. |
| `min` | float | no | The lowest value an edit may set, in the canonical unit. The storage's own range always applies too. |
| `max` | float | no | The highest value an edit may set, in the canonical unit. |
| `evidence` | string | yes | Evidence grade of this table's placement. |
| `note` | string | no (default empty) | Where it comes from. |

#### Axes (`x` and `y`)

An axis is either **stored** in the image (`at`, `storage` and `count`) or **fixed** in the
controller's code (`breakpoints`), never both.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `quantity` | string | yes | What the axis measures; one of the quantities the standard table allows for this axis. |
| `name` | string | no | Shown instead of the quantity's title, when that says too little ("Cylinder filling efficiency" rather than "Engine load"). |
| `at` | integer | stored axes | Where the first breakpoint is. |
| `storage` | string | stored axes | How each breakpoint is stored, as for values. |
| `count` | integer | stored axes | How many breakpoints, 1 or more. |
| `breakpoints` | array of floats | fixed axes | The breakpoints, in `unit` after `scale` and `offset`; at least one. |
| `scale` | float | no (default `1`) | Breakpoint = raw × `scale` + `offset`, in `unit`. Not zero. |
| `offset` | float | no (default `0`) | See `scale`. |
| `unit` | string | no (default the quantity's canonical unit) | See [Units](#units). |
| `reciprocal` | boolean | no (default `false`) | Breakpoint = `scale` ÷ raw + `offset`. Stored axes with unsigned storage only. |

Two tables may share an axis: the same place and the same count.

#### Units

`unit` takes a unit id of the value's or axis's quantity, case-sensitive. The first id in each
row is the canonical unit, which Patina stores. Quantities not listed have only their
canonical unit.

| Quantity | Unit ids |
|---|---|
| `vehicle_speed` | `km/h`, `mph` |
| `manifold_pressure` | `kPa` (absolute), `bar`, `psi` |
| `pressure` | `kPa` (gauge), `bar`, `psi` |
| `air_mass` | `mg` (per cylinder), `g` |
| `air_flow` | `g/s`, `kg/h`, `lb/min` |
| `lambda` | `lambda`, `AFR` (gasoline, stoichiometric 14.7) |
| `time` | `ms`, `us`, `s` |
| `voltage` | `V`, `mV` |
| `temperature` | `degC`, `degF` |
| `torque` | `Nm`, `lbft` |

#### `[[calibration.checksum]]`

A checksum over a range of the image, recomputed on every build in the order listed, so a
checksum that covers another comes after it. `[[flash.checksum]]` and a patch's
`[[checksum]]` take the same keys.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `algorithm` | string | yes | The algorithm, by name. Its trailing number is its width in bits (`sum16`: 2 bytes; no number: 4 bytes). |
| `range` | array of 2 integers | yes | The bytes covered, `[start, end)`. |
| `at` | integer | yes | Where the checksum is stored. Inside the range, its own bytes are left out of the computation; it may not straddle the range's edge. |
| `skip` | array of `[start, end)` pairs | no (default none) | More spans inside the range left out, as if they were not there (other checksums stored inside it). |
| any other key | any | no | The algorithm's own settings, passed to it. |

The algorithms Patina has:

| Algorithm | Computes | Settings |
|---|---|---|
| `sum8`, `sum16`, `sum32` | The sum of the range's 8-, 16- or 32-bit words, in the image's byte order. | `store` |
| `xor8`, `xor16`, `xor32` | The exclusive-or of the range's words. | `store` |
| `crc32` | CRC-32 (IEEE 802.3, as in zip and PNG). | `store` |

`store` says how the result is stored: `value` (the default), `complement` (bits inverted)
or `negate` (so the words, checksum included, add up to zero). An algorithm a family needs
that is not here is added to Patina's calibration code (`patina-cal`), not to a vendor crate.

### `[flash]`

How Patina reads a controller's image and writes one back over its bus: the method that does
it, by name, and the facts Patina's flash engine enforces whatever the method. See
[Reflash a controller](../../howto/reflash.md) for what every read and write checks.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `method` | string | yes | The flash method, by the name a vendor crate registers. This build has `nissan-ncs-can`; [Command line](../command-line.md#flash-methods) lists the methods and the controllers that use them. |
| `size` | integer | yes | The image's size in bytes. |
| `endian` | string | no (default `big`) | The byte order the checksums are computed in: `big` or `little`. |
| `match` | array of inline tables | yes | The software the method was worked out on: bytes an image must hold, at least one entry. Each is `{ at, text }` (ASCII) or `{ at, bytes }` (hex digits). |
| `writes` | array of 2 integers | yes | The span the method erases and writes, `[start, end)`. Everything outside it must already be what the controller holds. |
| `kept` | array of `[start, end)` pairs | no (default none) | Spans the controller's own reprogramming code rewrites by itself (a log of reprogrammings, a start marker): afterwards they may differ from the image. |
| `checksum` | array of tables | no (default none) | The sums the controller checks, written `[[flash.checksum]]`, with the keys of [`[[calibration.checksum]]`](#calibrationchecksum). Each must hold on an image before it is written. |
| `params` | table | no (default empty) | The method's own settings, written `[flash.params]`, passed to it untouched. |
| `evidence` | string | yes | Evidence grade. Patina does not refuse a lower grade, but a wrong `[flash]` writes wrong bytes: grade it `O` before you write a real controller with it. |
| `note` | string | no (default empty) | Where it comes from. |

A controller with `[flash]` and no `[calibration]` gets a calibration map with no tables:
the image's size and byte order, the first `text` match as its calibration ID, every match as
its signature, and the flash checksums as its checksums. Its images are then identified, a
tune project starts from one, and a version builds with its sums fixed, before any table is
mapped.

#### `[flash.params]` for `nissan-ncs-can`

The Nissan boot-loader method needs every one of these.

| Key | Type | Meaning |
|---|---|---|
| `request` | integer | The CAN identifier the tester sends on. |
| `response` | integer | The CAN identifier the controller answers on. |
| `scode_at` | integer | Where the image's boot block keeps the word the loader decodes the transferred data with. |
| `key_slots` | array of integers | Where the boot loader keeps its security-access key words. |
| `erase` | string | Hex bytes sent after the erase request to erase the application's blocks. |
| `record_at` | integer | Where the reprogramming record the method logs when it finishes is copied from. |
| `record_len` | integer | That record's length in bytes. |
| `read_max` | integer | The most bytes the application answers in one read, up to 255. |
| `read_address_bytes` | integer | Optional. How many bytes of address a read carries: `4` (the default), `3` (the KWP2000 form) or `2`. |
| `read_length_bytes` | integer | Optional. How many bytes of length follow the address: `1` or `2`. By default `2` after a 4-byte address, else `1`. |
| `read_alfid` | boolean | Optional. Whether a read carries a UDS/KWP addressAndLengthFormatIdentifier byte before the address (high nibble = length bytes, low nibble = address bytes). Default off. |
| `read_sessions` | array of integers | Optional. The diagnostic sessions (service 10 sub-bytes) to enter before reading, in order; the read happens in the last. A session the module answers code 12 to is skipped. Default `[0xC0, 0xFB]`. |
| `block` | integer | Bytes per write frame: a multiple of 4, up to 252, dividing the `writes` span. |
| `start` | array of inline tables | `{ at, bytes }`: what the image must hold for the boot code to start it afterwards. |

### `[sim]`

How the simulator boots the controller's own firmware: its chip, the board around it, its
wiring to the engine, and the software versions it recognises. Patina's definition loader
passes it through; the simulator reads it. See
[Controller simulation](controller-sim.md).

## What is checked

When the definitions load (and with `patina defs`):

- A key no structure reads is an error, everywhere except in `[params]`, `[flash.params]`,
  `[sim]` and checksum entries, which other parts of Patina read (below).
- Two files with the same id, in `defs/` and a project's `defs/`, are an error.
- A controller with `behavior` needs `message_set`, and the message set must exist.
- Every `[[profile.monitor]]` message must be a message of that set.
- `gear_codes` needs at least one park / neutral and one reverse code and `forward_max` of 1
  or more; `unknown_as` is `"P/N"`, `"R"` or 1 to 15.
- `torque_cut.gate` and `monitor.action` take only the values listed; `ratio_table.ratios`
  are positive and not empty.
- `evidence` is one of `M`, `O`, `I`, `D`, `W` (or `manual`, `observed`, `inferred`,
  `derived`, `web`; any case, brackets allowed).
- In `[calibration]`: every `table` is a standard table, mapped once; `quantity` and each
  axis's quantity are ones the standard table allows; `y` is present exactly when the
  standard table has rows; `unit` belongs to the quantity; `scale` is not zero; `mask` and
  `reciprocal` have unsigned integer storage; `min` is not above `max`.
- Every table, axis, checksum slot, ID and signature lies inside the image, and none overlaps
  another, except a shared axis (same place and count) and masked values in the same bytes
  whose masks do not overlap.
- A checksum's range is not empty and ends inside the image; its `skip` spans lie inside the
  range.
- In `[flash]`: `writes` and every `kept` span start before they end and lie inside the
  image; there is at least one `match`, each with `text` or `bytes`, inside the image.
- A transmission's `controller` must be a `tcu`; a vehicle's `ecm` must be an `ecm` or a
  `pcm`; a patch's size must match its controller's image size.

Then `patina defs` checks what the definition asks of this build of Patina:

- A `behavior`, `codec`, checksum `algorithm` or flash `method` this build does not have is an
  error naming it and the ones it has.
- A checksum entry's settings beyond `algorithm`, `range`, `at` and `skip` must be ones its
  algorithm takes (`store` for every algorithm today), with a value it accepts.
- `[flash.params]` must be exactly what the flash method reads: for `nissan-ncs-can`, every
  key listed above, nothing else, and a `block` that is a multiple of 4 up to 252.
- `[sim]` must load: see [Controllers: simulation](controller-sim.md#what-is-checked).
- `[params]` keys a behaviour does not read are still ignored.

When the definition is used:
- A stock image is refused unless it has the map's size and one of its `known` IDs, every
  checksum holds, and decoding then encoding it changes no byte.
- A checksum's range, without the parts left out, must be a whole number of its words.
- A build refuses a value the storage cannot hold and any changed byte outside the tables,
  axes and checksums the map owns (for masked values, outside their bits).
- A read or write is refused unless the image fits `[flash]`: its size, every `match`, every
  checksum, and, before writing, the same bytes as the controller outside `writes`. Each
  method checks its own `[flash.params]`.

## Related

- [Definitions and vendor crates](../../concepts/definitions.md)
- [Write a definition](../../howto/write-definition.md)
- [Reflash a controller (simulator only)](../../howto/reflash.md)
- [Controller simulation](controller-sim.md)
- [Message sets](messages.md)
- [Standard tables](../standard-tables.md) and [Standard tables and units](../../concepts/standard-tables.md)
- [Evidence grades](../../concepts/evidence-grades.md)
- [Virtual gears](../../concepts/virtual-gears.md)
- [Known hardware](../known-hardware.md)
