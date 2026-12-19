# Read an image through RomRaider

**Status:** Works, tried on test images only

Use this to start a tune project from an image that RomRaider's definitions describe, such as
a Nissan engine controller's image with the NissanDefinitions project.

## Before you start

- The image file (`.bin` or `.rom`), read from the controller.
- RomRaider's definitions: a folder of its XML files. Patina searches it for the one that
  identifies the image.

## Steps

1. Open **Flash › Read Vehicle…**.
2. In **Interface**, under *Another tool's files*, choose **RomRaider**.
3. Next to **Definitions folder**, click **Choose…** and pick RomRaider's definitions folder.
4. Next to **RomRaider image**, click **Choose…** and open the image.

   Patina shows **Identified as** with the definition that identifies the image, and notes on
   what it converted.

5. Fill in **Project name**, **Vehicle** and **Save in**, then click **Create project**.

Or from the command line:

```sh
patina read romraider --setting DEFINITIONS_FOLDER --file IMAGE.bin --project PROJECT_FOLDER
```

## Result

A tune project whose stock version is the image as read. Patina converts the RomRaider
definition for this image and keeps the copy in the project:

- tables Patina has a standard table for are mapped to it (RomRaider's target AFR map becomes
  `fuel.lambda_target`, in lambda), as the standard tables' `[[table.import]]` say;
- every other table gets an id scoped to its maker, such as `nissan.target_afr_map_8x8`, with
  units read from the definition;
- Nissan's checksums ("std", "alt", "alt2") become checksums Patina checks and fixes;
- what Patina cannot represent yet (switches, non-linear scalings) is listed in the copy,
  never guessed.

Everything converted is graded [W]: Patina has not verified it.

## If it goes wrong

| What you see | What to do |
|---|---|
| `no definition identifies this image (its size and calibration ID)` | No definition in the folder names this image's ID. Check that the folder holds the definitions for this controller and software version, or [decipher the image](decipher-image.md) |
| The definitions know this image but Patina cannot use them | The message gives the reason per definition, for example that it gives no table addresses |

## Related

- [Build and export an image](build-image.md): write a version back as a file RomRaider opens.
