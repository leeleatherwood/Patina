# Channel URIs

A channel URI tells Patina which adapter to open and how. You give one to `patina monitor`,
to `patina flash`, to the desktop app's scan tool and to the `connect_vehicle` MCP tool.

```text
scheme:target?key=value&flag
```

- **scheme**: the adapter, from the table below.
- **target**: what the adapter opens: a serial port (`COM5`, `/dev/ttyACM0`), a host and
  port (`127.0.0.1:35000`), or nothing.
- **options**: after `?`, separated by `&`. Option names are not case-sensitive.

> [!WARNING]
> CAN and J1850 channels open **listen-only**: they receive and never transmit. Add
> `mode=normal` only when you mean to send frames on that bus.

## Options

| Option | Applies to | Values | Default |
|---|---|---|---|
| `mode` | every CAN and J1850 channel | `listen` (also `listen-only`, `silent`) or `normal` (also `active`) | `listen` |
| `bitrate` | CAN channels | bits per second: `500000`, `500k`, `1M`, `33.3k` | `500k` |
| `serve` | `tcp`, `vpw` | no value: listen on the address and act as the adapter (or the bus's other end) instead of connecting to it | off |

The simulator channel (`sim`) has options of its own. Its target is a transmission id
(empty: the vehicle's own), and it is always listen-only.

| Option | Values | Default |
|---|---|---|
| `vehicle` | a vehicle definition id | `nissan-armada-2011` |
| `gears` | `true` (report real gear numbers) or `virtual` | decided from the engine controller's definition |
| `cap` | with `gears=virtual`: report gears above this number as this number | `5` |
| `plausibility` | no value: turn on the engine controller's hypothetical ratio-plausibility check | off |
| `speed` | playback speed against real time; `0` runs as fast as possible | `1` |

## Adapters

| Scheme | Adapter | Status | Networks | Example | Notes |
|---|---|---|---|---|---|
| `slcan` | SLCAN serial (CANable, CANable 2.0 / PRO, clones) | available | HS-CAN, MS-CAN | `slcan:COM5?bitrate=500k&mode=listen` | Opens listen-only unless mode=normal. Classic CAN only (FD frames skipped). |
| `tcp` | SLCAN over TCP (a simulator's wire, or a network CAN bridge) | available | HS-CAN, MS-CAN | `tcp:127.0.0.1:35000?mode=normal` | Connects and talks SLCAN as to a CANable; opens listen-only unless mode=normal. With ?serve it listens and plays the adapter (patina-bench's harness). |
| `vpw` | J1850 VPW over TCP (a simulator's wire) | available | J1850 VPW | `vpw:127.0.0.1:35000?mode=normal` | Whole J1850 frames (no CRC) as hex lines on a socket; opens listen-only unless mode=normal. With ?serve it listens and plays the bus's other end (patina-bench's harness for a J1850 controller). |
| `loopback` | In-memory loopback | available | HS-CAN | `loopback:` | For tests and demos; no hardware. |
| `gsusb` | candleLight / gs_usb (CANable with candleLight firmware) | planned | HS-CAN, MS-CAN | `gsusb:0` | Native USB, no serial port. Needs a libusb / WinUSB backend. |
| `socketcan` | Linux SocketCAN | planned | HS-CAN, MS-CAN, SW-CAN | `socketcan:can0` | Any adapter Linux supports, including the CANable in either firmware. |
| `j2534` | SAE J2534 pass-thru (Tactrix OpenPort 2.0, Drew, Mongoose, VCX) | planned | HS-CAN, MS-CAN, SW-CAN, K-line, J1850 VPW, J1850 PWM | `j2534:op20pt32?protocol=can` | Windows DLL interface; the route to K-line and J1850 for GM, Ford and older Nissan. 32-bit DLLs need a helper process. |
| `m2` | Macchina M2 (GVRET / SavvyCAN firmware) | planned | HS-CAN, MS-CAN, SW-CAN, K-line, J1850 VPW, J1850 PWM | `m2:COM8` | Arduino Due based: two CAN channels, single-wire CAN, K-line / LIN and J1850 on the board; its firmware decides which a driver can reach. |
| `elm` | ELM327 / OBDLink (STN11xx/STN2xxx) scan tools | planned | HS-CAN, MS-CAN, SW-CAN, K-line, J1850 VPW, J1850 PWM | `elm:COM6?protocol=6` | Request/response diagnostics and slow monitoring; not fast enough for flashing or full-bus capture on ELM clones. STN chips do better. |
| `kline` | FTDI "dumb" K-line cable (KKL / VAG-COM style) | planned | K-line | `kline:COM7?init=fast&target=0x10` | Bit-banged timing for 5-baud and fast init; what nisprog uses for pre-CAN Nissan. |
| `sim` | Virtual vehicle (emulated controller image) | available | HS-CAN, J1850 VPW | `sim:/path/to/rom.bin?mode=normal` | Runs the controller image on the simulated engine and answers on its own diagnostic link like a real ECU: CAN or J1850 VPW, as its definition says. |
| `lockstep` | Virtual controller in lockstep (emulated image, for reading and reprogramming) | available | HS-CAN | `lockstep:/path/to/rom.bin?mode=normal` | Runs the controller image on its board alone on the diagnostic wire, key on and engine stopped; its time passes only while Patina waits for it, so a whole read or reflash runs as fast as the emulator and never late. What it is written to stays in memory: the file is never changed. |
| `drive` | Simulated drive (controllers and drivetrain from the definitions) | available | HS-CAN | `drive:jr913e?vehicle=nissan-armada-2011&speed=1` | Listen-only. Runs the launch-and-cruise drive in real time, then idles. |

A planned adapter is listed so its URI is reserved, but it refuses to open.

## Networks

The vehicle networks Patina knows, where they sit on the OBD-II connector, and which adapters
reach them today.

| Network | OBD-II pins | Nominal rate | Typical use | Adapters available now |
|---|---|---|---|---|
| HS-CAN | 6, 14 | 500.0 kbit/s | OBD and powertrain on all 2008+ US vehicles (Nissan, GM, Ford, …) | `slcan`, `tcp`, `loopback`, `sim`, `lockstep`, `drive` |
| MS-CAN | 3, 11 | 125.0 kbit/s | Ford body / comfort modules | `slcan`, `tcp` |
| SW-CAN | 1 | 33.3 kbit/s | GM body modules (GMLAN low speed) | none yet |
| K-line | 7, 15 | 10.4 kbit/s | Pre-CAN diagnostics: Nissan, European and Asian makes; some later modules | none yet |
| J1850 VPW | 2 | 10.4 kbit/s | GM (and Chrysler) diagnostics before CAN | `vpw`, `sim` |
| J1850 PWM | 2, 10 | 41.6 kbit/s | Ford diagnostics before CAN | none yet |
