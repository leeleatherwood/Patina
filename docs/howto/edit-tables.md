# Edit tables

**Status:** Works

How to change calibration tables in the desktop app. Every change goes into the draft, is
listed in **HISTORY** and can be undone. Nothing reaches a controller until you build and
write a version.

## Open a table

Pick it in the calibration tree on the left. Tables are grouped by category; type in the
search box to find one by name or id. Tables with changes are marked.

Each table opens in a tab: a grid with the axis breakpoints along the top and left, and the
toolbar above it. **View › Properties** shows the table's unit, axes, limits and the
selection; **View › History** shows every change.

## Arrange your work in pages

A page is a set of tabs for one job: the idle tables on one, boost on another, the scan tool
and a log beside the tables they concern. The strip above the tabs lists the pages; click one
to show it, **+ New page** to start one, and right-click a page to rename or delete it.

A page keeps its tabs while another is shown, so the scan tool on one page keeps streaming.
The pages, with the tabs on each and how they are arranged, are kept in the project's
`.patina/` folder and come back the next time you open it.

## Select cells

| To select | Do |
|---|---|
| a block | drag across it, or click one corner and Shift+click the other |
| more or fewer cells | Shift+arrow keys |
| a whole row or column | click its axis header |
| the whole table | **Ctrl+A** |

The selection is also what an AI reads when you ask it about "what I selected".

## Change the selected cells

| Operation | Toolbar | Key |
|---|---|---|
| Set every cell to a value | type it in the **value** box, then **Set** | type the number, **Enter** |
| Add or subtract a step | type it in **Step**, then **+** or **−** | **+**, **−** |
| Scale by a percentage | type it in **%**, then **+%** or **−%** | |
| Straight line across each row (at least 3 columns) | **Interpolate ↔** | **H** |
| Straight line down each column (at least 3 rows) | **Interpolate ↕** | **V** |
| Average each cell with its neighbours | **Smooth** | **S** |

A value outside the table's limits is refused, never clamped. Every value is rounded to what
the controller can store, so what you see is what will be written.

**Ctrl+C** and **Ctrl+V** copy and paste cells as tab-separated text, so you can work on a
table in a spreadsheet and paste it back.

## See a table

- **Colour** shades cells by value.
- **3D** (a 2-D table) or **Graph** (a 1-D table) shows it beside the grid. Drag to turn,
  scroll to zoom, double-click to reset. Clicking a point selects its cell.
- **Compare** shows each cell's change from the version you compare with, instead of its
  value: red for higher, blue for lower. See
  [Manage versions and variants](versions.md#compare).

The grid grows to fill the room it has, up to half as large again, so a small table is easy
to read; a large one scrolls.

Hover over a cell to see its breakpoints, value, original value, and who changed it last.

## See where the engine is

> **Simulator only.** Tried against the scan tool's virtual vehicle, not a real one.

While the [scan tool](scan-vehicle.md) is streaming, or a log is open (see
[Play back a log](scan-vehicle.md#play-back-a-log)), a table whose axes say what they measure
(engine speed, manifold pressure, battery voltage, and the like) shows the operating point:

- a crosshair through the grid and a ring at the point, with the nearest axis headers
  highlighted;
- the same point on the 3D view or graph;
- above the grid, the live values of the axes and **Table output**: the table's value there,
  interpolated between the cells around it.

Air mass per cylinder, which GM's spark and fuel tables are indexed by, is not an OBD-II PID:
Patina works it out from the air flow and engine speed, for the project's engine (its
vehicle's, or that of the controller definition its stock image fits).

The scan tool or the log can be in another tab or on another page; the table keeps
following. A streaming vehicle comes before a log, and a log playing before one paused. A
table shows nothing when
the vehicle does not report one of its axes (a controller without a MAP sensor, say, for a
table over manifold pressure).

## Undo

- **Ctrl+Z** and **Ctrl+Y** (or **Edit › Undo** and **Redo**) undo and redo your own changes.
- Every change in **HISTORY**, yours or an AI's, has its own **Undo**. It is refused if those
  cells have been changed since, so nothing is overwritten silently.

**Help › Keyboard shortcuts** lists the keys for tables; [Desktop app shortcuts](../reference/shortcuts.md) lists them all.

## Related

- [Manage versions and variants](versions.md)
- [Connect your AI client](../tutorials/connect-ai.md): let an AI make edits you can watch.
