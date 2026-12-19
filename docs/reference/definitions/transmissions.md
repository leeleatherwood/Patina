# Transmissions

A transmission definition describes one transmission: its gear ratios, its controller if it
has one of its own, and what the simulator needs to run it — a shift calibration for a
transmission whose controller is modelled, the shift solenoids for one that another
controller shifts, its torque converter and its shift elements. Transmission definitions
live in `defs/transmissions/`; the file name without `.toml` is the transmission's id
(`re5r05a`, `4l80e`, `zf-8hp70`). Every transmission there is is listed in
[Known hardware](../known-hardware.md#transmissions).

## Example

From `defs/transmissions/zf-8hp70.toml`, trimmed:

```toml
name = "ZF 8HP70 8-speed automatic (Gen 1)"
controller = "zf-8hp70-tcu-1034420267"
max_input_torque_nm = 700

[ratios]
forward = [4.714, 3.143, 2.106, 1.667, 1.285, 1.000, 0.839, 0.667]
reverse = 3.317
evidence = "W"
note = "…"

[elements]
names = ["A", "B", "C", "D", "E"]
brakes = ["A", "B"]
forward = [
  ["A", "B", "C"],
  ["A", "B", "E"],
  # …
  ["A", "D", "E"],
]
reverse = ["A", "B", "D"]
neutral = []
evidence = "W"

[shift]
shift_time_ms = 300
upshift_rpm = [1300, 5200]
downshift_margin = 0.75
torque_cut = 0.35
lockup_from_gear = 2
lockup_min_turbine_rpm = 1100
limp_gear = 6
evidence = "I"
note = "Invented for the simulator. Guided by [W] facts: …"

[converter]
k_factor = 130.0
stall_torque_ratio = 1.9
coupling_speed_ratio = 0.85
lockup_nm_per_rpm = 2.0
lockup_max_nm = 800.0
evidence = "I"
note = "invented: no source gives the 8HP70's converter"
```

A transmission with no controller of its own, shifted by the engine controller's outputs,
has `[solenoids]` instead of `controller` and `[shift]`. From `defs/transmissions/4l80e.toml`:

```toml
[solenoids]
names = ["A", "B"]
gears = [[1, 0], [0, 0], [0, 1], [1, 1]]
shift_time_ms = 350
evidence = "O"
note = "the table from the P59 image (0x216C); the shift time invented for the simulator [I]"
```

## Keys

A float may be written as an integer (`5600` for `5600.0`).

### Top level

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | The transmission's name, shown to people. |
| `controller` | string | no | The id of its own controller, a controller definition of kind `tcu`. Leave it out for a transmission another controller shifts. With it, `[shift]` is required. |
| `max_input_torque_nm` | float | no | Most input torque it is rated for, N·m. Recorded for people; no part of Patina uses it yet. |
| `note` | string | no | Free text about the transmission as a whole. |
| `[ratios]` | table | yes | Gear ratios. |
| `[shift]` | table | no | The behaviour simulator's shift calibration. |
| `[elements]` | table | no | The shift elements applied in each gear. |
| `[converter]` | table | no (default: the simulator's generic converter) | The torque converter and its lock-up clutch. |
| `[solenoids]` | table | no | The gear each combination of shift solenoid states selects. |

### `[ratios]`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `forward` | array of floats | yes | Forward ratios, 1st first: 1 to 15 of them, positive, falling from 1st to top gear. Their count is the number of forward gears. |
| `reverse` | float | no | The reverse ratio's magnitude, positive. When the simulator drives the transmission from a controller's solenoids and this is missing, reverse uses 1st's ratio. |
| `evidence` | string | yes | Evidence grade of the ratios. |
| `note` | string | no | Where the ratios come from. |

### `[shift]`

The shift calibration of the behaviour simulator: Patina's own model of a transmission and its
controller, used by `patina sim` and by a behaviour transmission node in the virtual car (see
[Vehicles](vehicles.md#simnodes)). It shifts up when the turbine speed passes a point set by
the pedal, shifts down with hysteresis, blends the ratio through each shift and asks for a
torque reduction through the middle half of each upshift. These values are invented unless
graded otherwise. A transmission whose shifting comes from a controller's own software (see
`[solenoids]`) does not use them.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `shift_time_ms` | integer | yes | How long a shift takes, ms; the ratio moves from one gear's to the next's over this time. |
| `upshift_rpm` | array of 2 floats | yes | Turbine speed at which it shifts up, `[at 0 % pedal, at 100 % pedal]`, rpm; in between by the pedal. |
| `downshift_margin` | float | yes | It shifts down when the turbine speed falls below this share of where the upshift into the current gear landed. At least 0, below 1. |
| `torque_cut` | float | yes | The torque reduction it asks for during an upshift at full pedal, 0–1; half of it at closed pedal. |
| `lockup_from_gear` | integer | yes | The lowest gear in which the converter locks up. 1 to the number of forward gears. |
| `lockup_min_turbine_rpm` | float | yes | The converter locks up only above this turbine speed, rpm. It never locks while shifting or in limp mode. |
| `limp_gear` | integer | yes | The gear it holds in limp mode (after losing the engine controller's messages). 1 to the number of forward gears. |
| `evidence` | string | yes | Evidence grade of the calibration. |
| `note` | string | no | Where it comes from. |

### `[elements]`

The shift elements (clutches and brakes) and which are applied in each gear. Patina checks
them when the definitions load; the simulator does not use them yet.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `names` | array of strings | yes | Every element, by name, at least one, each name once. |
| `brakes` | array of strings | no (default none) | The elements that are brakes (hold a member to the case). The rest are clutches. |
| `forward` | array of arrays of strings | yes | The elements applied in each forward gear, 1st first: one list per forward ratio, none empty. |
| `reverse` | array of strings | no (default none) | The elements applied in reverse. |
| `neutral` | array of strings | no (default none) | The elements applied in neutral. |
| `evidence` | string | yes | Evidence grade of the table. |
| `note` | string | no | Where it comes from. |

### `[converter]`

The torque converter and its lock-up clutch, as the simulator models them: in a behaviour
transmission node in the virtual car, and in the drivetrain behind an engine controller that
shifts the transmission itself. Without this table, the simulator uses its generic converter,
graded `[I]`: `k_factor` 140, `stall_torque_ratio` 2.0, `coupling_speed_ratio` 0.85,
`lockup_nm_per_rpm` 2.0, `lockup_max_nm` 700 (a stall speed of about 2200 rpm at 250 N·m).

| Key | Type | Required | Meaning |
|---|---|---|---|
| `k_factor` | float | yes | Capacity factor, rpm / √(N·m): a stalled converter absorbs 1 N·m at K rpm, 4 N·m at 2 × K. Above 0. |
| `stall_torque_ratio` | float | yes | Torque multiplication at stall. At least 1. |
| `coupling_speed_ratio` | float | yes | Turbine speed over engine speed from which it no longer multiplies torque. Above 0, below 1. |
| `lockup_nm_per_rpm` | float | yes | Torque the lock-up clutch carries per rpm of slip, N·m. Above 0. |
| `lockup_max_nm` | float | yes | The most torque the lock-up clutch carries, N·m. Above 0. |
| `evidence` | string | yes | Evidence grade of the figures. |
| `note` | string | no | Where they come from. |

### `[solenoids]`

For a transmission with no controller of its own, shifted by another controller (an engine
controller that also runs the transmission): which forward gear each combination of the shift
solenoids' states selects. The simulator reads the solenoids from that controller's outputs as
its board wires them, by these names (see [Controllers: simulation](controller-sim.md)), and
engages the gear they select. A combination no gear has leaves the last gear engaged.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `names` | array of strings | yes | The solenoids, by the names the controller's board wires them as. At least one. |
| `gears` | array of arrays of integers | yes | One row per forward gear, 1st first; each row a `1` (on) or `0` (off) per solenoid, in the order of `names`. No two gears may have the same row. |
| `shift_time_ms` | float | yes | How long the change from one gear to the next takes once the solenoids switch, ms. Above 0. |
| `evidence` | string | yes | Evidence grade of the table. |
| `note` | string | no | Where it comes from. |

## What is checked

When the definitions load (`patina defs`):

- Unknown keys are refused at the top level and in every table.
- `[ratios] forward` has 1 to 15 positive ratios, each smaller than the one before.
- `[ratios] reverse`, if given, is positive.
- A transmission with a `controller` has a `[shift]` table.
- `controller` is the id of a controller definition of kind `tcu` (a name is refused with
  the id it stands for).
- `[shift]`: `limp_gear` and `lockup_from_gear` are between 1 and the number of forward
  gears; `downshift_margin` is at least 0 and below 1; `torque_cut` is between 0 and 1.
- `[elements]`: the names are distinct and not empty; `forward` has one list per forward
  ratio, none empty; every element in `brakes`, `forward`, `reverse` and `neutral` is in
  `names`, and no list names one twice.
- `[converter]`: `k_factor`, `lockup_nm_per_rpm` and `lockup_max_nm` above 0;
  `stall_torque_ratio` at least 1; `coupling_speed_ratio` above 0 and below 1.
- `[solenoids]`: at least one name; one row per forward gear, each a `0` or `1` per name; no
  two gears with the same row; `shift_time_ms` above 0.
- Every `evidence` is a known grade.
- A vehicle's `transmission` names a transmission that exists.

When the simulator uses the transmission (not by `patina defs`):

- The behaviour simulator needs `[shift]`, and a controller: the transmission's own, or one the
  vehicle names. That controller needs a simulated behaviour this build of Patina includes,
  and must speak the same message set as the engine controller.
- An engine controller that shifts the transmission itself needs `[solenoids]`, and its board
  must wire every solenoid in `names`.

## Related

- [Vehicles](vehicles.md): which transmission a build has, and how it runs in the virtual car.
- [Virtual gears](../../concepts/virtual-gears.md): what a transmission controller reports to
  the engine controller when it has more gears than the engine controller understands.
- [Plan a drivetrain swap](../../howto/plan-swap.md)
- [Controllers](controllers.md): the transmission's controller.
- [Definition files](index.md): ids, unknown keys, evidence grades.
