# Read an image through TunerPro

**Status:** Works

Use this to start a tune project from an image that a TunerPro definition (an XDF file)
describes, such as a GM P01 or P59 engine controller's image with the community XDFs.

## Before you start

- The image file (`.bin`), read from the controller with the tool you use for TunerPro.
- A folder of XDF files. Patina tries every XDF in it and keeps the one that fits.

## Steps

1. Open **Flash › Read Vehicle…**.
2. In **Interface**, under *Another tool's files*, choose **TunerPro**.
3. Next to **Definitions folder**, click **Choose…** and pick the folder of XDF files.
4. Next to **TunerPro image**, click **Choose…** and open the image.

   Patina reads it and shows **Identified as** with the definition that fits, and notes on
   what it found: the calibration ID, how many tables, which checksums held, and anything it
   left out. When several XDFs fit, choose one from the list.

5. Fill in **Project name**, **Vehicle** and **Save in**, then click **Create project**.

Or from the command line:

```sh
patina read tunerpro --setting XDF_FOLDER --file IMAGE.bin --project PROJECT_FOLDER
```

```text
…
       calibration ID 12587603
       961 tables
       8 checksums held on the image
       9 items Patina cannot represent yet are left out (listed at the end of the definition)
       Every address and scaling is from the definition, graded W: not verified.
Started project lq4 in …: 365 tables, stock saved as version 0.
```

## Result

A tune project whose stock version is the image as read, and whose tables are the XDF's,
converted to [standard tables](../concepts/standard-tables.md) where Patina knows them (main
spark advance becomes `spark.base`, the main VE table `fuel.ve`, as the standard tables'
`[[table.import]]` say). The project keeps its own
converted copy of the XDF, so it does not depend on the folder afterwards.

## How Patina picks the XDF

An XDF does not say which images it fits, so Patina tests each one:

- the image's size must match;
- every checksum the XDF names must hold on the image, which only happens when its segments
  are where the XDF says;
- an XDF that names no checksum must name the image's calibration ID.

For GM P01 and P59 images, Patina's own definitions add what an XDF cannot say: the
operating-system number that identifies the image, so XDFs naming it are tried first, and the
operating-system checksum that TunerPro leaves to a plugin.

Every converted definition is then checked the way a project checks its stock image. An item
that does not survive the check is left out, with the reason written at the end of the
project's copy of the definition, never guessed.

## If it goes wrong

| What you see | What to do |
|---|---|
| None of TunerPro's definitions identify this image | No XDF in the folder fits. Check you have the XDF for this operating system or calibration |
| An XDF is password-protected | Patina cannot read password-protected XDFs. Use one that is not |
| Some tables missing | Read the end of the project's `definition/` files for what was left out and why |

## Related

- [Build and export an image](build-image.md): write a version back as a file TunerPro opens.
- [Evidence grades](../concepts/evidence-grades.md): why everything from an XDF is graded
  [W].
