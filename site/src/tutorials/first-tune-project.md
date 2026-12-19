# Your first tune project

**Status:** Works

In this tutorial you start a tune project from a demo image that ships with Patina, change a
table, save versions, compare them and build a new image. You need nothing but Patina: the
demo image belongs to an invented controller, so nothing here can touch a vehicle.

## Before you start

- Patina built and installed: [Build and run Patina](build-and-run.md).
- The desktop app open, started from the repository folder (`patina-gui`).

## 1. Read the demo image

1. Open **Flash › Read Vehicle…**.
2. In **Interface**, under *Another tool's files*, choose **Image file**.
3. Next to **Image**, click **Choose…** and open `projects/demo/images/demo-ecm.bin` in the
   repository folder.

   Patina reads the image at once and shows **Identified as: Demo controller (invented)**: it
   recognised the image's size and calibration ID from Patina's own definition of that
   controller.

4. **Project name** is filled in from the file name. Change it to `demo-tune`.
5. In **Vehicle**, type anything that describes the vehicle, such as `Demo bench`.
6. Next to **Save in**, click **Choose…** and pick a folder for your projects. The dialog
   shows the folder the project will be.
7. Click **Create project**.

The calibration tree on the left now lists the demo controller's seven tables, grouped by
category: **Spark**, **Spark / Knock**, **Transmission / Shift** and so on. At the bottom, **VERSIONS** shows one version:
**Stock**, the image exactly as it was read.

## 2. Change a table

1. In the tree, open **Spark advance, main**. The table opens as a grid: engine speed across,
   manifold pressure down, spark advance in degrees before top dead centre.
2. Click **3D** in the table's toolbar to see it as a surface beside the grid.
3. Drag across a block of cells in the bottom rows (high manifold pressure) at high engine
   speed.
4. In the toolbar, type `1` in **Step**, then click **−**. Each selected cell drops by one
   degree.

The changed cells get a corner mark, and **HISTORY** lists the change: who made it, which
table, how many cells. **Ctrl+Z** undoes it and **Ctrl+Y** redoes it.

> [!TIP]
> **Help › Keyboard shortcuts** lists every key the editor takes. You can copy cells to a
> spreadsheet and paste them back with **Ctrl+C** and **Ctrl+V**.

## 3. Save a version

1. Press **Ctrl+S**. The **Save version** window shows the changes since the last version
   and a description you can edit.
2. Type `Less spark at high load` and click **Save**.

**VERSIONS** now shows version 1 above **Stock**. Your project folder holds both. Every
version you save is kept; none is ever overwritten.

## 4. Compare with stock

1. Above the version list, open **Compare with: Latest save** and choose **Stock**. Every
   cell that differs from stock is marked, in every table.
2. In the table's toolbar, turn on **Compare**. Each cell now shows its change from stock
   instead of its value: red for higher, blue for lower.

To bring an older version back, open its **⋯** menu and choose **Restore into the draft**.
The restore is one change per table, and **Ctrl+Z** undoes it.

## 5. Build an image

1. Open **Flash › Write Vehicle…**.
2. In **Interface**, choose **Image file**. In **Version**, choose **Version 1**.
3. Click **Write file…** and save the image.

Patina builds the image from the stock image and version 1, checks it, and writes it:
`Wrote 4096 bytes to …`. The build checks that the new image holds exactly the values you
see and that nothing else changed. See [Safety and the law](../start/safety.md#what-patina-checks).

## The same from the command line

The `patina` command does steps 1 and 5 without the app, which is useful in scripts:

```sh
patina read image --file projects/demo/images/demo-ecm.bin --project ../demo-tune --vehicle "Demo bench"
```

```text
Read 4096 bytes: image file demo-ecm.bin.
  1. Demo controller (invented)  (chosen)
Started project demo-tune in ../demo-tune: 7 tables, stock saved as version 0.
```

```sh
patina write image --project ../demo-tune --file ../demo-out.bin
```

```text
Built version 0 (Stock): 0 bytes differ from stock, every check passed.
Wrote 4096 bytes to ../demo-out.bin.
```

Version 0 is stock, so this image is byte for byte the demo image you started from.

## What you learned

- A project keeps the original image untouched and every version you save. See
  [Tune projects](../concepts/tune-projects.md).
- Every change is recorded and can be undone, in the order it was made.
- An image is always built from a saved version and checked before it is written.

## Next

[Connect your AI client](connect-ai.md) and let it work on the same tables while you watch.
