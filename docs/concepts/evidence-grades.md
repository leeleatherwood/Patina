# Evidence grades

Every fact Patina holds about specific hardware says how it is known. A gear ratio from a
factory manual and one guessed from a forum post should not be trusted the same way, and
Patina never lets them look alike.

| Grade | Meaning | Example |
|---|---|---|
| **[M]** manual | factory documentation: a service manual, a wiring diagram | a transmission's ratios from its service manual |
| **[O]** observed | seen directly: a bus capture, a read from a bench controller, the controller's own code run or read | how an engine controller decodes a gear code, read from its software |
| **[I]** inferred | concluded from other facts, not seen directly | which sensor an input is, from how the code uses it |
| **[D]** derived | computed from other facts | overall gearing from ratios and tire size |
| **[W]** web | from a web source, not checked | a wiring detail from a forum post |

## Where you see them

- **Definition files**: every group of facts in `defs/` carries an `evidence` field.
- **Generated reference pages**, such as [Known hardware](../reference/known-hardware.md).
- **Definitions converted from other tools.** When Patina reads an image with a RomRaider or
  TunerPro definition, every address and scaling from it is graded **[W]**: Patina has not
  verified it.
- **Simulations.** Values a simulation had to invent (an engine's friction, a converter's
  curve) are graded **[I]** and say so.

## The rules

- **A grade is raised only by new evidence.** Running a simulation that agrees with a [W]
  fact does not make it [O].
- **Corrections are new statements**, which say what they correct. A wrong fact is not
  silently edited away.
- **Writing to a controller should rest on observed facts.** A table address known only from
  a web source is a lead to check, not a fact to flash.

## Related

- [Definitions and vendor crates](definitions.md)
- [Reading the knowledge base](../kb/index.md)
