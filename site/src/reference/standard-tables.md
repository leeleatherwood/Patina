# Standard tables

Every calibration table Patina has a standard id for, grouped as the desktop app's
calibration tree groups them. This page is generated from the files in `defs/tables/`.

A standard table says what a table *is*, whatever controller holds it: what its values
measure and what its axes may measure. Patina stores every table in the canonical unit of its
quantity (shown in brackets) and converts only for display. Each controller keeps its own
axis breakpoints.

A table that no standard id describes yet gets an id scoped to its maker (`nissan.…`). It is
given a standard id once a second controller is found to have the same table.

{{#include generated/standard-tables.md}}
