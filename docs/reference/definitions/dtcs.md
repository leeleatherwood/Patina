# Trouble codes

A trouble-code set says what diagnostic trouble codes mean: either the generic meanings every
controller shares (SAE J2012), or one make's own codes. Patina shows these descriptions
beside the codes it reads, in the scan tool and the diagnostic tools. The sets live in
`defs/dtcs/`; the file name without `.toml` is the set's id.

## Example

From `defs/dtcs/nissan.toml`, trimmed:

```toml
name = "Nissan manufacturer codes"
make = "Nissan"
evidence = "I"
note = "From the reverse engineering of the VK56DE ECM software; not checked against a Nissan service manual."

[codes]
P1610 = "Lock mode (NATS immobilizer)"
P1611 = "ID discord (NATS immobilizer)"
```

## Keys

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | What the set is. |
| `make` | string | no | The make whose own codes these are. Leave it out for generic codes. |
| `evidence` | string | yes | Grade of the descriptions: M, O, I, D or W. |
| `note` | string | no | Where the descriptions come from. |
| `[codes]` | table | yes | Code to description: `P0603 = "Internal control module memory error"`. |

## How a code is described

A generic set's description is used when one has the code. Otherwise every set of a make
that has the code gives its description, as `Nissan: Lock mode (NATS immobilizer)`: a
manufacturer code (P1xxx, for one) means different things on different makes, and the
description says whose meaning it is. A code no set has is shown without a description.

## What is checked

- Every key in `[codes]` is a trouble code: P, C, B or U and four hexadecimal digits in
  capitals (`P0605`, `U0155`).
- `evidence` is one of the five grades.

## Related

- [Definitions](../../concepts/definitions.md)
