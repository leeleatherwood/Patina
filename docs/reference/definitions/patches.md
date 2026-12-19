# Patches

A patch file describes byte edits to one software version's image: for each edit, the bytes
it expects to find and the bytes it puts there, and the checksums to recompute afterwards.
The files live in `defs/patches/`, and the file name without `.toml` is the patch's id.
`patina patch` applies one to a copy of an image file (see
[Apply a patch to an image](../../howto/apply-patch.md)); nothing flashes it.
[Known hardware](../known-hardware.md#patches) lists every patch.

A patch changes code, not only tables, so it is tied to one exact software version. Every
key below exists so that Patina can refuse an image the patch was not made for.

## Example

From `defs/patches/nissan-9gc4b-8gear.toml`:

```toml
name = "9GC4B: gears 1-8 from 0x174 (D-N5 ported)"
controller = "nissan-ecm-vk56de-armada-2011"
size = 0x100000
endian = "big"
match = [{ at = 0x7000, text = "9GC4B" }]
stock_sha256 = "…"
evidence = "O"
note = "Sites found by disassembly and checked by running the image [O]; per-gear values derived … [D], their effect on the drive [I]. …"

[[checksum]]
algorithm = "sum32"
range = [0x2040c, 0x2258c]
at = 0x20404

# …

[[checksum]]
algorithm = "sum32"
range = [0x8204, 0x100000]
at = 0x9690
skip = [[0x9688, 0x968c], [0x20000, 0x20004]]

# …

[[edit]]
site = "S1"
at = 0xe38a4
old = "e208"
new = "e209"
note = "target nibble limit `mov #8,r2` -> `mov #9,r2` …"

[[edit]]
site = "S3"
at = 0xe38dc
old = "8801891788028915"
new = "70ffc8f889167001"
note = "target nibble -> 0xFFFF2A65 chain: … nibbles 1..8 -> class 0 …"
```

## Keys

### Top level

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | The patch's name, shown to people and printed by `patina patch`. |
| `controller` | string | yes | The id of the controller definition whose images it applies to. |
| `size` | integer | yes | The image's size in bytes. |
| `endian` | string | yes | The image's byte order, used by the checksums: `big` or `little`. |
| `match` | array of inline tables | yes | Bytes every image the patch applies to holds, such as the software ID; at least one. See [`match`](#match). |
| `stock_sha256` | string | no | The SHA-256 of the exact stock image the patch was made on, as 64 hex digits. When given, every other image is refused. |
| `evidence` | string | yes | The evidence grade of the patch as a whole: `M`, `O`, `I`, `D` or `W`. |
| `note` | string | no | Where the edits come from, how they were found and how they were checked. |
| `edit` | array of tables | yes | The edits, one `[[edit]]` each; at least one. |
| `checksum` | array of tables | no (default none) | The checksums to recompute, one `[[checksum]]` each, in order. |

### `match`

Each entry is an inline table with `at` and exactly one of `text` or `bytes`:

| Key | Type | Required | Meaning |
|---|---|---|---|
| `at` | integer | yes | Where the bytes are in the image. |
| `text` | string | one of `text` or `bytes` | The bytes as ASCII text, for example a software ID (`"9GC4B"`). Not empty. |
| `bytes` | string | one of `text` or `bytes` | The bytes as hex digits, two per byte, spaces allowed (`"4afc"`). |

### `[[edit]]`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `site` | string | yes | A short name that ties edits belonging together (`S1`, `R2` …), as the notes use it. Not blank. |
| `at` | integer | yes | Where the edit starts in the image. |
| `old` | string | yes | The bytes that must be there before, as hex digits, two per byte, spaces allowed. |
| `new` | string | yes | The bytes put there, as hex. The same length as `old`, and different from it. |
| `note` | string | no | What the edit changes and why. |

Patina applies the edits in address order, whatever their order in the file.

### `[[checksum]]`

The same keys as a controller's checksums (see
[`[[calibration.checksum]]`](controllers.md#calibrationchecksum) for the algorithms and their
settings):

| Key | Type | Required | Meaning |
|---|---|---|---|
| `algorithm` | string | yes | The algorithm by name, such as `sum16`, `sum32`, `xor32` or `crc32`. |
| `range` | array of 2 integers | yes | The bytes covered, `[start, end)`. |
| `at` | integer | yes | Where the checksum is stored. Inside the range, its own bytes are left out of the computation. |
| `skip` | array of `[start, end)` pairs | no (default none) | More spans inside the range left out of the computation. |
| any other key | any | no | The algorithm's own settings, such as `store`. |

The checksums are recomputed in the order the file lists them. A checksum whose range covers
another's stored value must come after it, so that it sums the new value.

## What is checked

When the file loads (`patina defs`):

- Unknown keys are errors, except in `[[checksum]]` entries, whose other keys go to the
  algorithm.
- `endian` is `big` or `little`, and `evidence` is a known grade.
- There is at least one `match`, each with `text` or `bytes` but not both, inside the image.
- `stock_sha256`, when given, is 64 hex digits (upper or lower case).
- There is at least one `[[edit]]`. Each names its `site`, has hex `old` and `new` of the same
  length that differ, and lies inside the image.
- Each checksum's range is not empty and ends inside the image; its stored value lies either
  wholly inside its range or wholly outside it; each `skip` span is a non-empty part of the
  range.
- No two edits, and no edit and checksum place, change the same byte.
- No edit or checksum place changes bytes a `match` checks.
- The `controller` exists, and when it has a `[calibration]` section, its `size` is the
  patch's `size`.

`patina defs` also checks each checksum's `algorithm` and its settings against this build of
Patina, as for a controller's map.

When `patina patch ID --file STOCK.bin --out PATCHED.bin` applies a patch, it refuses the
image, writes nothing and says why, at the first of these steps that fails:

1. The image is `size` bytes long.
2. Every `match` finds its bytes: `not the software this patch is for: 0x7000 does not hold
   9GC4B`.
3. With `stock_sha256`, the image has that SHA-256: `the image's SHA-256 is …; this patch was
   made on …`.
4. Every listed checksum holds on the stock image, so the image has not been changed since it
   was read.
5. Every edit finds its `old` bytes: `edit S1 at 0xe38a4: expected […], found […]`.

Then it writes every `new`, recomputes the checksums in order, and checks the result: every
checksum holds, and no byte outside the edits and the checksums' places differs from the
stock image. Only then does it write the output file and print its SHA-256. `patina patch`
finds the patch by its id or its `name`, in any case; with no id, it lists the
patches.

## Related

- [Apply a patch to an image](../../howto/apply-patch.md)
- [Controllers](controllers.md): the controller a patch names, and its checksums.
- [Definition files](index.md): ids, a project's `defs/`, evidence and `patina defs`.
- [Command line](../command-line.md)
