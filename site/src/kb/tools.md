# Tools and ecosystem

Other tools that work with the controllers in this knowledge base, and the adapters
considered for Patina. Every fact here is [W]: from the projects' own pages, not checked by
Patina unless it says so or carries another grade.

## Open source

| Tool | What it does | Notes |
|---|---|---|
| **nisprog / npkern** | open Nissan reflash and read for SH7051, SH7054, SH7055 and SH7058 ECMs | K-line only, not J2534. Its SH7058 flash routines are a useful reference even for a CAN-only ECM; Patina's emulated flash controller draws on them |
| **RomRaider** and its **NissanDefinitions** | table editor and community definitions | NissanDefinitions covers SH7055 / SH7058 ROMs of about 2001–2010, about 221 tables; no VK56DE or VK56VD by name. Patina reads images through it: [Read an image through RomRaider](../howto/read-romraider.md) |
| **TunerPro** XDF definitions | table definitions, used widely for GM | Patina reads images through them: [Read an image through TunerPro](../howto/read-tunerpro.md) |
| **PCM Hammer** | open read and write for GM P01 / P59 PCMs | its kernel sources name the P59's data link and watchdog addresses |
| **AllDogs Offroad** `8hp-tcu-open`, `8hp-teensy-flasher`, `8hp-d40-ecm-flash` | open firmware research for the ZF 8HP Gen 1 TCU; reading and writing its flash with a Teensy 4.1; the D-N5 8-gear ECM patch | GPL-3.0. See [ZF 8HP Gen 1 TCU](zf-8hp-tcu.md) |

## Commercial

| Tool | Notes |
|---|---|
| **EcuTek** | supports the VK56VD (Patrol, 2017–24 Titan, 2017 and later Armada) |
| **HP Tuners MPVI** | closed, tied to its own software; J2534 support not confirmed |
| **Autotuner** | added OBD read and write of the Bosch VGS-NAG3 (the Mercedes 9G's TCU) in September 2025 |

No open documentation of the VK56VD was found.

## Adapters

| Adapter | Notes |
|---|---|
| **CANable 2.0** (STM32G431) | stock SLCAN firmware; the hardware can do CAN FD, through a third-party SLCAN fork (unchecked); mainline candleLight does not support it. Patina's first adapter: see [Monitor a CAN bus](../howto/monitor-can.md) and [its stock firmware](#the-canables-stock-firmware) |
| **Macchina M2** | classic CAN only, two K-line channels; availability unclear. Not chosen |

### The CANable's stock firmware

Seen on one CANable 2.0, and in the source of its firmware (`normaldotcom/canable2-fw`, commit
`16e7497`). The original CANable's firmware does the same by its source.

- It answers only `V` (version) and `E` (errors). Other commands get no reply, neither OK nor
  error [O].
- It cannot listen only. Its silent mode, `M1`, is undone by the `O` that opens the channel, so
  it acknowledges other modules' frames whenever it is open [W: its source; not measured on a
  bus].
- An empty line repeats its last command [O], a transmitted frame included [W: its source].
- Its bit rate preset `S7` is 750 kbit/s, where other SLCAN adapters have 800 [M].

Patina's driver allows for all four: it opens this firmware only with `mode=normal`.

For what Patina can drive today, see [Channel URIs](../reference/channel-uris.md#adapters).

## Related

- [Sources](sources.md)
