# Vehicles

A vehicle definition describes one build: a chassis with its engine, its engine controller and
its transmission and, for the virtual car, the buses and the other controllers around the
engine controller's own software. Vehicle definitions live in `defs/vehicles/`; the file name
without `.toml` is the vehicle's id (`nissan-armada-2011`, `gm-2500-2004-lq4`). Every vehicle
there is is listed in [Known hardware](../known-hardware.md#vehicles). Patina's are stock
vehicles; a build of your own goes in your [project's](../../concepts/projects.md) `defs/vehicles/`.

## Example

From a planned build kept in a project, a VK56DE swap with a ZF 8HP70, trimmed:

```toml
name = "…"
engine = "vk56de"
ecm = "nissan-ecm-vk56de-armada-2011"
transmission = "zf-8hp70"
note = "Armada transfer case with standalone relay control; the 8HP70 behind its Nissan-profile TCU."

[chassis]
mass_kg = 2500
tire_diameter_in = 32.6
final_drive = 3.357
driveline_efficiency = 0.85
rolling_resistance = 0.015
cd_a = 1.6
evidence = "I"
note = "tires the stock Armada size; axle ratio assumed to be the stock automatic ratio; mass and drag are rough guesses"

[sim]
note = "One CAN bus: the ECM firmware, the 8HP70 behind a behaviour TCU in the Nissan profile, replayed body modules."
diagnostic_bus = "can"

[[sim.buses]]
name = "can"
note = "the vehicle's CAN, 500 kbit/s, with the diagnostic connector"

[[sim.nodes]]
name = "ECM"
kind = "firmware"
can = { 1 = "can" }

[[sim.nodes]]
name = "TCU"
kind = "behavior"
controller = "zf-8hp70-tcu-nissan"
bus = "can"
obd = { request = 0x7E1, response = 0x7E9, name = "TCM-TransmisCtrl" }

[[sim.nodes]]
name = "body"
kind = "replay"
message_set = "nissan-legacy-body"
bus = "can"
```

## Keys

A float may be written as an integer (`2500` for `2500.0`).

### Top level

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | The build's name, shown to people. |
| `engine` | string | yes | The id of its engine definition. |
| `ecm` | string | yes | The id of its engine controller: a controller definition of kind `ecm`, or `pcm` for a controller that runs the engine and the transmission. |
| `transmission` | string | yes | The id of its transmission definition. |
| `note` | string | no | Free text about the build. |
| `[chassis]` | table | yes | The chassis the simulator drives. |
| `[sim]` | table | no | The vehicle as the virtual car runs it around its engine controller. |

### `[chassis]`

Read by every part of the simulator that drives the vehicle: the behaviour simulator
(`patina sim`), a behaviour transmission node in the virtual car, and the drivetrain behind
an engine controller that shifts its transmission itself.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `mass_kg` | float | yes | Mass, kg. Above 0. |
| `tire_diameter_in` | float | yes | Tire diameter, inches. Above 0. |
| `final_drive` | float | yes | Axle ratio. Above 0. |
| `driveline_efficiency` | float | yes | Share of the transmission's output torque that reaches the wheels, 0–1. |
| `rolling_resistance` | float | yes | Rolling resistance coefficient: the force as a share of the vehicle's weight. |
| `cd_a` | float | yes | Drag coefficient times frontal area, m². |
| `evidence` | string | yes | Evidence grade of the chassis data. |
| `note` | string | no | Where the figures come from. |

### `[sim]`

The buses and the controllers on them, as the virtual car runs them around the engine
controller's software (see [Run the virtual car](../../howto/virtual-car.md)). Patina's
definition loader passes the section through untouched; the virtual car reads it when it
builds the vehicle. Code knows the kinds of node; the vehicle names its members. Every
member of a bus hears every frame but its own, each emulated millisecond, and the diagnostic
connector is one more member of one bus.

The `[sim]` tables take no `evidence` key; grades go in TOML comments, as in the engine's
`[sim]` (see [Engines](engines.md#sim)). `note` keys are allowed in `[sim]`, on buses and
on nodes; the virtual car shows the one in `[sim]`.

When you open an image in the virtual car without naming a vehicle, Patina takes the one
vehicle whose firmware node runs that image's controller. It leaves out vehicles with
`variant_of`, counts only the active project's vehicles when it has any, and takes none when
more than one is left.

A vehicle without `[sim]` cannot surround a CAN controller's software in the virtual car.
Its chassis and transmission can still be used by an engine controller whose `[sim]` names it
as its `vehicle` (see [Controllers: simulation](controller-sim.md)); the example build
`gm-2500-2004-lq4` is used that way.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `note` | string | no | A line describing the setup, shown by the virtual car. |
| `diagnostic_bus` | string | no (default: the bus of the controller's diagnostic CAN controller) | The bus the diagnostic connector is on. |
| `variant_of` | string | no | The id of the vehicle this one is a planned variant of. A variant is used only when chosen by its id, never by default. |
| `buses` | array of tables | no | The vehicle's buses. See [`[[sim.buses]]`](#simbuses). |
| `nodes` | array of tables | yes | The controllers on the buses. See [`[[sim.nodes]]`](#simnodes). |

### `[[sim.buses]]`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | The bus's name, used by the nodes. |
| `note` | string | no | What the bus is. |

When the list is given, every bus the firmware node is on must be in it. Only buses the
firmware node reaches are run.

### `[[sim.nodes]]`

One table per controller on the vehicle's buses. `kind` says which of three kinds it is;
each kind takes its own keys.

#### `kind = "firmware"`: the engine controller's own software

The image running on its emulated board. A vehicle has exactly one.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | The node's name, shown by the virtual car. |
| `kind` | string | yes | `"firmware"`. |
| `controller` | string | no (default: the vehicle's `ecm`) | The controller whose software runs here: an id or name. It must be the controller the image runs on. |
| `can` | table | yes | Which bus each of the controller's CAN controllers is on: keys are CAN controller numbers, values bus names, for example `{ 1 = "can" }`. No two on the same bus. |
| `note` | string | no | What the node is. |

#### `kind = "behavior"`: a transmission and its controller, modelled

Patina's own model of a transmission controller, with the transmission's gearbox, its
converter and the vehicle's chassis behind it. It is driven by the selector, the brake and
the road grade, and speaks the controller's protocol on its bus. It uses the transmission's
`[shift]` calibration and `[converter]` (see [Transmissions](transmissions.md)).

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | The node's name, shown by the virtual car. |
| `kind` | string | yes | `"behavior"`. |
| `transmission` | string | no (default: the vehicle's `transmission`) | The transmission: an id or name. |
| `controller` | string | no (default: the transmission's own `controller`) | Its controller: an id or name. Name one for another controller of the same gearbox, such as a reflashed one speaking another protocol. It must have a simulated behaviour this build includes and speak the engine controller's message set. |
| `bus` | string | yes | The bus it is on. |
| `gear_report` | string | no (default: see below) | How it reports gears to the engine controller: `"true"` for the true gear, or `"virtual:N"` for [virtual gears](../../concepts/virtual-gears.md) capped at gear N. |
| `obd` | inline table | no (default: it does not answer OBD-II) | Where it answers OBD-II requests. See below. |
| `note` | string | no | What the node is. |

The default `gear_report` is true gears when the engine controller's definition understands
every gear of the transmission (or says nothing of its gear coding). Otherwise it is virtual
gears capped at the size of the engine controller's ratio table, and always below the highest
gear it understands. The virtual car's `--gear-report` option replaces it for every
transmission node.

`obd` takes three keys:

| Key | Type | Required | Meaning |
|---|---|---|---|
| `request` | integer | yes | Its physical request identifier, 11-bit (0x7E0–0x7E7). It also hears the 0x7DF broadcast. |
| `response` | integer | yes | Its response identifier (0x7E8–0x7EF). |
| `name` | string | yes | The name it reports for mode 09 PID 0A, such as `"TCM-TransmisCtrl"`. |

It answers mode 01 PIDs 00 and 01, modes 03 and 07 (its faults as trouble codes), mode 0A
(no permanent codes) and mode 09 PIDs 00 and 0A. It refuses anything else asked of it
directly, and ignores anything else broadcast.

#### `kind = "replay"`: other modules' messages

Every message of a message set sent at its period, so the engine controller does not time
out modules that are not modelled (meter, ABS, body controller). Each message carries its
`data` bytes. A signal in it that the bus knows (the engine speed, and the road speed from a
behaviour transmission node) is sent at its value; any other signal at its "not available"
marker, or 0 without one.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | The node's name, shown by the virtual car. |
| `kind` | string | yes | `"replay"`. |
| `message_set` | string | yes | The id of the message set to replay. |
| `bus` | string | yes | The bus it is on. |
| `omit` | array of integers | no (default none) | Message identifiers to leave out. The node hears them instead: their signals, decoded, go to the vehicle. |
| `note` | string | no | What the node stands for. |

Messages with 29-bit identifiers are never replayed.

Plugging a node into its bus or out of it is done while the virtual car runs, not in the
definition: an unplugged node runs, sends to nobody and hears nothing.

## What is checked

When the definitions load (`patina defs`):

- Unknown keys are refused at the top level, in `[chassis]` and anywhere in `[sim]`, and a
  node's `kind` is one of `firmware`, `behavior`, `replay`.
- `engine` and `transmission` are ids of definitions that exist, and `ecm` is the id of a
  controller of kind `ecm` or `pcm` (a name is refused with the id it stands
  for).
- `mass_kg`, `tire_diameter_in` and `final_drive` are above 0.
- `evidence` is a known grade.

When the virtual car builds the vehicle, and when `patina defs` builds it the same way around
its controller's board, without running it:

- `variant_of`, if given, names a vehicle that exists.
- There is exactly one firmware node, its controller exists and is the controller the image
  runs on.
- The firmware node's `can` keys are numbers, no two of them on the same bus, and each bus is
  in `[[sim.buses]]` when that list is given.
- The diagnostic bus, given or by default, is a bus the firmware node is on.
- Every behaviour and replay node is on a bus the firmware node is on.
- A behaviour node's transmission and controller exist, the transmission has `[shift]`, the
  controller has a simulated behaviour this build includes and speaks the engine controller's
  message set, and `gear_report` is `"true"` or `"virtual:N"`.
- A replay node's message set exists and has at least one message left after `omit`.

An engine controller whose `[sim]` names this vehicle as its `vehicle` must be the vehicle's
`ecm`, with the vehicle's `engine`, and the vehicle's transmission needs `[solenoids]`.

## Related

- [Plan a drivetrain swap](../../howto/plan-swap.md): using vehicle definitions and variants
  to try a swap before anything is flashed.
- [Run the virtual car](../../howto/virtual-car.md)
- [Virtual gears](../../concepts/virtual-gears.md)
- [Engines](engines.md), [Transmissions](transmissions.md) and
  [Controllers: simulation](controller-sim.md): what the vehicle is built from.
- [The simulator and the virtual car](../../concepts/simulator.md)
- [Definition files](index.md): ids, unknown keys, evidence grades.
