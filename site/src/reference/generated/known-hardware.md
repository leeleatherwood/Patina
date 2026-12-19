<!-- Generated from the code by `PATINA_BLESS=1 cargo test -p patina-cli docs`. Do not edit: change the code and generate it again. -->

## Controllers

| Id | Name | Kind | CPU | Calibration tables | In the simulator | Flash method |
|---|---|---|---|---|---|---|
| `demo-ecm` | Demo controller (invented) | ecm | — | 7 | — | — |
| `gm-pcm-p01` | GM P01 PCM (512 KB) | pcm | — | none: identifies images only | — | — |
| `gm-pcm-p59` | GM P59 PCM (1 MB) | pcm | — | none: identifies images only | runs its firmware | — |
| `nissan-ecm-vk56de-armada-2011` | Nissan ECM, VK56DE (2011 Armada) | ecm | SH7058 | none: identifies images only | runs its firmware, behaviour model `nissan-legacy-ecm`, gears 1–7 | `nissan-ncs-can` |
| `nissan-ecm-vk56vd-qx56-2011` | Nissan ECM, VK56VD (2011 QX56), software 11LS2E | ecm | SH7059 | — | runs its firmware, behaviour model `nissan-legacy-ecm`, gears 1–7 | — |
| `nissan-tcu-jr913e-legacy` | Nissan 9AT TCU (JR913E), reflashed for the legacy protocol | tcu | — | — | behaviour model `nissan-legacy-tcu`, gears 1–9 | — |
| `nissan-tcu-re5r05a` | Nissan TCU, RE5R05A 5AT | tcu | — | — | behaviour model `nissan-legacy-tcu`, gears 1–5 | — |
| `nissan-tcu-re7r01b` | Nissan TCU, RE7R01B 7AT (legacy protocol) | tcu | — | — | behaviour model `nissan-legacy-tcu`, gears 1–7 | — |
| `subaru-tcu-5eat-denso` | Subaru 5EAT TCU, Denso (SH7058S) | tcu | SH7058S | — | runs its firmware | — |
| `zf-8hp70-tcu-1034420267` | ZF 8HP70 Gen 1 TCU, FCA (Bosch 1034420267) | tcu | SH7254R | none: identifies images only | — | — |
| `zf-8hp70-tcu-nissan` | ZF 8HP70 Gen 1 TCU, open firmware, Nissan profile | tcu | SH7254R | — | behaviour model `nissan-legacy-tcu`, gears 1–8 | — |

## Engines

| Id | Name | Idle | Redline | In the simulator |
|---|---|---|---|---|
| `lq4` | GM LQ4 6.0 L V8 | 600 rpm | 5600 rpm | digital engine |
| `vk56de` | Nissan VK56DE 5.6 L V8 | 650 rpm | 6000 rpm | digital engine |
| `vk56vd` | Nissan VK56VD 5.6 L V8 | 600 rpm | 6500 rpm | digital engine |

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
| `nissan-qx56-2011` | 2011 Infiniti QX56, VK56VD, 7-speed automatic | `vk56vd` | `nissan-ecm-vk56vd-qx56-2011` | `re7r01b` |

## Message sets

| Id | Name | Bit rate | Messages |
|---|---|---|---|
| `fca-8hp-pt` | FCA CAN-C as the ZF 8HP Gen 1 TCU (1034420267) sees it | 500 kbit/s | 64 |
| `nissan-legacy-body` | Nissan legacy powertrain CAN: other modules to the ECM | 500 kbit/s | 9 |
| `nissan-legacy-pt` | Nissan legacy powertrain CAN (ECM &lt;-&gt; TCU) | 500 kbit/s | 7 |
| `nissan-qx56-body` | Nissan QX56 (2011) vehicle CAN: other modules to the ECM | 500 kbit/s | 7 |
| `nissan-vvel` | Nissan VVEL CAN: the ECM and its VVEL control module | 500 kbit/s | 7 |

## Patches

| Id | Name | For controller | Edits | Evidence |
|---|---|---|---|---|
| `nissan-9gc4b-8gear` | 9GC4B: gears 1-8 from 0x174 (D-N5 ported) | `nissan-ecm-vk56de-armada-2011` | 59 | [O] |
