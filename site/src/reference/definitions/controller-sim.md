# Controllers: simulation (`[sim]`)

The `[sim]` section of a controller definition says how to run that controller's own software
on an emulated board, turning a simulated engine. It sits in the controller's file in
`defs/controllers/`, whose name without `.toml` is the controller's id. The rest of the file is
described in [Controllers](controllers.md). The **In the simulator** column of
[Known hardware](../known-hardware.md) shows which controllers have one ("runs its
firmware").

## Overview

Patina's definition loader passes `[sim]` through untouched. The simulator reads it when it
loads a controller's rig: the virtual car (`patina-bench`), the simulation sessions
(`sim_open` and the other `sim_` MCP tools), and the analysis tools that run an image on its
board. An image finds its controller's `[sim]` by its software's signature
(`[[sim.software]] match`). For how the virtual car works and what in it is invented, see
[The simulator and the virtual car](../../concepts/simulator.md). For the method of writing a
`[sim]` section, see [Bring up a controller in the simulator](../../howto/bring-up.md).

| Part | What it is for |
|---|---|
| [`[sim]` top level](#sim-top-level) | the chip, the engine it is wired to, the vehicle behind it, the diagnostic CAN controller |
| [`[sim.board]`, SH7058](#simboard-on-an-sh7058) | what is wired around an SH7058: held inputs, companion chips, the key, the power relay, the watchdog, switches |
| [`[sim.board]`, MC68336](#simboard-on-an-mc68336) | the same for an MC68336-family board, plus its clocks, external chips, time processor functions, crank decoder, throttle module and the transmission it shifts |
| [`[sim.wiring]`](#simwiring) | the controller's wiring to the engine: which input each wheel drives, injector and coil outputs, sensors and their curves, throttle motor, cam phasers, EVAP valves |
| [`[[sim.software]]`](#simsoftware) | each software version: the bytes that identify its images, RAM held for a run, its fault records, named RAM values |
| [`[sim.checks]`](#simchecks) | what a healthy car on this controller does, for the technician checks |

Two chips are emulated, named in `[sim] cpu`:

| `cpu` | Chip | Controllers today |
|---|---|---|
| `sh7058` | Renesas SH7058 (SH-2E) | the Nissan VK56DE engine controller |
| `mc68336` | Motorola MC68336 family (CPU32) | the GM P59 |

Any other value is refused when the rig loads, with a message that there is no emulator for
that chip yet. The keys `[sim.board]` takes depend on `cpu`.

Evidence: the SH7058 board and the wiring have no `evidence` keys, so their grades go in
comments beside each value. `[[sim.software.hold]]`, `[sim.software.faults]`,
`[[sim.software.ram]]` and every `[sim.checks]` limit require an `evidence` field. Most
MC68336 board entries take an optional `evidence` and `note`. See
[Definition files](index.md) for what the grades mean.

## Example

An SH7058 controller, trimmed from `defs/controllers/nissan-ecm-vk56de-armada-2011.toml`:

```toml
[sim]
cpu = "sh7058"
engine = "vk56de"
diagnostic_can = 1
note = "Board and wiring from the 9GC4B (2011 Armada) image run in the simulator."

[sim.board]
pins = [[0xffff_f72c, 0x0001, 0x0001]]
analog = [[12, 818], [11, 450], [23, 450]]
pulses = [["TI3D", 20.0]]
repeaters = [[0, [0xaa, 0x55]]]
switches = [{ name = "park_neutral", pin = [0xffff_f72c, 0x04], on_high = false }]
key = [0xffff_f75e, 0x10]
power_hold = [0xffff_f75e, 0x40]

[sim.board.watchdog]
register = 0xffff_f75e
mask = 0x20
timeout_ms = 50.0
start_ms = 300.0
# …

[sim.wiring]
wheels = { crank = "TIA0", cam = "TI1E", intake_cam_bank1 = "TI4D", intake_cam_bank2 = "TI4C" }
injectors = ["TO8A", "TO8B", "TO8C", "TO8D", "TO8E", "TO8F", "TO8G", "TO8H"]
spark = ["PULS0", "PULS1", "PULS2", "PULS3", "PULS4", "PULS5", "PULS6", "PULS7"]
coil_active_low = true
throttle_motor = { open = [0xffff_f510, 0xffff_f508], close = [0xffff_f512, 0xffff_f50a] }

[[sim.wiring.sensors]]
channel = 3
position = 0
quantity = "coolant_c"
curve = [[-20.0, 4.5], [6.0, 4.0], [19.0, 3.5], [34.0, 3.0], [43.0, 2.5], [56.0, 2.0], [70.0, 1.5], [89.0, 1.0], [123.0, 0.5]]
# …

[[sim.software]]
name = "9GC4B"
match = [{ at = 0x7000, text = "9GC4B" }]
ram_test = [0x9b3f2, 0x9b3fa, 0x9b43c, 0x9b5be, 0x9b5c6, 0x9b5fa, 0x9b814, 0x9b84a]
# … [[sim.software.hold]] entries

[sim.software.faults]
records = 0xffff_6098
record_size = 3
count = 270
codes = 0x122e4
code_size = 12
code_at = 2
evidence = "O"

[[sim.software.ram]]
name = "engine speed"
address = 0xffff_121a
size = 2
scale = 3.125
unit = "rpm"
evidence = "O"

[sim.checks]
idle_rpm = { min = 500, max = 800, evidence = "O", source = "idles 587-639 rpm warm in park in the simulator" }
```

An MC68336 controller, trimmed from `defs/controllers/gm-pcm-p59.toml`:

```toml
[sim]
cpu = "mc68336"
engine = "lq4"
vehicle = "gm-2500-2004-lq4"

[sim.board]
ips = 4000000.0
fsys = 24000000.0
fref = 32768.0
clock_evidence = "I"
ignition = 6
kept_ram = [[0xff8000, 0x1000]]

[[sim.board.chips]]
name = "asic"
start = 0xffe000
len = 0x800

[[sim.board.chips.fixed]]
address = 0xffe0e0
value = 0xa3
evidence = "O"
# …

[[sim.board.transmission.solenoids]]
name = "A"
address = 0xfffa11
bit = 2
evidence = "O"
# …

[sim.board.crank.reference]
every = 6
tooth = 0
level = 3
ack_address = 0xffe2f4
ack_mask = 0x1000
tpu_channel = 0
evidence = "I"
# …

[sim.wiring]
wheels = { crank = "crank", cam = "cam" }

[[sim.wiring.sensors]]
frequency = "mass air flow"
quantity = "maf_gps"
curve = [[0.0, 1450.0], [6.36, 2800.0], [121.03, 8000.0], [417.19, 12000.0]]
```

## Keys

Addresses are the chip's: register and RAM addresses as the processor sees them, image
addresses as offsets in the image. A key whose type is float also takes an integer.

### `[sim]` top level

| Key | Type | Required | Meaning |
|---|---|---|---|
| `cpu` | string | yes | The chip the simulator emulates for this controller: `sh7058` or `mc68336`. |
| `engine` | string | no | The engine definition (id) the controller is wired to; it must have a `[sim]` section. Without it the board runs with no engine. |
| `vehicle` | string | no | `mc68336` only: the vehicle definition whose transmission and chassis the board drives through `[sim.board.transmission]`. That vehicle's engine controller and engine must be this controller and its `engine`. An SH7058 board ignores it: its vehicle comes from the [vehicle definitions](vehicles.md). |
| `diagnostic_can` | integer | no (default 0) | `sh7058` only: the CAN controller wired to the diagnostic connector (0 or 1). An MC68336 board talks on J1850 instead. |
| `note` | string | no | Free text, shown with the rig. |
| `board` | table | no (default a bare chip) | `[sim.board]`: what is wired around the chip. Its keys depend on `cpu`. |
| `wiring` | table | no | `[sim.wiring]`: the wiring to `engine`. |
| `software` | array of tables | no | `[[sim.software]]`: the software versions the controller runs. |
| `checks` | table | no | `[sim.checks]`: limits for the technician checks. |

### `[sim.board]` on an SH7058

Every key is optional; an empty board is the chip alone. No key in this table takes
`evidence` or `note`: put grades in comments.

| Key | Type | Meaning |
|---|---|---|
| `pins` | array of [integer, integer, integer] | Port pins driven from outside: [port data register, pin mask, levels]. |
| `analog` | array of [integer, integer] | A/D inputs held at a reading: [channel, 10-bit reading 0–1023]. |
| `mux` | table | Analog multiplexers in front of some A/D channels, switched by the same port pins. See [`mux`](#mux). |
| `muxed` | array of [integer, integer, integer] | Readings behind the multiplexer: [channel, position, 10-bit reading]. A channel with no reading at the position selected reads its `analog` value. |
| `looped` | array of tables | A/D inputs that read one of the controller's own port outputs back. See [`looped`](#looped). |
| `shift_registers` | array of [integer, integer, integer] | Shift-register chips on a clock-synchronous serial channel: [serial channel, select port data register, select mask], selected while low. While selected, one clocks out what it was sent the previous time. |
| `pulses` | array of [string, float] | Square waves on timer inputs: [input name such as `"TI3D"`, period in ms]. |
| `repeaters` | array of [integer, array of integers] | Chips on a clock-synchronous serial channel with no select pin that answer each byte with the next of a repeating pattern: [serial channel, pattern bytes]. |
| `responders` | array of tables | Chips on a clock-synchronous serial channel that answer each command with a fixed reply (driver chips' status). See [`responders`](#responders). |
| `eeprom` | table | The board's 25-series serial EEPROM. See [`eeprom`](#eeprom). |
| `pwm_senses` | array of tables | Port inputs reading back loads driven by PWM outputs. See [`pwm_senses`](#pwm_senses). |
| `key` | [integer, integer] | The key (ignition switch) input: [port data register, pin mask], high with the key on, held high from reset. |
| `power_hold` | [integer, integer] | The output that holds the controller's power relay on: [port data register, pin mask]. After key-off the board stays powered while it is high. |
| `watchdog` | table | A watchdog outside the processor, fed by toggling a port output. See [`watchdog`](#watchdog). |
| `waves` | array of tables | Port inputs driven by square waves, such as another chip's heartbeat. See [`waves`](#waves). |
| `outputs` | array of [integer, integer] | Registers whose bits drive outputs, logged as pins: [register, bit mask]. |
| `switches` | array of tables | Switches outside the board on port inputs, set by name, off at reset. See [`switches`](#switches). |

CAN frames for the controller to receive are set by the tools for a run, never in the
definition.

#### `mux`

The multiplexer's position is `(register >> shift) & mask`, the port data register as the
controller last wrote it. A board may have several, one in front of each channel listed, all
switched by the same pins. To find the channels, probe the reads of the A/D result registers
(`sim_probe` `reads`) with the writes of the select register: a channel behind one is read in
the routine that steps the position, at each step.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `register` | integer | yes | The port data register whose bits select the position. |
| `shift` | integer | yes | How far right to shift the register. |
| `mask` | integer | yes | The bits left after the shift. |
| `channels` | array of integer | yes | The A/D channels behind a multiplexer. The others read their own value whatever the pins select. |

#### `looped`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `channel` | integer | yes | The A/D channel. |
| `register` | integer | yes | The port data register of the output it reads. |
| `mask` | integer | yes | The output's bit. |
| `high` | integer | yes | The 10-bit reading while the output is set. |
| `low` | integer | yes | The 10-bit reading while it is clear. |
| `position` | integer | no | On a channel behind the multiplexer, the position at which it reads the output back. Its other positions read what `muxed` wires there. Absent: at every position. |

#### `eeprom`

The EEPROM starts blank (every byte 0xFF) unless a saved controller state supplies its
contents.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `channel` | integer | yes | The serial channel it is on. |
| `select` | [integer, integer] | yes | Its select pin: [port data register, bit mask], selected while low. |
| `size` | integer | yes | Its size in bytes. |
| `address_bytes` | integer | yes | Address bytes after each command. |

#### `pwm_senses`

The pin reads low while the driver is on more than half the time (the duty register at least
half the cycle register), else high.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `register` | integer | yes | The port data register of the sense input. |
| `mask` | integer | yes | Its bit. |
| `duty` | integer | yes | The PWM output's duty register. |
| `cycle` | integer | yes | The PWM output's cycle register. |

#### `responders`

A chip selected by a port pin (while low) that answers commands with fixed replies. It can only
answer a command after hearing it: the reply to the last byte of one selection is clocked out
first in the next. Later bytes, and the reply to a command not listed, read `0xFF`, as nothing
answering does.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `channel` | integer | yes | The serial channel it is on. |
| `select` | [integer, integer] | yes | Its select pin: [port data register, pin mask]. |
| `answers` | array of [integer, integer] | yes | [command, reply] pairs. |

```toml
# The QX56 ECM's injector driver chips, on SCI3 (the replies [I]).
[[sim.board.responders]]
channel = 3
select = [0xffff_f74e, 0x04]
answers = [[0x3f, 0x00], [0x2f, 0x03]]
```

#### `watchdog`

Left unfed past its time, the watchdog resets the processor. With the key off that powers the
board down; with the key on the processor starts again from reset.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `register` | integer | yes | The port data register of the output that feeds it. |
| `mask` | integer | yes | That output's bit: each change of level feeds it. |
| `timeout_ms` | float | yes | How long it waits between feeds, ms. |
| `start_ms` | float | no | How long it waits for the first feed after a reset, ms, when longer than `timeout_ms`. |

#### `waves`

High for the first half of each period from reset, low for the second.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `register` | integer | yes | The port data register of the input. |
| `mask` | integer | yes | The input's bit. |
| `period_ms` | float | yes | The period, ms. |

#### `switches`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | What the switch reports. The vehicle simulator sets `park_neutral` from the selector (on in P and N). The board itself sets `starter` from the engine's starter motor (on while it turns): the start signal an engine controller takes from the starter circuit. |
| `pin` | [integer, integer] | yes | [port data register, pin mask]. |
| `on_high` | boolean | yes | `true`: the pin is high while the switch is on; `false`: low while it is on. |

### `[sim.board]` on an MC68336

| Key | Type | Required | Meaning |
|---|---|---|---|
| `ips` | float | yes | Emulated instructions per second: turns instructions into time. |
| `fsys` | float | yes | The system clock, Hz: the time processor's timebases and the serial bus's bit rate. |
| `fref` | float | yes | The periodic timer's reference clock, Hz. |
| `clock_evidence` | string | no | The evidence grade of the three clocks. |
| `chips` | array of tables | no | External chips on chip selects, as registers. See [`chips`](#chips). |
| `tpu` | array of tables | no | What each time processor (TPU) function number does, as far as the controller can see. See [`tpu`](#tpu). |
| `analog` | array of tables | no | Analog inputs held at a voltage. See [`analog`](#analog). |
| `crank` | table | no | The crank decoder: how the controller sees the engine turn and where it puts fuel and spark. See [`crank`](#crank). |
| `frequencies` | array of tables | no | Frequency inputs counted by an external chip, such as a mass air flow meter. See [`frequencies`](#frequencies). |
| `serial_throttle` | table | no | A throttle module the controller commands over a serial link. See [`serial_throttle`](#serial_throttle). |
| `spi` | array of tables | no | Other chips on the serial peripheral bus (QSPI) that answer every transfer with one word. See [`spi`](#spi). |
| `ignition` | integer | no | The analog channel the ignition switch's voltage is read on. With the key off it reads 0 V while the board stays powered for its after-run. |
| `kept_ram` | array of [integer, integer] | no | RAM kept while the board is unpowered, on its standby supply: [start, bytes]. |
| `transmission` | table | no | The transmission the controller shifts itself. See [`transmission`](#transmission). |

Do not write `cpu` here: the simulator takes it from `[sim] cpu`.

#### `chips`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | The chip's name, used by `crank.outputs.chip`. |
| `start` | integer | yes | Its first register address. |
| `len` | integer | yes | The bytes of address space it takes. |
| `counters` | array of tables | no | Free-running 16-bit counters in it. |
| `fixed` | array of tables | no | Word registers that always read one value. |
| `read_masks` | array of tables | no | Register ranges whose reads keep only some bits of what was written. |
| `inputs` | array of tables | no | Input pins on its byte registers, driven from outside the board. |
| `note` | string | no | Free text. |

Each entry of the four lists also takes `evidence` and `note` (strings, optional):

- `counters`: `address` (integer, required), `hz` (float, required: the counting rate).
- `fixed`: `address` (integer, required), `value` (integer 0–65535, required: what it reads).
- `read_masks`: `start` and `end` (integers, required: the word registers from `start` up to,
  not including, `end`), `mask` (integer, required: the bits a read keeps).
- `inputs`: `address` (integer, required: the byte register), `mask` (integer 0–255, required:
  the input pins), `levels` (integer, default 0: their levels until something drives them).

#### `tpu`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `function` | integer | yes | The TPU function number. Which number does what is data, never code. |
| `kinds` | array of inline tables | yes | What the function does, one or more behaviours below. |
| `evidence` | string | no | Evidence grade. |
| `note` | string | no | Free text. |

Each behaviour names its `kind`; every other field of it is required. A word is one of the
channel's eight 16-bit parameter words (0–7).

- `kind = "stamp_on_request"`: on host service request `hsr`, the time (TCR1) is written to
  word `word`.
- `kind = "done_flag"`: when a host service request is done, `mask` is set in word `word`.
- `kind = "holds"`: word `word` holds `value`, as the function leaves it when its input is at
  its nominal value.
- `kind = "counts"`: word `word` is a free-running count at `hz`.
- `kind = "serial_out"`: a serial output. On host service `hsr` the bytes in words from
  `data_word` (high byte first) go out, as many as bits 8–11 of word `count_word` say.
  `done_mask` in word `done_word` is the channel's ready flag, set when the last bit is out:
  `bits` bit times a byte, a bit time being word `bit_word` in TCR1 ticks.
- `kind = "serial_in"`: a serial input. A frame arriving is put in the words from `data_word`
  and the channel's interrupt is raised.

#### `analog`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | What the input is. |
| `channel` | integer | yes | The analog (QADC) channel. |
| `volts` | float | yes | Its voltage, 0 to the 5 V reference. |
| `evidence` | string | no | Evidence grade. |
| `note` | string | no | Free text. |

#### `crank`

The decoder times the engine definition's crank wheel (wired as `crank` in
[`[sim.wiring]`](#simwiring)): its tooth count comes from that wheel, which must have evenly
spaced teeth, none missing, turning with the crank.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `period` | table | yes | The register the decoder keeps the last tooth's period in. |
| `reference` | table | yes | The reference interrupt raised every few teeth. |
| `tpu` | table | no | A TPU channel the teeth are also timed on. |
| `cam` | table | no | How the controller sees the cam. Needs a cam wheel wired as `cam`. |
| `position` | table | no | A chip on the serial bus that answers which tooth of the turn the crank is at. |
| `outputs` | table | no | Where fuel and spark are read at each reference. |
| `teeth` | integer | no | Teeth on the wheel; set from the engine's crank wheel, so leave it out. |
| `evidence` | string | no | Evidence grade. |
| `note` | string | no | Free text. |

Every table below also takes `evidence` and `note` (strings, optional), except
`injection_end` and `port_c`.

- `period`: `address` (integer, required), `hz` (float, required: the rate it counts at).
- `reference`:
  - `every` (integer, required): teeth between references.
  - `tooth` (integer, default 0): the tooth the first reference comes on.
  - `level` (integer, required): the interrupt level.
  - `vector` (integer, default 0): the interrupt vector; 0 means an autovector.
  - `ack_address`, `ack_mask` (integers, required): writing any of the mask's bits to the
    address acknowledges the interrupt.
  - `tpu_channel` (integer, optional): a TPU channel whose interrupt flag is raised at each
    reference too.
- `tpu`: `channel`, `time_word` (the last tooth's time), `period_word` (its period in TCR1
  ticks); integers, all required.
- `cam`:
  - `levels` (array of tables): register bits that read the cam's level, each `address` and
    `mask` (integers, required) and `lag` (integer, default 0: the level as it was this many
    teeth ago, a latch).
  - `counters` (array of tables): 16-bit registers counting the cam's edges, each `address`
    (integer, required) and `rising` (boolean, required: rising edges, else falling).
  - `tpu` (table): a TPU channel the cam is wired to, `channel`, `level_word` and
    `level_mask` (integers, required): its level shows in that word, and it interrupts on the
    cam's first rising edge.
  - `rise`, `high` (integers): where the cam is high, in crank teeth; set from the engine's
    cam wheel, so leave them out.
- `position`:
  - `pcs` (integer, required): the chip select pattern it answers to.
  - `port_c` (inline table, optional): its chip select pin on port C, `bit` (integer,
    required) and `level` (integer, default 0: selected at this level).
  - `command` (integer, required): the question it answers; anything else it answers 0.
  - `shift` (integer, required): the tooth is answered shifted left this far.
  - `bits` (integer, optional): the question's length in bits.
- `outputs`:
  - `chip` (string, required): the external chip (from `chips`) holding the registers.
  - `injectors` (integer, required): the first injector pulse word, one word per cylinder
    in firing order.
  - `injector_hz` (float, required): the rate the pulse words count in.
  - `injector_offset` (integer, optional): a register the chip adds to every pulse.
  - `spark` (integer, required): the spark word, the angle after the reference in 1/256 of
    a tooth.
  - `spark_offset` (integer, default 0): added to the spark word.
  - `injection_btdc` (float, optional): the end of injection, crank degrees before the
    cylinder's top dead centre (0–720). Without it a pulse goes into the port at once.
  - `injection_end` (inline table, optional): where the controller writes its own end of
    injection, used in place of `injection_btdc` once written: `whole` and `fraction`
    (integers, required: the registers holding whole units and 1/256 parts) and `degrees`
    (float, required: crank degrees in a unit).

#### `frequencies`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | The input's name, used by sensors and speed sensors. |
| `count_address` | integer | yes | The 16-bit register counting its edges. |
| `time_address` | integer | yes | The 16-bit register holding the last edge's time. |
| `clock_hz` | float | yes | The clock that time counts in, Hz. |
| `hz` | float | no (default 0) | The signal's frequency at start, Hz. |
| `evidence` | string | no | Evidence grade. |
| `note` | string | no | Free text. |

#### `serial_throttle`

The module moves the engine's throttle plate to the rotation the controller commands, with a
lag, and answers each command with where the plate is and where the pedal is. A field is the
low `bits` of the big-endian 16-bit word at `byte` of a frame: an inline table
`{ byte = …, bits = … }`, both required.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | What the module is. |
| `command_channel` | integer | yes | The TPU channel the controller sends its commands on (a `serial_out` function). |
| `reply_channel` | integer | yes | The TPU channel it hears the answers on (a `serial_in` function). |
| `reply_ms` | float | yes | How long after the command the answer arrives, ms. |
| `command` | field | yes | Where the command frame carries the rotation. |
| `rotation_raw` | [float, float] | yes | Raw values at rotation 0 and 1, for the command and the position alike. |
| `opening` | array of [float, float] | yes | The plate opening (0–1) against rotation (0–1), points in rising rotation. |
| `lag_ms` | float | yes | The plate's time constant, ms. |
| `reply_len` | integer | yes | The answer's length, bytes. |
| `position` | field | yes | Where the answer reports the plate's rotation. |
| `set` | array of [integer, integer] | no | Bits always set in the answer: [byte, bits]. |
| `echo` | array of [integer, integer] | no | Bits copied from the command into the answer: [byte, mask]. |
| `pedal` | inline table | no | Where the answer reports the pedal: `field` (a field) and `raw` ([float, float]: raw values at rest and fully down). |
| `checksum` | inline table | no | The answer's check byte: `kind = "negated_sum"` and `byte`, the byte that makes all bytes before it and itself sum to zero. |
| `evidence` | string | no | Evidence grade. |
| `note` | string | no | Free text. |

#### `spi`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | What the chip is. |
| `answer` | integer | yes | The word it answers every transfer with. |
| `pcs` | integer | no | The chip select pattern it answers to (any, if left out). |
| `port_c` | inline table | no | Its chip select pin on port C: `bit` (required) and `level` (default 0). |
| `evidence` | string | no | Evidence grade. |
| `note` | string | no | Free text. |

#### `transmission`

`[sim.board.transmission]` wires a transmission the controller shifts itself to the board.
It is used with `[sim] vehicle`, whose transmission definition supplies the gearbox and the
solenoid table (see [Transmissions](transmissions.md)).

| Key | Type | Required | Meaning |
|---|---|---|---|
| `solenoids` | array of tables | yes | The shift solenoid outputs, one per solenoid the transmission definition names. |
| `range` | array of tables | yes | The switches the selector moves. The first one's positions are the selector's positions. |
| `output_speed` | table | no | The output shaft speed sensor. |
| `input_speed` | table | no | The input (turbine) shaft speed sensor. |
| `converter_clutch` | table | no | The converter clutch's PWM output: its duty is the clutch's apply. |
| `note` | string | no | Free text. |

The entries below also take `evidence` and `note` (strings, optional), except `positions`.

- `solenoids`: `name` (string, required: the transmission definition's name for it),
  `address` (integer, required: a byte register), `bit` (integer, required), `on`
  (integer, default 1: the level that means on).
- `range`: `name` (string, required), `address` (integer, required: a byte register on one
  of the board's `chips`), `mask` (integer, required: its input pins), `positions` (array of
  inline tables, required):
  - `lever` (string, required): the selector position: `P`, `R`, `N`, or any forward
    position such as `D`, `3`, `2`, `1`.
  - `levels` (integer, required): the levels the switch puts on its pins there.
- `output_speed`, `input_speed`:
  - `pulses_per_rev` (float, required): pulses per shaft turn.
  - Counted by a TPU channel: `tpu_channel` (integer), `count_word` (integer, default 0) and
    `count_mask` (integer, default 0xFF): where its edge count is; `time_word` (integer,
    default 1): the word holding the last edge's time; `time_hz` (float, default the TCR1
    rate): the clock that time counts.
  - Or counted by a frequency input: `frequency` (string): a `frequencies` name.
- `converter_clutch`: `period_address` and `on_address` (integers, required): the word
  registers holding the PWM's period and its on time.

### `[sim.wiring]`

The controller's wiring to its engine. The simulator merges it into the engine definition's
`[sim]` (see [Engines](engines.md)), so the engine's mechanics stay in one file and each
controller wires them its own way. A key not listed here that the engine's `[sim]` takes
replaces the engine's value for this controller.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `wheels` | table of strings | no | Each engine wheel, by its name in the engine definition, to the input that reads it. A wheel left out is not read. SH7058: a timer input such as `"TIA0"` or `"TI1E"`. MC68336: `"crank"` or `"cam"`, the crank decoder's roles. |
| `injectors` | array of strings | no | SH7058: the injector output pins, by cylinder (the first is cylinder 1), such as `"TO8A"`. |
| `spark` | array of strings | no | SH7058: the coil output pins, such as `"PULS0"`. With one pin per cylinder each fires its own cylinder; otherwise a spark fires the cylinder whose top dead centre is next. |
| `coil_active_low` | boolean | no (default false) | SH7058: the coils charge while their pins are low and fire as they rise. |
| `throttle_motor` | inline table | no | SH7058: an electronic throttle's H-bridge, `open` and `close`, each [duty register, cycle register]. The springs and response come from the engine's `[sim.throttle_body]`, which must exist. |
| `phasers` | table | no | SH7058: each cam phaser's solenoid, by the name of the wheel it turns: [duty register, cycle register]. The wheel must be wired, and the engine must have `[sim.cam_phaser]`. |
| `evap` | inline table | no | SH7058: the EVAP valves' drives, `purge` and `vent` (forms below). The system itself is the engine's `[sim.evap]`, which must exist. |
| `rail` | inline table | no | SH7058: `{ pump_pin = "…" }`, the output that drives the high-pressure fuel pump's solenoid, high while energized: a timer output pin or a bit of the board's `outputs` (`F726.12`). The rail and its pump are the engine's [`[sim.rail]`](engines.md#simrail), which must exist. |
| `sensors` | array of tables | no | `[[sim.wiring.sensors]]`: sensors the engine drives. |

An MC68336 board reads fuel and spark from `[sim.board.crank.outputs]` and moves its throttle
through `[sim.board.serial_throttle]`, so it takes no `injectors`, `spark`,
`throttle_motor`, `phasers` or `evap`.

An EVAP drive (`purge`, `vent`) is an inline table in one of three forms:

- `{ duty = …, cycle = … }`: a PWM output's duty and cycle registers.
- `{ pin = "…", active_low = … }`: a timer output pin, driven for its share of the time high
  (low with `active_low = true`).
- `{ register = …, mask = …, active_low = … }`: a port output bit, driven while high (low with
  `active_low = true`).

`active_low` defaults to false. The vent valve closes when driven.

#### `[[sim.wiring.sensors]]`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `quantity` | string | yes | What the sensor reads (list below). |
| `curve` | array of [float, float] | yes | [quantity, volts] points in rising quantity; straight lines between them, held flat beyond the ends. For a `frequency` sensor the second value is hertz. |
| `channel` | integer | no (default 0) | The A/D channel. |
| `position` | integer | no | SH7058: the multiplexer position the sensor sits behind on `channel`. |
| `frequency` | string | no | MC68336: a `[[sim.board.frequencies]]` name the sensor drives instead of an analog channel. |
| `cylinders` | array of integers | no | `lambda`: the cylinders whose exhaust it reads (a bank's sensor); none means every cylinder's last firing. `lambda_post`: the catalyst it sits after, the one in the engine's `[[sim.catalysts]]` with these cylinders. |

Quantities: `rpm`; `maf_gps` (air mass flow, g/s); `throttle` (plate opening 0–1); `pedal`
(accelerator 0–1); `map_kpa` (manifold pressure, kPa absolute); `baro_kpa`; `coolant_c`;
`intake_c`; `fuel_c`; `steering_mpa` (power steering pressure); `battery_v`; `battery_a`
(battery current); `lambda`; `lambda_post` (after the catalyst); `evap_kpa` (the EVAP vapour
space's pressure, kPa absolute); `rail_mpa` (a direct-injection fuel rail's pressure, MPa: the
engine needs a [`[sim.rail]`](engines.md#simrail)); `pump_share` (the share of its stroke the
rail's pump last delivered, 0–1).

### `[[sim.software]]`

One entry per software version the controller runs. An image is matched to the one entry
whose every signature it holds; the entry's holds, faults and named values then apply to
that image's runs.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | The software's name, such as its software id or OS number. |
| `match` | array of inline tables | yes | The bytes that identify its images; all must hold. An empty list identifies nothing. |
| `note` | string | no | Free text, added to the controller's note for its runs. |
| `ram_test` | array of integers | no | The addresses of the store instructions in the software's RAM self-test. Their stores pass every hold, so the self-test sees RAM behave as RAM. |
| `hold` | array of tables | no | `[[sim.software.hold]]`: RAM held for a run. |
| `faults` | table | no | `[sim.software.faults]`: where the software keeps its fault records. |
| `ram` | array of tables | no | `[[sim.software.ram]]`: named RAM values to show. |

Each `match` entry: `at` (integer, required: the image offset) and exactly one of `bytes`
(string of hex digits, two per byte; spaces allowed) or `text` (string).

#### `[[sim.software.hold]]`

A hold keeps RAM bits at a value for a whole run, so the simulated engine runs where the
software would wait for a device or partner the simulator does not model. It changes nothing
in the image. The bring-up guide's rule is to replace each hold with the device it stands in
for once that device is known.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `address` | integer | yes | The RAM byte. |
| `mask` | integer | no (default 0xFF) | The bits held. |
| `value` | integer | yes | The value those bits are held at. |
| `evidence` | string | yes | Evidence grade. |
| `note` | string | no | What the held state is and why it is needed. |

#### `[sim.software.faults]`

Record `n` is `record_size` bytes at `records + n × record_size` in RAM; 0 means no fault
stored or pending. Its trouble code is the 16-bit word at `code_at` in entry `n` of the code
table, which has `code_size`-byte entries from `codes` in the image. The word is in SAE form:
the top two bits choose P, C, B or U.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `records` | integer | yes | RAM address of record 0. |
| `record_size` | integer | yes | Bytes per record. |
| `count` | integer | yes | How many records there are. |
| `codes` | integer | yes | Image offset of the code table. |
| `code_size` | integer | yes | Bytes per code table entry. |
| `code_at` | integer | yes | Offset of the code word in an entry. |
| `evidence` | string | yes | Evidence grade. |
| `note` | string | no | Free text. |

#### `[[sim.software.ram]]`

A RAM value worth watching, shown as `raw × scale + offset` in `unit`, or one bit of it.
The virtual car's inside view and the simulation sessions show these by name.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | What the value is. |
| `address` | integer | yes | Its first byte. |
| `size` | integer | no (default 1) | Bytes, big-endian: 1, 2 or 4. |
| `signed` | boolean | no (default false) | Read as a signed number. |
| `bit` | integer | no | Show this bit (0–31) alone, as 0 or 1; `scale` and `offset` are then not used. |
| `scale` | float | no (default 1) | Multiplies the raw value. |
| `offset` | float | no (default 0) | Added after scaling. |
| `unit` | string | no | The unit shown. |
| `evidence` | string | yes | Evidence grade. |
| `note` | string | no | How the value was found and how it is scaled. |

### `[sim.checks]`

Limits for the technician checks the virtual car runs (`patina-bench --check`, and the
bench's `run_checks` MCP tool): what a healthy car on this controller does. Without a limit, a
check reports what it measured and fails only on what is wrong for any car, such as a stall
or a pending trouble code.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `idle_rpm` | inline table | no | Mean engine speed in park, rpm: `min` and `max`. |
| `free_rev_min_rpm` | inline table | no | The highest engine speed in neutral at full pedal, rpm: `value` is the least it must reach. |
| `stall_rpm` | inline table | no | The highest engine speed in drive at full pedal against the brake, rpm: `min` and `max`. |
| `pull_min_kmh` | inline table | no | The road speed reached in 30 s at full throttle from rest, km/h: `value` is the least. |
| `pull_min_gear` | inline table | no | The highest gear reached in that pull: `value` is the least. |

Each limit is an inline table:

| Key | Type | Required | Meaning |
|---|---|---|---|
| `value` | float | no | The least the measurement may be (used when `min` is not given). |
| `min` | float | no | The least the measurement may be. |
| `max` | float | no | The most the measurement may be. |
| `evidence` | string | yes | `M`, `O`, `I`, `D` or `W`. |
| `source` | string | no | Where the limit comes from; shown with the check's result. |

## What is checked

The simulator checks `[sim]` each time it loads the controller's rig (the virtual car,
`sim_open`, the analysis tools that run an image). `patina defs` loads every rig the same way,
once for each `[[sim.software]]` entry and once without, so it finds all of the following
before anything runs. Loading refuses:

- An unknown key anywhere in `[sim]`, `[sim.board]`, `[sim.wiring]` (after it is merged into
  the engine's `[sim]`) and `[[sim.software]]`, with the table's name. The exceptions are the
  `kinds` of a `tpu` function, whose unknown fields are ignored, and `[sim.checks]`, checked
  as described below.
- A `cpu` other than `sh7058` or `mc68336`.
- An `engine` that is not an engine definition, or one with no `[sim]` section.
- A `match` entry with both or neither of `bytes` and `text`, or `bytes` that are not hex
  digits two per byte, in any software entry.
- An `evidence` on a hold, a fault table or a RAM value other than `M`, `O`, `I`, `D` or `W`,
  in any software entry.
- A sensor `quantity` the engine does not have, a `lambda_post` sensor whose `cylinders`
  match no catalyst's, and a `rail_mpa` or `pump_share` sensor or a wiring's `rail` on an
  engine without a `[sim.rail]`.
- SH7058: a `pulses` input that is not one of the chip's timer inputs, or a wheel wired to an
  input the chip does not have; an `injectors`, `spark` or `rail` pump pin that is not one of
  the chip's outputs (`TO1A`…, `TO8A`–`TO8P`, `PULS0`–`PULS7`) or a bit of the board's `outputs`
  registers (`F754.2`).
- A `wheels` entry naming a wheel the engine does not have; `throttle_motor`, `phasers` or
  `evap` when the engine has no `[sim.throttle_body]`, `[sim.cam_phaser]` or `[sim.evap]`; a
  phaser on a wheel that is not wired.
- MC68336: `[sim.wiring]` without an `engine`; an engine without a crank decoder on the board;
  no wheel wired `crank`, or a crank wheel with missing or uneven teeth or not turning with the
  crank; a decoder `cam` with no wheel wired `cam`; an engine with no firing order.
- MC68336 with a `vehicle`: a vehicle that does not exist, or whose engine controller and
  engine are not this controller and its `engine`; a transmission with no solenoid table; a
  solenoid the transmission names that `transmission.solenoids` does not wire; no `range`
  switch, a first switch with no `P`, another switch missing a position the first has; a speed
  sensor on a `frequency` the board does not have; no `transmission` on the board.

When the board is built for a run, the simulator also refuses an MC68336 `analog` channel the
chip does not have and a `crank.outputs.chip` that is not one of `chips`. Moving the selector
fails if a `range` switch's register is on none of the board's `chips`.

`patina defs` and the technician checks refuse a `[sim.checks]` key other than the five limits
above, an unknown key in a limit, and an `evidence` other than `M`, `O`, `I`, `D` or `W`.

`patina defs` warns, and still succeeds, when:

- The engine has `[sim.throttle_body]`, `[sim.cam_phaser]` or `[sim.evap]` and the wiring has
  no `throttle_motor`, `phasers` or `evap`: the simulator runs without that part (no
  electronic throttle, cams fixed, EVAP valves at rest).
- An SH7058 controller names a `vehicle`, which only an MC68336 board reads.

Some mistakes are still not caught, so check a new rig by running it: `frequency` sensors are
ignored on an SH7058 board, and `diagnostic_can`, `position` and the SH7058-only wiring keys
on an MC68336 board.

## Related

- [Bring up a controller in the simulator](../../howto/bring-up.md): the method, and which
  board devices a symptom calls for
- [The simulator and the virtual car](../../concepts/simulator.md)
- [Run the virtual car](../../howto/virtual-car.md)
- [Controllers](controllers.md): the rest of a controller definition
- [Engines](engines.md): the engine's `[sim]` that `[sim.wiring]` is merged into
- [Vehicles](vehicles.md): the buses and other controllers around a controller in the virtual car
- [Transmissions](transmissions.md): the solenoid table a `[sim.board.transmission]` wires
- [Evidence grades](../../concepts/evidence-grades.md)
