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
> `mode=normal` only when you mean to send frames on that bus, or for a CANable with its stock
> firmware, which cannot listen only: Patina refuses to open it any other way.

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

{{#include generated/adapters.md}}

A planned adapter is listed so its URI is reserved, but it refuses to open.

## Networks

The vehicle networks Patina knows, where they sit on the OBD-II connector, and which adapters
reach them today.

{{#include generated/networks.md}}
