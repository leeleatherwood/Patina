# Standard table files

A standard table file defines a group of standard tables: what each calibration table
*means*, whatever controller holds it. The files live in `defs/tables/`, one per group
(`spark.toml`, `fuel.toml`, `transmission.toml`). Unlike other definition files, the file
name only groups the tables: each table carries its own `id`. Every id there is, with its
quantities, is listed in [Standard tables](../standard-tables.md). Why tables are stored this
way is explained in [Standard tables and units](../../concepts/standard-tables.md).

A standard table says nothing about where a table sits in an image. A controller's
`[[calibration.table]]` entries do that, each naming a standard table by its id (see
[Controllers](controllers.md)).

## Example

From `defs/tables/spark.toml`:

```toml
# Standard spark tables. Values in degrees; load axes may be manifold pressure, air mass per
# cylinder, or the controller's own calculated load …

[[table]]
id = "spark.base"
name = "Base spark advance"
category = "Spark"
values = ["spark_advance"]
x = ["engine_speed"]
y = ["manifold_pressure", "air_mass", "engine_load", "throttle_angle"]

[[table]]
id = "spark.coolant_correction"
name = "Spark correction by coolant temperature"
category = "Spark / Corrections"
values = ["spark_advance"]
x = ["temperature"]
note = "Added to the base advance; negative values retard."
```

`spark.base` is two-dimensional: its columns are engine speed and its rows one of four load
quantities, whichever the controller uses. `spark.coolant_correction` has no `y`, so it is
one-dimensional.

## Keys

### Top level

| Key | Type | Required | Meaning |
|---|---|---|---|
| `table` | array of tables | yes | The standard tables, one `[[table]]` each. |

Nothing else is allowed at the top level. Standard tables carry no `evidence`: they define
meanings, not facts about hardware. The evidence for where a table is in an image is in the
controller's `[[calibration.table]]`. Only a `[[table.import]]` has a grade: it is a fact
about another tool's definitions.

### `[[table]]`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `id` | string | yes | The table's standard id: lowercase words joined by dots, each word made of letters `a`–`z`, digits, `_` and `-` (`spark.base`, `trans.shift.up.1-2`). Start it with the maker's name (`nissan.…`) for a table no other controller is known to have yet. |
| `name` | string | yes | The name shown to people, unless a controller gives its own. |
| `category` | string | yes | Where the table sits in the desktop app's calibration tree and on the [Standard tables](../standard-tables.md) page. Tables with the same category are grouped together; by convention a sub-group follows ` / ` (`Spark / Knock`). |
| `values` | array of strings | yes | The quantities the table's values may measure, at least one. The first is the default for a controller that does not say which it uses. |
| `x` | array of strings | yes | The quantities the columns may measure, at least one. |
| `y` | array of strings | no | The quantities the rows may measure, at least one. Leave it out for a one-dimensional table. |
| `note` | string | no | What the table does, in a sentence. The desktop app and the MCP table tools show it with the table. |
| `import` | array of tables | no | Tables of other tools' definitions known to be this one, one `[[table.import]]` each. |

### `[[table.import]]`

When Patina reads an image through [RomRaider](../../howto/read-romraider.md) or
[TunerPro](../../howto/read-tunerpro.md) definitions, a table they name here becomes this
standard table instead of a table scoped to its maker. The first one found in an image is
used; a later one stays the maker's table.

```toml
[[table.import]]
tool = "tunerpro"
name = "main ve table"
values = "ve_mass"
x = "engine_speed"
y = "manifold_pressure"
evidence = "W"
note = "GM P01 / P59 XDFs: the main VE table, by its description."
```

| Key | Type | Required | Meaning |
|---|---|---|---|
| `tool` | string | yes | `romraider` or `tunerpro`. |
| `name` | string | yes | RomRaider: the table's name, exactly. TunerPro: words the table's title contains, in any case. |
| `values` | string | yes | What its values measure there: one of the table's `values`. |
| `x` | string | yes | What its columns measure: one of the table's `x`. The other tool's axes may be either way round. |
| `y` | string | for a table with rows | What its rows measure: one of the table's `y`. |
| `evidence` | string | yes | M, O, I, D or W. |
| `note` | string | no | Why the other tool's table is this one. |

### Quantities

Every value and axis measures a quantity, named in `values`, `x` and `y` by these names.
Patina stores each quantity in one canonical unit (rpm, kPa, °C, lambda …). A controller's
`[[calibration.table]]` may give its numbers in another unit of the quantity; the unit ids are
listed under [Units](controllers.md#units) on the controllers page.

| Quantity | What it measures |
|---|---|
| `engine_speed` | engine crankshaft speed |
| `shaft_speed` | a transmission shaft's speed (output, turbine) |
| `vehicle_speed` | road speed |
| `manifold_pressure` | intake manifold pressure, absolute |
| `air_mass` | air mass per cylinder per intake stroke |
| `engine_load` | engine load as the controller calculates it; prefer manifold pressure or air mass where the controller uses those |
| `throttle_angle` | throttle plate opening |
| `pedal_position` | accelerator pedal position |
| `spark_advance` | spark advance before top dead centre |
| `spark_retard` | spark retard, positive values retard |
| `lambda` | air-fuel equivalence ratio |
| `air_flow` | mass air flow into the engine |
| `ve_mass` | volumetric efficiency as air mass × temperature per pressure, as GM stores it; does not convert to a percentage without the engine's displacement |
| `fuel_mass` | fuel mass per injection |
| `time` | a duration |
| `voltage` | electrical potential (battery voltage) |
| `temperature` | a temperature (coolant, intake air, fluid) |
| `torque` | torque |
| `pressure` | a pressure other than manifold pressure (line pressure, fuel pressure), gauge |
| `percent` | a percentage of something the table names |
| `ratio` | a dimensionless ratio or factor |
| `count` | a count (cycles, events) or a selector value |
| `angle` | a mechanical angle: cam phase, throttle plate in degrees; not spark timing |
| `number` | a value in a unit Patina does not model; the table's name or note says which |

## How a controller uses a standard table

A controller's `[[calibration.table]]` entry names a standard table in its `table` key, and
must fit it:

- its `quantity`, if given, is one of the table's `values` (left out, it is the first);
- its `x` axis's `quantity` is one of the table's `x` quantities;
- it has a `y` axis exactly when the standard table has `y`, and that axis's `quantity` is
  one of the table's `y` quantities;
- no standard table is mapped twice in one controller.

A definition converted from another tool's files (a RomRaider or TunerPro read) may bring
standard tables of its own, for tables `defs/tables/` does not have. The tune project keeps
them with that definition; they are never added to `defs/`.

## What is checked

When the file loads (`patina defs`):

- Unknown keys are errors, at the top level and in every `[[table]]`.
- Every `id` is lowercase dotted words, as the `id` key above describes.
- `values` and `x`, and `y` when given, list at least one quantity, and every name is one of
  the [quantities](#quantities).
- No id is defined twice, in the same file, in two files, or in `defs/` and a project's `defs/`.

Standard tables load before controllers. A controller whose `[[calibration.table]]` names
an id no table file defines is refused: `calibration table spark.base: no standard table with
that id in defs/tables`.

## Related

- [Standard tables](../standard-tables.md): every standard id.
- [Standard tables and units](../../concepts/standard-tables.md): why tables are stored by
  meaning and unit.
- [Controllers](controllers.md): the calibration map that places standard tables in an image.
- [Definition files](index.md): ids, a project's `defs/` and `patina defs`.
