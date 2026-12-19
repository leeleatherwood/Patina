# Message sets

A message set file describes the CAN messages a group of controllers exchange on one bus:
each message's identifier, length and period, and where each signal sits in its bytes. The
files live in `defs/messages/`, and the file name without `.toml` is the set's id, which a
controller names in its `message_set` key. [Known hardware](../known-hardware.md#message-sets)
lists every message set.

Patina uses a message set to decode frames (`patina monitor`, the discovery tools' CAN
analysis), and to encode frames in the simulator: a simulated controller sends its messages
from the set, and a vehicle's replay node sends a whole set for the modules it stands in for.

## Example

From `defs/messages/fca-8hp-pt.toml`, a message protected by a counter and a CRC, with two
signals:

```toml
name = "FCA CAN-C as the ZF 8HP Gen 1 TCU (1034420267) sees it"
bitrate = 500_000
note = "Received and sent messages of the 8HP70 Gen 1 TCU on an FCA vehicle's CAN-C … All [W] for Patina."
sources = [
  "8hp-tcu-open 1034420267_can_messages.csv, _can_rx_messages.csv, _can_rx_signals.csv, _can_tx_signals.csv",
  # …
]

# …

[[message]]
name = "ECM_ENGINE"
id = 0x108
sender = "ecm"
dlc = 8
period_ms = 10
evidence = "W"
note = "timeout 50 ms in the TCU (raw 5); …"
counter = { byte = 6, msb = 7, len = 4 }
crc8 = 7

[[message.signal]]
name = "engine_speed"
sig = "engine_speed"
byte = 0
msb = 7
len = 16
evidence = "W"
note = "B0:B1; 1 rpm/bit …"

[[message.signal]]
name = "torque_actual"
sig = "engine_torque_actual"
byte = 2
msb = 4
len = 13
scale = 0.25
offset = -500.0
invalid = 0x1FFF
evidence = "W"
note = "B2[4:0]:B3, T1: actual engine torque …, N*m = raw x 0.25 - 500 …"
```

From `defs/messages/nissan-legacy-body.toml`, a message the simulator sends with fixed bytes:

```toml
[[message]]
name = "RX_280"
id = 0x280
dlc = 8
period_ms = 20
evidence = "O"
data = "00 00 80 00 00 00 00 00"
note = """…"""
```

## Bit fields

Every field in a message (a signal, the counter) is a run of bits given by three numbers:

- `byte`: the byte holding the field's most significant bit, counting from 0.
- `msb`: that bit's position in the byte, 7 (most significant) to 0.
- `len`: the field's length in bits, 1 to 32.

The field runs from `msb` down toward bit 0, then continues at bit 7 of the next byte
(big-endian, "Motorola forward" order). So `byte = 3, msb = 3, len = 4` is the low nibble of
byte 3, and `byte = 2, msb = 4, len = 13` is the low five bits of byte 2 followed by all of
byte 3.

## Keys

### Top level

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | The set's name, shown to people. |
| `bitrate` | integer | yes | The bus speed in bit/s, for example `500_000`. |
| `note` | string | no | Where the set comes from and what is still open. |
| `sources` | array of strings | no (default none) | The sources the set was taken from. Patina appends them to the note as "Sources: …". |
| `message` | array of tables | no (default none) | The messages, one `[[message]]` table each. |

The set has no `evidence` of its own: every message and every signal carries one.

### `[[message]]`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | The message's name, unique in the set. Vendor code and a controller's `[[profile.monitor]]` find messages by this name. |
| `id` | integer | yes | The CAN identifier, usually written in hex (`0x174`). |
| `extended` | boolean | no (default `false`) | `true` for a 29-bit identifier. |
| `sender` | string | no | The kind of controller that sends it (`ecm`, `tcu`, `abs`, `bcm` …). Free text; the discovery tools show it. |
| `dlc` | integer | yes | The number of data bytes, 0 to 8. |
| `period_ms` | integer | yes | How often it is sent, in ms. A simulated controller does not send a message whose period is `0`. |
| `evidence` | string | yes | The evidence grade of the message's layout: `M`, `O`, `I`, `D` or `W`. |
| `note` | string | no | Where the layout comes from; what the bytes not described as signals hold. |
| `counter` | inline table | no | A rolling counter field: `{ byte, msb, len }` as in [Bit fields](#bit-fields). |
| `crc8` | integer | no | The byte that holds a CRC-8 over every byte before it. |
| `data` | string | no | The bytes outside the signals, as hex text (`"00 80 00"`, spaces allowed), for a simulated sender. |
| `answers` | array of inline tables | no (default none) | Bytes a simulated sender copies from another message it hears: a partner's answer to a controller's challenge. See below. |
| `signal` | array of tables | no (default none) | The signals, one `[[message.signal]]` table each. |

`counter` takes exactly these keys:

| Key | Type | Required | Meaning |
|---|---|---|---|
| `byte` | integer | yes | The byte holding the counter's most significant bit. |
| `msb` | integer | yes | That bit's position, 7 to 0. |
| `len` | integer | yes | The counter's length in bits. |

The CRC in `crc8` is CRC-8 SAE J1850: polynomial `0x1D`, initial value `0xFF`, no
reflection, final XOR `0xFF`. A decoded message reports whether its CRC holds; an encoded
one gets the CRC computed after every other byte is in place.

`data` gives the bytes a simulated sender puts in a frame before it writes the signals,
counter and CRC over them. Bytes it does not give are zero. A message that is only decoded
never needs it.

`answers` takes one inline table per byte, with exactly these keys. Each frame the sender
sends carries the answer to the byte it last heard; until it has heard one, the byte is
`data`'s.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `id` | integer | yes | The message heard. |
| `byte` | integer | yes | Its byte to answer, 0 to 7. |
| `at` | integer | yes | Where the answer goes in this message, 0 to 7. |
| `complement` | boolean | yes | `true` to send the byte with every bit flipped, `false` to send it as heard. |

```toml
# The QX56's VVEL module answers the ECM's challenge (0x22B byte 6) with its complement.
answers = [{ id = 0x22B, byte = 6, at = 6, complement = true }]
```

### `[[message.signal]]`

A signal maps a field of the message to a canonical signal, Patina's common name for a value
any controller may send.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | The signal's name in this message. |
| `sig` | string | yes | The canonical signal it carries; one of the names below. |
| `byte` | integer | yes | The byte holding the field's most significant bit. |
| `msb` | integer | yes | That bit's position, 7 to 0. |
| `len` | integer | yes | The field's length in bits, 1 to 32. |
| `scale` | float | no (default `1.0`) | Physical value = raw × `scale` + `offset`. Must not be 0. |
| `offset` | float | no (default `0.0`) | Added after scaling. |
| `invalid` | integer | no | The raw value that means "not available". It decodes to no value; an encoded signal with no value is sent as it (as 0 when none is given). |
| `evidence` | string | yes | The evidence grade of this signal's position and scaling. |
| `note` | string | no | How the signal was found; what its codes mean. |

The physical value is in the canonical signal's unit:

| `sig` | Value |
|---|---|
| `engine_speed` | engine speed, rpm |
| `engine_torque_actual` | actual engine torque, after interventions, N·m |
| `engine_torque_demand` | driver-demanded engine torque, before interventions, N·m |
| `pedal_position` | accelerator pedal position, % |
| `pedal_position_complement` | the protocol's integrity copy of the pedal position, % |
| `gear_engaged_code` | engaged gear, as the protocol's gear code |
| `gear_target_code` | target gear, as the protocol's gear code |
| `shift_type_code` | shift type, as the protocol's code |
| `output_shaft_speed` | transmission output shaft speed, rpm |
| `vehicle_speed` | road speed, km/h |
| `turbine_speed` | torque converter turbine (input shaft) speed, rpm |
| `torque_reduction_request` | requested torque reduction, as a fraction of net torque, 0 to 1 |
| `atf_temperature` | transmission fluid temperature, °C |
| `ident_page` | identification page number (calibration ID and CVN paging) |
| `ident_data` | identification data byte for the current page |
| `brake_switch` | brake pedal switch, as the message codes it |
| `ignition_state` | ignition (key) state, as the message codes it |
| `selector_lever` | selector lever position, as the message codes it |
| `coolant_temperature` | engine coolant temperature, °C |
| `engine_state` | engine operating state (stopped, cranking, running …), as the message codes it |
| `intake_lift_target` | intake valve lift asked for (variable valve lift), % of full lift |
| `intake_lift` | intake valve lift reached, % of full lift |

A gear code is turned into a gear by the receiving controller's gear coding, in its
definition's `[profile]` (see [Controllers](controllers.md)).

## In the simulator

A message set's messages are sent in the simulator in two ways:

- **By a simulated controller** (a controller definition with a `behavior`). The vendor code
  finds the messages it sends and receives by `name`, so a set used by a behaviour must have
  the names that behaviour expects. It sends each one every `period_ms` with its signals,
  its counter (the Nissan behaviours count 0 to 15) and its CRC.
- **By a replay node** in a vehicle's `[sim]` (`kind = "replay"`, `message_set = "…"`,
  optionally `omit = [0x358]`). It stands in for modules that are not simulated: it sends
  every message of the set but those omitted and those with 29-bit identifiers, each every
  `period_ms` (every 1 ms when it is 0). Each frame is the message's `data`, with the signals
  the simulated vehicle has a value for (such as `vehicle_speed`), the others at their
  `invalid` value, the counter at 0 and the CRC computed. That is often enough for a
  controller that only checks it still hears its neighbours. See [Vehicles](vehicles.md).
  A message with `answers` carries them. The set's messages the node omits it hears instead:
  their signals, decoded from the last frame of each, it gives to the vehicle (the QX56's
  VVEL module hears the lift the ECM asks for in `0x22B` and passes it to the engine).

## What is checked

When the file loads (`patina defs`):

- Unknown keys anywhere in the file, `counter` included, are errors.
- `evidence` is a known grade on every message and every signal.
- `sig` is one of the canonical signal names.
- `scale` is not 0.
- `dlc` is at most 8, and `id` fits in 11 bits (29 with `extended = true`).
- `data` is hex, two digits per byte, and no longer than `dlc`.
- Every field (signals, counter, the `crc8` byte) has a length of 1 to 32 bits and an
  `msb` of 7 or less, ends inside `dlc`, and overlaps no other field.
- No two messages share a name, or an identifier of the same length.

When the definitions are cross-checked: a controller's `message_set` names a set that
exists, and every message its `[[profile.monitor]]` entries watch is in it.

When the simulator builds a vehicle: a replay node's `message_set` exists, and at least one
message is left to send after `omit`.

## Related

- [Definition files](index.md): ids, a project's `defs/`, evidence and `patina defs`.
- [Controllers](controllers.md): `message_set`, gear coding and communication monitors.
- [Vehicles](vehicles.md): the buses in the simulator and their replay nodes.
- [Monitor a CAN bus with a CANable](../../howto/monitor-can.md)
