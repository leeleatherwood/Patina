# Read live data and trouble codes

**Status:** Simulator only

How to read a vehicle's OBD-II data with Patina's scan tool: live values, trouble codes,
freeze frame, readiness monitors and vehicle information. You can do it in the desktop app or
ask your AI; both use the same connection, held by the Patina engine.

> [!NOTE]
> The scan tool has been used against Patina's virtual car and simulated controllers, not
> yet on a real vehicle.

## Before you start

One of:

- a CANable adapter plugged into the vehicle's OBD-II port, with the ignition on;
- the [virtual car](virtual-car.md) running;
- an image of a supported controller, for the scan tool's built-in virtual vehicle.

## In the desktop app

1. Open **Diagnostics › Scan tool…**. The scan tool opens in a tab.
2. Choose the source:
   - **CANable (SLCAN)**: type the **Port** (`COM5`; `patina ports` lists them) and the
     **Bitrate** (500k for most vehicles' OBD-II port);
   - **Channel URI**: any [channel URI](../reference/channel-uris.md). For the virtual car:
     `tcp:127.0.0.1:35000?mode=normal`;
   - **Virtual vehicle**: a controller image under **ROM**, run inside the app, on its own
     diagnostic link: CAN, or J1850 VPW for a controller such as the GM P59.
3. Click **Connect**.

When several modules answer, such as the engine and transmission controllers, pick one in the
module list. Then choose a view:

| View | Shows |
|---|---|
| **Live data** | the PIDs the module supports, as tiles with each value and its recent history, updated continuously. PIDs Patina cannot decode are listed raw below them. **Log…** records them. See [Record a log](#record-a-log) |
| **Trouble codes** | stored, pending and permanent codes with their descriptions, and the freeze frame |
| **Monitors** | readiness monitors: supported, complete or not, and whether the check-engine lamp is on |
| **Enhanced** | the maker's own data. See [Read enhanced data](enhanced-data.md) |
| **Activity** | every connect, disconnect, enhanced session and clear, by you or an AI |

**Disconnect** takes the adapter off the bus, for AI clients too.

While live data streams, open tables show where the engine is on them. See
[Edit tables](edit-tables.md#see-where-the-engine-is).

## Record a log

While live data streams, **Log…** records the PIDs Patina decodes to an MDF 4 file (`.mf4`,
ASAM's measurement format) until **Stop logging**. Each value is written with the moment it
was read, and a PID that measures a quantity Patina knows, such as engine speed, is marked
with it. The file is written as it goes and is complete up to the last second, so a crash
loses at most that second. Choosing another module stops the log.

Other tools read these files: asammdf, CANape, the MATLAB Vehicle Network Toolbox,
python-can.

## Play back a log

**File › Open log…** opens a log in a tab of its own: an MDF 4 file (`.mf4`, `.mdf`) from
the scan tool or another tool, or a CSV log from an earlier version of the scan tool. Patina
shows the log's numeric channels:

- one lane per channel on a shared time axis, each with its value at the cursor, drawn
  between its own samples. Six are
  shown at first, those that place the engine on a table first; **Channels…** picks others;
- click a lane to move the cursor there, and scroll to zoom in and out of time;
- the overview along the bottom shows the whole log, the part the lanes show, and the
  cursor; click or drag it to move;
- **Play** (or Space) plays from the cursor at the chosen speed, **Start** goes back.

The cursor is the log's present: open tables show the operating point at it, as they do for
a vehicle streaming, and keep following while the log plays behind them. A channel is placed
on a table's axis by the quantity the log marks it with, or else when its name is a standard
PID's.

## With your AI

Ask, for example: "Connect to `tcp:127.0.0.1:35000?mode=normal`, list the modules, and read
the engine controller's trouble codes and readiness." Your AI uses these tools:

| Tool | Does |
|---|---|
| `connect_vehicle` | opens the channel. It must say `mode=normal`, because OBD-II requests are sent on the bus; a listen-only URI is refused with the form to use |
| `list_modules` | lists the modules that answer, with the names they report |
| `read_supported_pids`, `read_pids` | live values |
| `read_trouble_codes`, `read_freeze_frame` | codes and the conditions when one was set |
| `read_readiness` | readiness monitors |
| `read_vehicle_info` | VIN, calibration IDs, verification numbers, module name. With `vin: false` the VIN is never asked for |

Connecting is in the vehicle tier: with the suggested permissions your client asks you
first. The reads only ask the vehicle, so they are allowed.

On the virtual car, the engine controller answers like this:

```text
list_modules       7E8 ECM-EngineControl, 7E9 TCM-TransmisCtrl
read_pids          Engine speed 562.5 rpm, Coolant temp 88.0 °C, Throttle position 2.7 %
read_vehicle_info  calibration IDs 19GC4B, MOCK01
```

## From the command line

`patina identify` lists the modules on a CAN vehicle and the software each says it runs:

```sh
patina identify "slcan:COM5?mode=normal"
```

```text
7E8  ECM-EngineControl
     calibration IDs       19GC4B
```

It asks for the VIN only with `--vin`, so its output can be shared without it. A module may
answer OBD-II and still give no identification. The engine controller may then report that
module's calibration ID among its own.

## One connection

Only one program can hold an adapter, so the connection belongs to the Patina engine. If you
connect in the app, your AI uses that connection; if your AI connects, the app's scan tool
shows it. Requests from both take turns. To use another channel, disconnect first.

## Related

- [Clear trouble codes](clear-codes.md)
- [MCP tools](../reference/mcp-tools.md#vehicle-tier)
