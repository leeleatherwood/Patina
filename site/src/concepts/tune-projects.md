# Tune projects

Most tuning software treats a tune as a file: read the controller, edit, save, flash. Forget
to keep the original read and the vehicle's original calibration is gone, and there is no
history unless you kept copies by hand. Patina keeps every tune in a **project** that does
this for you.

## What a project is

A project is a folder, one per vehicle. It holds, for each controller in the vehicle (a
**slot**, such as `ecm`):

- **the stock image**: the image exactly as it was read, never rewritten;
- **the tables**: every standard table at the current version, as text files, one table row
  per line;
- **the definition** the image was read with, when it came from another tool, so the project
  does not depend on files elsewhere.

```text
demo-tune/
  patina.toml           the project: its name, the vehicle, and each slot's definition
  ecm/
    stock.bin           the original image, read-only
    stock.toml          its SHA-256, size, calibration ID, definition, and how and when it was read
    tables/             one file per standard table, at this version
    definition/         the definition, when it came with the read
  journal.jsonl         every change, who made it, why, and what it was expected to do
```

## Versions

**Save** records the current tables as a new **version**, with a description. **Stock**, the
image as read, is always version 0. A version is never changed after it is saved: each save
adds one.

- **Compare** the draft with any version, stock included. Every cell that differs is marked.
- **Restore** a version's tables into the draft, as one change per table that you can undo.
- **Variants**, such as a summer tune and an E85 tune, start from the latest version and keep
  their own versions from then on. **File › New variant…** starts one.

## Builds

**Build** makes an image from the stock image and a saved version's tables, fixes the
checksums and runs every check (see
[Safety and the law](../start/safety.md#what-patina-checks)). The same stock image and
version always give the same bytes, so built images are not stored: they can be made again at
any time. An image is always built from a saved version, never from unsaved changes.

## Flash history

When Patina writes a version to a controller, the project records it: the version, the
image's SHA-256, the controller and the time. The version list marks each version with the
controllers that hold it, so "what is in the vehicle right now" always has an answer. The
record is shared by every variant.

## Git, underneath

A project is a git repository, but you never see git: you see versions, variants and
compare. Patina includes its own git, so there is nothing to install. If you know git, the
history is there to inspect.

Patina never pushes a project anywhere. A stock image can hold the vehicle's VIN and
immobilizer data: copying or sharing a project is your decision.

## Related

- [Your first tune project](../tutorials/first-tune-project.md)
- [Standard tables and units](standard-tables.md)
