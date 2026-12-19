<!-- Generated from the code by `PATINA_BLESS=1 cargo test -p patina-cli docs`. Do not edit: change the code and generate it again. -->

| Network | OBD-II pins | Nominal rate | Typical use | Adapters available now |
|---|---|---|---|---|
| HS-CAN | 6, 14 | 500.0 kbit/s | OBD and powertrain on all 2008+ US vehicles (Nissan, GM, Ford, …) | `slcan`, `tcp`, `loopback`, `sim`, `lockstep`, `drive` |
| MS-CAN | 3, 11 | 125.0 kbit/s | Ford body / comfort modules | `slcan`, `tcp` |
| SW-CAN | 1 | 33.3 kbit/s | GM body modules (GMLAN low speed) | none yet |
| K-line | 7, 15 | 10.4 kbit/s | Pre-CAN diagnostics: Nissan, European and Asian makes; some later modules | none yet |
| J1850 VPW | 2 | 10.4 kbit/s | GM (and Chrysler) diagnostics before CAN | `vpw`, `sim` |
| J1850 PWM | 2, 10 | 41.6 kbit/s | Ford diagnostics before CAN | none yet |
