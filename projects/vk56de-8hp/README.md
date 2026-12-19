# VK56DE 8HP

A VK56DE swap (the 2011 Armada's engine and ECM) with a ZF 8HP70 (Gen 1) whose TCU runs
AllDogs Offroad's open firmware in its Nissan profile (planned).

This is a Patina project (Patina's `projects/README.md`). It is tracked in Patina's repository
and stands alone: everything it uses is in it.

## What is here

| Path | What |
|---|---|
| `defs/vehicles/vk56de-8hp70.toml` | the build: VK56DE, Armada ECM, the 8HP70 behind its Nissan-profile TCU |
| `notes/vehicle.md` | the truck: engine, ECM, transfer case, axle, diagnostics wiring (local only, not in the repository) |
| `images/9GC4B.bin` | the Armada ECM's stock image, software 9GC4B |
| `reference/8hp-tcu-open/`, `reference/8hp-teensy-flasher/` | AllDogs Offroad's repositories, upstream clones with their own history |
| `scripts/` | investigations of the 9GC4B on Patina's emulator: `probe`, `throttle`, `didmap`, `loader`, `ncs_probe` (its own Cargo crate; `cargo run --release --bin NAME -- ../images/9GC4B.bin` from there) |
| `.patina/ecus/9GC4B/` | the emulated ECM's saved EEPROM and RAM between runs |

Patina's tests that need the 9GC4B find it here by its software, with nothing to set.

Patina loads `defs/` over its own library whenever this is the active project: start Patina
from inside this folder, or give `--project` with its path.

## What stays in Patina

These are shared, because they help anyone with the same hardware:

- the Armada ECM (`nissan-ecm-vk56de-armada-2011`), the VK56DE and the 8HP70;
- the 8HP70's TCU in the open firmware's Nissan profile (`zf-8hp70-tcu-nissan`);
- the 8-gear patch for the ECM's 9GC4B software (`nissan-9gc4b-8gear`).
