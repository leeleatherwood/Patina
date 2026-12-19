# Apply a patch to an image

**Status:** Works on image files; no patched image has been flashed

A **patch** changes a controller's software, not just its tables: specific bytes at specific
places, for one exact software version. Use this to make a patched copy of an image file.
Patina never changes the file you give it.

## Before you start

- The stock image file of the software the patch is for.
- The patch's id. Patches are listed under **Patches** in
  [Known hardware](../reference/known-hardware.md#patches).

## Steps

```sh
patina patch PATCH_ID --file STOCK.bin --out PATCHED.bin
```

For example, the patch that teaches the 9GC4B engine controller software to read gears 1
to 8:

```sh
patina patch nissan-9gc4b-8gear --file 9GC4B.bin --out 9GC4B-8gear.bin
```

```text
9GC4B: gears 1-8 from 0x174 (D-N5 ported): 59 edits at 21 sites (G1 G2 K1 …), 321 bytes differ from stock.
  checksum at 0x20404: 0x793e3e57 -> 0x793e3e57
  …
  checksum at 0x08200: 0xd39a -> 0xce3f
Wrote 9GC4B-8gear.bin (SHA-256 63e72617…). Nothing was flashed.
```

The patch is named by its id (`nissan-9gc4b-8gear`) or its name.

## Result

A new image file with the patch's edits and every checksum recomputed. The output lists the
checksums it fixed and the new image's SHA-256, which is what you confirm if you later flash
it with `patina flash write`.

## What Patina checks

A patch is refused unless the image is exactly the software it was made for:

- the image's size and identifying bytes match;
- when the patch names the stock image's SHA-256, the image has it;
- the stock checksums hold;
- every byte the patch changes holds what the patch expects to find there.

After the edits, the checksums are recomputed and nothing else may differ from the stock
image.

## If it goes wrong

| What you see | What it means |
|---|---|
| `the image's SHA-256 is …; this patch was made on …` | Not the stock image the patch was made for: another software version, a modified image, or one already patched |

## Related

- [Virtual gears](../concepts/virtual-gears.md): why this patch exists.
- [Reflash a controller (simulator only)](reflash.md)
