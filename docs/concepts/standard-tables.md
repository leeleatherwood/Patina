# Standard tables and units

Patina stores every calibration table in one **standard form**: the same meaning and the same
unit, whatever controller holds it. Translating between that form and a controller's bytes is
the job of the controller's definition. Everything else in Patina, the desktop app, the AI's
tools and tune projects, only ever sees standard tables.

## A table's meaning: its standard id

A standard table says what a table *is*, independent of any controller:

- an **id**, such as `spark.base`, `fuel.injector.dead_time` or `trans.shift.up.1-2`;
- a **name** and a **category** for the calibration tree ("Spark", "Transmission / Shift");
- what its **values** measure, and what each **axis** may measure.

Two controllers' main spark tables are both `spark.base`, whatever each maker calls them. A
table no standard id describes yet gets one scoped to its maker (`nissan.…`), and is given a
standard id once a second controller turns out to have the same thing.

[Standard tables](../reference/standard-tables.md) lists every id Patina has.

## A value's unit: its quantity

Every value and axis measures a **quantity**, and each quantity has one **canonical unit**
that Patina stores:

| Quantity | Stored in |
|---|---|
| engine speed | rpm |
| manifold pressure | kPa, absolute |
| air mass | mg per cylinder |
| spark advance | ° before top dead centre |
| air-fuel ratio | lambda (λ) |
| temperature | °C |
| vehicle speed | km/h |
| time | ms |

When a controller or another tool's definition gives values in another unit (°F, psi, mph,
AFR), Patina converts them as it reads. Fuel targets are lambda, not AFR, because lambda does
not depend on the fuel.

## A controller's own grid

A standard table keeps the controller's own **breakpoints**, converted to canonical units.
Standardising means the same meaning and the same units, not the same grid: resampling every
table to one grid would lose information and break the exact round trip back to the image.

## What the controller can store

Each table knows its **resolution**, one step of the stored number in canonical units, and
the range its storage can hold. An edit is rounded to the nearest value the controller can
store, and a value outside the table's limits is refused. The value you see is the value
that gets written.

## From bytes and back

A controller's definition carries its **calibration map**: how to recognise its images, and
for each table its standard id, address, storage type and scaling. Patina **decodes** an image
into standard tables with it, and **encodes** edited tables back into a copy of the image,
fixing the checksums. Building an image always checks that the round trip is exact and that
nothing outside the tables moved. See [Safety and the law](../start/safety.md#what-patina-checks).

A maker whose layout needs code (compressed tables, its own checksum algorithms) supplies it
in its vendor crate. See [Definitions and vendor crates](definitions.md).

## Why it matters

- The desktop app and the AI work the same way on every controller.
- A tune is stored as meanings and units, not addresses, which is what will let a tune move
  to another controller later.

## Related

- [Tune projects](tune-projects.md)
- [Reference: Standard tables](../reference/standard-tables.md)
