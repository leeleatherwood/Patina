# Manage versions and variants

**Status:** Works

How to save versions of a tune, compare them, bring an old one back, and keep separate
variants such as a summer tune and an E85 tune. All of it happens in the **PROJECT** panel
at the bottom of the desktop app, with a tune project open.

## Save a version

1. Press **Ctrl+S**, or click **Save version…** in the **PROJECT** panel. It is enabled when
   there are unsaved changes; next to it, the panel counts the unsaved cells.
2. The **Save version** window lists the changes since the last version. Edit the
   description, then click **Save** or press **Enter**.

The new version appears at the top of **VERSIONS**, with its number, description and time.
**Stock** is always version 0. A saved version is never changed.

## Compare

Open **Compare with:** above the version list and choose **Stock**, any version, or **Latest
save** (the default). Every cell that differs from that version is marked in every table.

To see the differences themselves, turn on **Compare** in a table's toolbar: each cell then
shows its change, red for higher and blue for lower, and the 3D view follows.

A version's **⋯** menu has **Compare with the draft** as a shortcut.

## Restore an older version

In the version's **⋯** menu, choose **Restore into the draft**. Patina makes one change per
table that differs, so the restore shows in **HISTORY** and **Ctrl+Z** undoes it. Save a
version afterwards to keep the result.

Restoring stock this way puts the original values back in the draft. The original image
itself is always in the project and is never changed.

## Keep variants

A variant is a separate line of versions, starting from the latest version of the current
one.

1. Open **Variant:** at the top right of the **PROJECT** panel and choose **New variant…**,
   or use **File › New variant…**.
2. Type a name, such as `e85`, and click **Create**.

Saves now go to the new variant. To switch, choose another variant in **Variant:**. Save or
undo your changes first: switching brings that variant's tables into the draft.

## From your AI

Your AI does the same through the engine's tools, given the project's folder:
`list_versions` (versions, variants, what was flashed, the unsaved changes), `save_version`
(with your reason as its description), `restore_version`, `create_variant` and
`switch_variant`. A restore is one change per table, as above, and shows in **HISTORY**.

The **PROJECT** panel of a desktop app that already has the project open does not list a
version or variant the AI made until the project is opened again.

## From the command line

`patina write` builds any saved version: `--version 0` is stock, and the default is the
latest save. See [Build and export an image](build-image.md).

## Related

- [Tune projects](../concepts/tune-projects.md): what a project holds and why.
- [Edit tables](edit-tables.md)
