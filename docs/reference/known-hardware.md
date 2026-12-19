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

## Controllers

| Id | Name | Kind | CPU | Calibration tables | In the simulator | Flash method |
|---|---|---|---|---|---|---|
| `demo-ecm` | Demo controller (invented) | ecm | — | 7 | — | — |
| `gm-pcm-p01` | GM P01 PCM (512 KB) | pcm | — | none: identifies images only | — | — |
| `gm-pcm-p59` | GM P59 PCM (1 MB) | pcm | — | none: identifies images only | runs its firmware | — |
| `nissan-ecm-vk56de-armada-2011` | Nissan ECM, VK56DE (2011 Armada) | ecm | SH7058 | none: identifies images only | runs its firmware, behaviour model `nissan-legacy-ecm`, gears 1–7 | `nissan-ncs-can` |
| `nissan-tcu-jr913e-legacy` | Nissan 9AT TCU (JR913E), reflashed for the legacy protocol | tcu | — | — | behaviour model `nissan-legacy-tcu`, gears 1–9 | — |
| `nissan-tcu-re5r05a` | Nissan TCU, RE5R05A 5AT | tcu | — | — | behaviour model `nissan-legacy-tcu`, gears 1–5 | — |
| `nissan-tcu-re7r01b` | Nissan TCU, RE7R01B 7AT (legacy protocol) | tcu | — | — | behaviour model `nissan-legacy-tcu`, gears 1–7 | — |
| `zf-8hp70-tcu-1034420267` | ZF 8HP70 Gen 1 TCU, FCA (Bosch 1034420267) | tcu | SH7254R | none: identifies images only | — | — |
| `zf-8hp70-tcu-nissan` | ZF 8HP70 Gen 1 TCU, open firmware, Nissan profile | tcu | SH7254R | — | behaviour model `nissan-legacy-tcu`, gears 1–8 | — |

## Engines

| Id | Name | Idle | Redline | In the simulator |
|---|---|---|---|---|
| `lq4` | GM LQ4 6.0 L V8 | 600 rpm | 5600 rpm | digital engine |
| `vk56de` | Nissan VK56DE 5.6 L V8 | 650 rpm | 6000 rpm | digital engine |

## Transmissions

| Id | Name | Forward gears | Ratios | Own controller |
|---|---|---|---|---|
| `4l80e` | GM 4L80E 4-speed automatic | 4 | 2.482, 1.482, 1, 0.75 [O] | none: shifted by the engine controller |
| `jr913e` | Nissan 9AT (Jatco JR913E, licensed Mercedes 725.0) | 9 | 5.42, 3.26, 2.25, 1.65, 1.22, 1, 0.86, 0.71, 0.6 [W] | `nissan-tcu-jr913e-legacy` |
| `re5r05a` | Jatco RE5R05A 5-speed automatic | 5 | 3.827, 2.368, 1.52, 1, 0.834 [O] | `nissan-tcu-re5r05a` |
| `re7r01b` | Jatco RE7R01B 7-speed automatic | 7 | 4.887, 3.17, 2.027, 1.412, 1, 0.864, 0.775 [I] | `nissan-tcu-re7r01b` |
| `zf-8hp70` | ZF 8HP70 8-speed automatic (Gen 1) | 8 | 4.714, 3.143, 2.106, 1.667, 1.285, 1, 0.839, 0.667 [W] | `zf-8hp70-tcu-1034420267` |

## Vehicles

| Id | Name | Engine | Engine controller | Transmission |
|---|---|---|---|---|
| `gm-2500-2004-lq4` | 2004 GM 2500 pickup, LQ4, 4L80E, 2wd | `lq4` | `gm-pcm-p59` | `4l80e` |
| `nissan-armada-2011` | 2011 Nissan Armada, VK56DE, 5-speed automatic | `vk56de` | `nissan-ecm-vk56de-armada-2011` | `re5r05a` |

## Message sets

| Id | Name | Bit rate | Messages |
|---|---|---|---|
| `fca-8hp-pt` | FCA CAN-C as the ZF 8HP Gen 1 TCU (1034420267) sees it | 500 kbit/s | 64 |
| `nissan-legacy-body` | Nissan legacy powertrain CAN: other modules to the ECM | 500 kbit/s | 9 |
| `nissan-legacy-pt` | Nissan legacy powertrain CAN (ECM &lt;-&gt; TCU) | 500 kbit/s | 7 |

## Patches

| Id | Name | For controller | Edits | Evidence |
|---|---|---|---|---|
| `nissan-9gc4b-8gear` | 9GC4B: gears 1-8 from 0x174 (D-N5 ported) | `nissan-ecm-vk56de-armada-2011` | 59 | [O] |
