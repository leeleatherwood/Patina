# Build and export an image

**Status:** Works

How to turn a saved version of a tune into an image file, checked, for the tool you flash
with. Patina can also write a version to a controller itself, but has done so only on
simulated controllers: see [Reflash a controller](reflash.md) and
[What works today](../start/what-works-today.md).

## Check a build first

In the **PROJECT** panel, open a version's **⋯** menu and choose **Build image…**. Patina
builds the image and shows:

- the image's size, and how many bytes differ from stock;
- the tables that changed, with how many cells each;
- the checks: round trip, values as shown, nothing else moved, checksums valid;
- the image's SHA-256.

Nothing is written. **Write…** in that window goes on to the next section with this version
chosen.

## Write the image to a file

1. Open **Flash › Write Vehicle…**.
2. In **Interface**, choose the tool you will flash with:
   - **Image file** for a plain image;
   - **RomRaider** or **TunerPro** for an image that tool opens with its definition. Fill in
     the same **Definitions folder** you read the image with.
3. In **Version**, choose the version. Only saved versions can be built: save your changes
   first.
4. If the project has more than one controller, choose it in **Controller**.
5. Click **Write file…** and choose where to save. Patina suggests a name from the project,
   version and controller, such as `demo-tune-v1-ecm.bin`.

Patina builds the version, runs every check, and writes the file only if all of them pass.

Choosing an interface under *On the vehicle* instead writes the version to the controller
over its bus: see [Reflash a controller](reflash.md).

From the command line:

```sh
patina write tunerpro --setting XDF_FOLDER --project PROJECT_FOLDER --file OUT.bin --version 1
```

```text
Built version 1 (…): … bytes differ from stock, every check passed.
Wrote 1048576 bytes to OUT.bin: open it in TunerPro with … .xdf, or flash it with the tool you use for TunerPro images.
```

Leave out `--version` for the latest save; `--version 0` builds stock, which gives back the
original image byte for byte. `--slot` picks the controller.

## The checks

A build is refused unless:

- decoding the stock image and writing it back changes nothing;
- decoding the new image gives exactly the values in the version;
- no byte outside the known tables, their axes and their checksums differs from stock;
- every checksum is valid.

The same stock image and version always build the same bytes.

## Related

- [Manage versions and variants](versions.md)
- [Safety and the law](../start/safety.md)
