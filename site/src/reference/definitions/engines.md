# Engines

An engine definition describes one engine: its idle and redline speeds, its full-load torque
curve and, for an engine the simulator turns under a controller's own software, its mechanics
in a `[sim]` section. Engine definitions live in `defs/engines/`; the file name without
`.toml` is the engine's id (`vk56de`, `lq4`). Every engine there is is listed in
[Known hardware](../known-hardware.md#engines).

## Example

From `defs/engines/vk56de.toml`, trimmed:

```toml
name = "Nissan VK56DE 5.6 L V8"
note = "Port-injected VK56 (2004-2015 Titan / Armada / QX56 before 2011). The curve is for simulation only."

[speeds]
idle_rpm = 650
redline_rpm = 6000
evidence = "I"
note = "typical values; not read from the ECM"

[torque]
# (rpm, N*m) at full load. Peak about 522 N*m (385 lb-ft) [W]; the shape is invented.
curve = [
  [600, 330],
  [1000, 400],
  # …
  [6000, 380],
]
idle_nm = 25
overrun_nm = -40
evidence = "I"
note = "invented for the simulator around the published peak"

[sim]
# Cylinders in firing order [O: the ECM fires the injectors and coils in this order].
firing_order = [1, 8, 7, 3, 6, 5, 4, 2]
tdc = 245.0
# Mechanics: invented for the simulator [I], unless marked.
injector_gps = 4.6        # injector flow, g/s
injector_dead = [[8.0, 1.0], [16.0, 0.29]]
displacement_l = 5.6      # litres
inertia = 0.25            # rotating inertia, kg·m²
friction = [39.0, 0.0146]  # friction torque, N·m: a + b·rpm
pumping = true
manifold_l = 8.0
starter = [150.0, 220.0]
starter_a = 200.0
ivc_btdc = 130.0
# …

# The crank wheel: 36 positions, teeth missing at 17 and 35 ("36-1-1") [O]. Tooth width
# assumed [I].
[[sim.wheels]]
name = "crank"
positions = 36
missing = [17, 35]
width = 5.0
ratio = 1.0

[[sim.wheels]]
name = "cam"
positions = 0
at = [0.0, 100.0, 180.0, 200.0, 270.0]
width = 10.0
widths = [90.0, 10.0, 10.0, 10.0, 10.0]
ratio = 0.5
# …

[sim.throttle_body]
rest = 0.062
gain = 1.2        # opening per unit of net duty above rest [I]
close_gain = 1.0  # and below it, against the default spring [I]
tau_ms = 25.0     # 1 / its natural frequency, ms (about 6 Hz) [I]
damping = 0.7     # its damping ratio [I]
```

## Keys

A float may be written as an integer (`650` for `650.0`).

### Top level

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | The engine's name, shown to people. |
| `note` | string | no | Free text about the engine as a whole. |
| `[speeds]` | table | yes | Idle and redline speeds. |
| `[torque]` | table | yes | The full-load torque curve and the closed-throttle torques. |
| `[sim]` | table | no | The engine as the simulator turns it under a controller's own software. Without it, no controller wired to this engine can run in the simulator. |

### `[speeds]`

The behaviour simulator (`patina sim`) starts the engine at `idle_rpm`, and produces no
torque at or above `redline_rpm`.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `idle_rpm` | float | yes | Idle speed, rpm. |
| `redline_rpm` | float | yes | Redline, rpm. Must be above `idle_rpm`. |
| `evidence` | string | yes | Evidence grade of the speeds. |
| `note` | string | no | Where the speeds come from. |

### `[torque]`

The behaviour simulator's engine. With the pedal down, it produces the full-load torque at its
speed times the pedal's share. With the pedal released, it produces `idle_nm` below idle
speed plus 300 rpm, and `overrun_nm` above.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `curve` | array of `[rpm, N·m]` pairs | yes | Full-load torque by engine speed, at least two points with rpm rising. Patina interpolates between points and holds the end values beyond them. |
| `idle_nm` | float | yes | Torque at closed throttle near idle, N·m. |
| `overrun_nm` | float | yes | Torque at closed throttle above idle (engine braking), N·m; negative. |
| `evidence` | string | yes | Evidence grade of the curve. |
| `note` | string | no | Where the curve comes from. |

### `[sim]`

The simulator reads this section when it boots a controller's image on its board with the
engine the controller's `[sim]` names. Here the engine is a digital engine: toothed wheels
whose edges reach the controller's timer inputs, cylinders that burn what the controller's
injectors and coils give them, an intake manifold, a throttle, sensors. Patina's definition
loader passes the section through untouched; the simulator reads it when it builds the
engine.

The engine's `[sim]` holds what belongs to the engine. The controller's wiring to it (which
input each wheel drives, which outputs fire the injectors and coils, the sensors and their
channels, the drives of the throttle motor, cam phasers and EVAP valves) is the controller's
`[sim.wiring]`, described in [Controllers: simulation](controller-sim.md). The simulator merges
the two into one engine:

- A wheel the wiring does not name is left out.
- The wiring's `throttle_motor`, `phasers` and `evap` are joined with the engine's
  `[sim.throttle_body]`, `[sim.cam_phaser]` and `[sim.evap]`.
- Any other key in the wiring (`injectors`, `spark`, `coil_active_low`, `sensors`) is
  taken as written; the wiring wins over the engine for a key both give.

**How grades are recorded here.** The `[sim]` tables take no `evidence` or `note` key: an
unknown key is refused. Each value's grade is a TOML comment beside it instead, as in the
example. Most of the mechanics are invented for the simulator and graded `[I]`; the comment
says so, and what the value was fitted to (for example, "fitted so the controller's own fuel
burns near lambda 1.0 at warm idle"). A value read from the controller's firmware or
calibration is graded `[O]` or `[D]` with the address it came from. A later change is a
dated `Correction` comment beside the value, not a silent edit.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `firing_order` | array of integers | no (default none) | Cylinders in firing order, numbered from 1. They fire evenly, 720° / n apart. A board that decodes the crank itself (the MC68336 family's) refuses an engine without one. |
| `tdc` | float | no (default 0) | Crank angle, in degrees of the wheels' frame, at which the first cylinder of `firing_order` is at compression top dead centre. |
| `displacement_l` | float | no (default 5.6) | Displacement, litres. |
| `volumetric_efficiency` | float | no (default 0.9) | The share of its swept volume a cylinder fills at the manifold's pressure. The throttle's flow is scaled against 0.9 whatever this is, so a plate opening passes the same air. |
| `volumetric_map` | table | no | Volumetric efficiency by speed and manifold pressure, in place of `volumetric_efficiency`. See [`[sim.volumetric_map]`](#simvolumetric_map). |
| `inertia` | float | no (default 0.25) | Rotating inertia, kg·m². |
| `friction` | array of 2 floats | no (default `[20.0, 0.012]`) | Friction torque `[a, b]`: a + b × rpm, N·m. |
| `pumping` | boolean | no (default false) | `true`: the pistons also lose the manifold's depression over the swept volume. `false`: `friction` stands for every loss. |
| `manifold_l` | float | no (default 0) | Volume behind the throttle, litres. It fills and empties through the plate, so the cylinders' air lags the plate and the air flow meter reads the filling. 0: the cylinders' air follows the plate at once. |
| `ivc_btdc` | float | no (default 0) | Where the intake valve closes, degrees before compression top dead centre: a cylinder's air is what the manifold holds then. 0: the air at the spark. |
| `idle_bypass` | float | no (default 0) | Air past the closed plate, as a plate opening 0–1, for a controller whose own idle air control is not modelled. |
| `injector_gps` | float | no (default 4.0) | Injector flow, g/s (with a `rail`: at its `rated_mpa`). |
| `injector_dead_ms` | float | no (default 0.6) | Time an injector takes to open, ms, at any supply voltage. Not used when `injector_dead` is given. |
| `injector_dead` | array of `[V, ms]` pairs | no | Time an injector takes to open by supply voltage, rows rising in volts: a lower supply opens it slower. |
| `starter` | array of 2 floats | no (default `[150.0, 220.0]`) | Starter torque, N·m, and the speed it can turn the engine to, rpm. |
| `starter_a` | float | no (default 0) | The starter's current, A. While it cranks, it pulls the supply voltage down through the battery's resistance. 0: not modelled. |
| `mbt_advance` | float | no (default 28) | Spark advance for best torque, degrees before top dead centre. |
| `mbt_by_air` | array of `[mg, °]` pairs | no | Best-torque advance by the cylinder's air charge, rows rising in mg, in place of `mbt_advance`. |
| `fuel_vapor` | array of `[°C, cranking, running]` rows | no (default: all the fuel burns) | The share of the fuel reaching a cylinder that vaporizes and burns, by port temperature, while cranking and while running. Between the starter's speed and 1.5 times it, the share moves from the cranking column to the running one. Rows rising in °C. |
| `fuel_film` | array of `[°C, X, τ s]` rows | no (default: no film) | The intake port's wall film by port temperature: a share X of each injection wets the wall and evaporates into the cylinder with time constant τ. Rows rising in °C. |
| `fuel_film_map` | array of `[ratio, X factor, τ factor]` rows | no (default: no effect of load) | Factors on `fuel_film`'s X and τ by manifold pressure over outside air pressure, rows rising. |
| `wheels` | array of tables | no | The toothed wheels. See [`[[sim.wheels]]`](#simwheels). |
| `throttle_body` | table | no | The electronic throttle's mechanics. See [`[sim.throttle_body]`](#simthrottle_body). |
| `cam_phaser` | table | no | The cam phasers' mechanics. See [`[sim.cam_phaser]`](#simcam_phaser). |
| `valve_lift` | table | no | Variable intake valve lift (Nissan's VVEL). See [`[sim.valve_lift]`](#simvalve_lift). |
| `catalysts` | array of tables | no | The catalytic converters. See [`[[sim.catalysts]]`](#simcatalysts). |
| `evap` | table | no | The evaporative emission system. See [`[sim.evap]`](#simevap). |
| `rail` | table | no | A direct-injection fuel rail. See [`[sim.rail]`](#simrail). |

The ports' temperature, used by `fuel_vapor` and `fuel_film`, is the coolant's followed with
a 20 s lag.

### `[[sim.wheels]]`

One table per toothed wheel: the crank wheel, the cam wheels, valve timing sensors' wheels.
Each tooth is a pulse whose rising edge is at its position.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | The wheel's name. The controller's wiring connects wheels to its inputs by this name. |
| `positions` | integer | yes | Equally spaced tooth positions per turn. Write `0` when `at` places the teeth. |
| `missing` | array of integers | no (default none) | Positions, from 0, that have no tooth. |
| `at` | array of floats | no (default none) | Teeth at these angles instead, in degrees of this wheel's turn. |
| `width` | float | yes | Width of each tooth's pulse, degrees of this wheel's turn. |
| `widths` | array of floats | no (default: all `width`) | Each tooth's own width, in the order of the teeth. |
| `ratio` | float | yes | Wheel turns per crank turn: `1.0` for a crank wheel, `0.5` for a cam wheel. |
| `offset` | float | no (default 0) | Angle of the wheel's position 0 at crank angle 0, degrees of the wheel. |

### `[sim.rail]`

A direct-injection engine's fuel rail. Its injectors spray into the cylinders at the rail's
pressure, so their flow is `injector_gps` at `rated_mpa` and goes with the square root of the
pressure. The pressure is the fuel in the rail against its stiffness: each injection takes fuel
out, each stroke of the high-pressure pump puts some in, and a cm³ moves it by
`bulk_mpa / volume_cc`. It never falls below the feed pump's pressure nor rises above the relief
valve's. A sensor reads it as `rail_mpa`. Without this table the injectors flow `injector_gps`
always (port injection at a constant pressure). `vk56vd` has one.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `rated_mpa` | float | yes | The pressure at which the injectors flow `injector_gps`, MPa. |
| `feed_mpa` | float | yes | The feed pump's pressure, MPa: the rail's with the engine stopped. |
| `relief_mpa` | float | yes | Where the relief valve opens, MPa. |
| `volume_cc` | float | yes | The fuel under pressure, cm³ (rails, lines and the pump's outlet). |
| `bulk_mpa` | float | yes | The fuel's bulk modulus, MPa. |
| `pump` | inline table | yes | The high-pressure pump (below). |

The pump is cam-driven with a spill valve, as gasoline direct-injection pumps are. Its plunger
rides `lobes` lobes on a cam turning at half the crank's speed, rising over the first half of
each lobe (a cosine lift). Left alone, the valve closes as the plunger starts up and the whole
stroke goes to the rail. The controller's solenoid, energized, holds the valve open: the rising
plunger pushes fuel back to the feed, and only the travel left after the solenoid lets go
reaches the rail. Held through the whole rise, a stroke delivers nothing. Once closed, the
valve stays closed to the top of the stroke. What a stroke delivers is first squeezed, with the
chamber's own fuel, from the feed's pressure to the rail's. The solenoid is the controller's
output its wiring names (`rail` in the controller's [`[sim.wiring]`](controller-sim.md#simwiring)):
without one, every stroke delivers in full. `pump_share` (a `sim_probe` engine quantity) is the
share of its stroke the last one delivered.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `lobes` | integer | yes | Lobes on the pump's cam: strokes in a 720° cycle. |
| `bdc` | float | yes | The crank angle (the wheels' frame) at which a plunger is at the bottom and starts to rise; the others follow every 720° / `lobes`. |
| `stroke_mm3` | float | yes | A whole stroke's fuel, mm³. |
| `dead_cc` | float | yes | The pump chamber's volume with the plunger at the top, cm³. |

### `[sim.volumetric_map]`

Volumetric efficiency by engine speed and manifold pressure, interpolated between the points
and held beyond the ends. An engine breathes worse at idle than at full load. `lq4` has one,
taken from its controller's own calibration.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `rpm` | array of floats | yes | Engine speeds, rpm, rising: the columns. |
| `manifold` | array of floats | yes | Manifold pressures over outside air pressure, rising: the rows. |
| `ve` | array of arrays of floats | yes | One row per `manifold` point, one value per `rpm` point. |

### `[sim.throttle_body]`

An electronic throttle's plate and springs. Springs hold the plate at its rest ("limp home")
opening; the motor pushes it open or closed in proportion to the net duty of its two drive
outputs. The outputs are the wiring's `throttle_motor`; the simulator uses this table only
when the wiring has one.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `rest` | float | yes | Opening with the motor off, 0–1. |
| `gain` | float | yes | Opening per unit of net duty above `rest`, against the return spring. |
| `close_gain` | float | no (default 0) | Opening per unit of net duty below `rest`, against the default spring. |
| `tau_ms` | float | yes | How fast the plate settles, ms. With `damping`, 1 / its natural frequency. |
| `damping` | float | no (default 0) | The plate's damping ratio: it then has inertia, so a drive that changes from one control period to the next barely moves it. 0: a first-order lag of `tau_ms`. |

### `[sim.cam_phaser]`

The mechanics of the cam phasers (variable valve timing): oil through a solenoid's spool valve
turns a cam wheel against the crank. One table serves every phaser. Which wheels have one,
and the solenoids' outputs, are the wiring's `phasers`; the simulator uses this table only
when the wiring has them.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `max_deg` | float | yes | Most advance, crank degrees. |
| `hold_duty` | float | yes | The solenoid duty, 0–1, that holds the cam where it is. Above it the cam advances, below it the cam retards. |
| `rate` | float | yes | Crank degrees a second per unit of duty away from `hold_duty`. |
| `min_rpm` | float | no (default 0) | Below this engine speed the oil pressure cannot hold the cam, and it returns to rest, rpm. |
| `direction` | float | yes | How far the wheel's teeth move, in its own degrees, per crank degree of advance: ±0.5 for a cam, the sign by where the controller measures. |

### `[sim.valve_lift]`

Variable intake valve lift: a control shaft that a motor turns sets how far the intake valves
open, and with it how much air the cylinders take. The lift asked for reaches the engine from
the vehicle bus: the canonical signal `intake_lift_target`, which a module's message set
decodes from what the controller sends it (the QX56's VVEL module hears `0x22B`). The lift
reached goes back as `intake_lift`, which the module's replies carry. Without a command the
shaft stays where it is: full lift at start-up.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `rate` | float | yes | How fast the shaft moves, full lift a second. |
| `breathing` | array of `[lift, factor]` | no (default none) | The volumetric efficiency's factor by lift, 0–1 of full lift, ascending and interpolated: full lift is 1.0. Empty: lift does not change the air. |

### `[[sim.catalysts]]`

One table per catalytic converter, modelled as an oxygen store. Lean exhaust fills it and rich
exhaust empties it. While it can do either, the gas after it stays near stoichiometric. Once
it is full, lean exhaust passes; once it is empty, rich exhaust passes. It starts half full. A
sensor wired with the quantity `lambda_post` reads the gas after the catalyst that has its
cylinders.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `cylinders` | array of integers | yes | The cylinders whose exhaust goes through it. |
| `osc_mg` | float | yes | Oxygen it can store, mg. |
| `buffered` | array of 2 floats | yes | The lambda after it while it is buffering, `[empty, full]`; in between by how full it is. |

### `[sim.evap]`

The evaporative emission system: the fuel tank's vapour space, the carbon canister and their
lines, as one volume of gas. A purge valve opens it to the intake manifold, a vent valve to
the outside air, and a leak, if any, to the outside air. The fuel's vapour raises its pressure
while it is sealed. Its absolute pressure is the sensor quantity `evap_kpa`.

The valves' drives are the wiring's `evap`. Without them the purge valve stays shut and the
vent stays open.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `volume_l` | float | yes | The vapour space, litres. |
| `purge_mm2` | float | yes | Flow area of the purge path with the valve fully open, mm². |
| `vent_mm2` | float | yes | Flow area of the vent valve open, mm². |
| `leak_mm2` | float | no (default 0) | Flow area of a leak, mm². About 0.8 mm² is a 1 mm hole. The virtual car's controls can change it while it runs. |
| `valve_ms` | float | no (default 20) | How fast each valve follows its drive, ms. |
| `vapour` | array of `[°C, kPa/min]` pairs | no (default: none) | The pressure the fuel's vapour adds to the sealed space by fuel temperature, rows rising. |
| `vapour_max_kpa` | float | no (default 5) | The most the vapour raises the space above outside air pressure, kPa. |
| `vent_closes` | boolean | no (default true) | `true`: the vent is open when undriven and closes when driven. `false`: the reverse. |

## What is checked

When the definitions load (`patina defs`):

- Unknown keys at the top level and in `[speeds]` and `[torque]` are refused.
- `[torque] curve` has at least two points with rpm rising.
- `redline_rpm` is above `idle_rpm`.
- `evidence` in `[speeds]` and `[torque]` is a known grade.
- A vehicle's `engine` names an engine that exists.

When the simulator builds the engine for a controller (not by `patina defs`):

- Unknown keys anywhere in `[sim]` and its tables are refused. This includes `evidence` and
  `note`.
- The engine named by the controller exists and has a `[sim]` section.
- Every wheel has a `name`, and every wheel the wiring names exists.
- The wiring's `throttle_motor`, `phasers` and `evap` each need the engine's
  `[sim.throttle_body]`, `[sim.cam_phaser]` and `[sim.evap]`. Each phaser's wheel must be
  wired.
- A sensor reading `rail_mpa` or `pump_share`, and a wiring's `rail`, need the engine's
  `[sim.rail]`.
- `[sim.volumetric_map]`: `rpm` and `manifold` rise, and `ve` has one row per `manifold`
  point, each with one value per `rpm` point.
- On an SH7058 board, every wheel's input is one of the chip's timer inputs.
- On a board that decodes the crank itself (MC68336 family): the wheel wired to its `crank`
  input has evenly spaced teeth (no `missing`, no `at`) and `ratio = 1.0`; a board that reads
  a cam needs a wheel with a tooth wired to its `cam` input; `firing_order` is given.

`cargo test` loads the simulator's setup of every controller that has a `[sim]` section,
engine included, so a broken engine `[sim]` fails the tests.

## Related

- [Controllers: simulation](controller-sim.md): the board and the wiring that connect a
  controller to this engine.
- [Vehicles](vehicles.md) and [Transmissions](transmissions.md): what is behind the engine.
- [The simulator and the virtual car](../../concepts/simulator.md)
- [Run the virtual car](../../howto/virtual-car.md)
- [Definition files](index.md): ids, unknown keys, evidence grades.
