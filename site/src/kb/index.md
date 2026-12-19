# Reading the knowledge base

The knowledge base is what Patina's project has learned about specific controllers,
transmissions and the messages between them: from manuals, bus captures, community research,
and above all from running the controllers' own firmware in Patina's emulator. It is the
evidence behind the [definitions](../concepts/definitions.md).

These pages are research notes, not instructions. Read them for what is known and how sure
it is.

## Every fact has a grade

| Grade | Means | How far to trust it |
|---|---|---|
| **[M]** | manual or factory documentation | as far as the manual is right for this part |
| **[O]** | observed: on a vehicle, on a bench, or by running the controller's firmware | what was seen. "[O, emulated]" was seen in the emulator, not on hardware |
| **[D]** | derived: computed from other facts | as far as its inputs |
| **[I]** | inferred: a reasoned guess | a lead to check |
| **[W]** | from the web, not checked here | a lead to check |

A grade is raised only by new evidence. When a finding turns out wrong, the correction is
added with its date and the earlier reading stays visible: "corrected 2026-12-17: first read
as …". See [Evidence grades](../concepts/evidence-grades.md).

## What is here

| Page | About |
|---|---|
| [Nissan VK56DE ECM (9GC4B)](nissan-vk56de-ecm.md) | the 2011 Armada engine controller, as its firmware uses its hardware; its reflash path |
| [Nissan ECM ↔ TCU interface](nissan-ecm-tcu.md) | the CAN messages between Nissan engine and transmission controllers; a VK56VD with the 7AT on a vehicle; gears beyond what the ECM expects; the 8-gear patch |
| [Nissan enhanced (Consult) data](nissan-enhanced-data.md) | the maker's diagnostic values and how each is named |
| [GM P59 PCM](gm-p59-pcm.md) | the 2004 LQ4 truck controller with its 4L80E, run on an emulated MC68336 |
| [ZF 8HP Gen 1 TCU](zf-8hp-tcu.md) | the 8-speed's controller, from community research only |
| [Subaru 5EAT TCU (Denso)](subaru-5eat-tcu.md) | a Jatco 5-speed's controller on an SH7058S, booted in the emulator |
| [Tools and ecosystem](tools.md) | other open and commercial tools for these controllers |
| [Sources](sources.md) | where the [W] and [M] facts come from |

## Not here

- Immobilizer and theft-deterrent internals, and security-access keys. The emulator holds
  those states satisfied for a run when it must; it never changes an image to do so.
- Controller images and community definitions. Patina never includes them; bring your own.
- The full research log, with every routine address and each step of each finding, is
  `notes/KNOWLEDGE.md` in the repository. These pages summarise it.
