# Write a definition

**Status:** Works

How to teach Patina about a piece of hardware it does not know yet, by writing a definition
file. A new controller of a family Patina already supports, a new transmission or a new
vehicle build needs no code, only a definition. See
[Definitions and vendor crates](../concepts/definitions.md) for what goes in data and what
needs code.

## Steps

1. **Pick the folder** for what you are describing: `controllers/`, `engines/`,
   `transmissions/`, `vehicles/`, `messages/` (a CAN message set), `tables/` (standard tables)
   or `patches/`.

   For your own build, or anything you do not want to publish, use the same folder in your
   [project's](../concepts/projects.md) `defs/`. Patina loads it over its own while that
   project is active.

2. **Start from a similar definition.** Copy one from the same folder and change it. The file
   name, without `.toml`, becomes the definition's id: use lower case and hyphens, such as
   `zf-6hp26.toml`.

3. **Grade every fact.** Every group of facts takes an `evidence` field, `M`, `O`, `I`, `D` or
   `W`, and usually a `note` saying where it came from. Grade what you have, not what you
   hope: a number from a forum is `W`. See [Evidence grades](../concepts/evidence-grades.md).

   ```toml
   name = "ZF 6HP26 6-speed automatic"

   [ratios]
   forward = [4.171, 2.340, 1.521, 1.143, 0.867, 0.691]
   evidence = "W"
   note = "published ratios, not checked against a unit"
   ```

4. **Check it:**

   ```sh
   patina defs
   ```

   Patina loads every definition, checks them against each other (a vehicle's engine must
   exist, a controller's message set must exist, and so on) and lists them. The new one
   appears in its section:

   ```text
   Transmissions
   …
     zf-6hp26                       6 gears, 1st 4.17 / top 0.69 [W]  ZF 6HP26 6-speed automatic
   ```

## If it goes wrong

A key Patina does not know is an error, so a typo fails loudly instead of being ignored. The
error names the file, the line, and the keys that are allowed:

```text
error: 1 problem(s) in the definitions:
  - transmissions/zf-6hp26.toml: TOML parse error at line 2, column 1
  |
2 | ratio = [1]
  | ^^^^^
unknown field `ratio`, expected one of `name`, `controller`, `max_input_torque_nm`, `note`, `ratios`, `shift`, `elements`, `converter`, `solenoids`
```

Patina lists every problem it finds, not just the first. Until they are fixed, every command
that needs definitions refuses to start.

## Where the format is described

[Definition files](../reference/definitions/index.md) describes every folder's format, key
by key. The definitions already in `defs/` are the best examples: what they do works.

## Other tools' definitions

Do not copy RomRaider or TunerPro definitions into `defs/`: many come without terms that
allow redistributing them. Read the image through that tool instead
([TunerPro](read-tunerpro.md), [RomRaider](read-romraider.md)); the tune project keeps the
converted copy.

## Related

- [Definition files](../reference/definitions/index.md): every key of every folder.
- [Known hardware](../reference/known-hardware.md): every definition there is.
