# VK56DE 9AT

A VK56DE swap (the 2011 Armada's engine and ECM) with Nissan's 9-speed automatic, the Jatco
JR913E.

This is a Patina project (Patina's `projects/README.md`). It is tracked in Patina's repository
and stands alone: everything it uses is in it.

## What is here

| Path | What |
|---|---|
| `defs/vehicles/vk56de-jr913e.toml` | the build: VK56DE, Armada ECM, JR913E with its own TCU |
| `notes/plan.md` | the 9AT plan for this truck and the QX56 (local only, not in the repository) |
| `images/9GC4B.bin` | the Armada ECM's stock image, software 9GC4B |

Patina loads `defs/` over its own library whenever this is the active project: start Patina
from inside this folder, or give `--project` with its path.

Patina's tests that need the 9GC4B find it here by its software, with nothing to set.

## What stays in Patina

These are shared, because they help anyone with the same hardware: the Armada ECM
(`nissan-ecm-vk56de-armada-2011`), the VK56DE, the JR913E and its TCU
(`nissan-tcu-jr913e-legacy`).
