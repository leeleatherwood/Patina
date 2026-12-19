# Known hardware

The controllers, engines, transmissions, vehicles, CAN message sets and patches Patina has
definitions for. This page is generated from the definition files in the repository's
`defs/` folder.

A definition means Patina knows facts about that hardware. It does not mean every feature
works with it. The columns say what each definition makes possible:

- **Calibration tables**: how many tables Patina can read from the controller's image with
  its own definition. Controllers whose tables come from another tool's definition (a
  TunerPro XDF, a RomRaider XML) show "identifies images only".
- **In the simulator**: "runs its firmware" means Patina can boot the controller's own
  software on an emulated board. A "behaviour model" is a simplified stand-in written in
  Patina. "Gears 1–N" is the gear range the controller understands on its bus.
- **Flash method**: how Patina reads and reprograms the controller over its bus. See the
  warning on [Command line](command-line.md#flash-methods).
- **Evidence** grades: **[M]** manual, **[O]** observed, **[I]** inferred, **[D]** derived,
  **[W]** web source, not verified.

{{#include generated/known-hardware.md}}
