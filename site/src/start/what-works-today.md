# What works today

What you can do with Patina now, what has only been tried against simulated controllers, and
what is planned. Patina is early software: read this before you rely on it.

> [!CAUTION]
> Patina has never written to a real controller. Every reflash over a vehicle bus has been run
> only against simulated controllers; one real controller has been read (below).

| Status | Meaning |
|---|---|
| **Works** | used on real files or hardware |
| **Simulator only** | works against Patina's simulated controllers or adapters, never tried on real hardware |
| **Planned** | designed, not built |

## Tuning

| Feature | Status | Notes |
|---|---|---|
| Start a tune project from an image file | Works | Through Patina's own definitions, or another tool's (below) |
| Read GM P01 / P59 images with TunerPro XDF definitions | Works | Tried on real stock images: a 2004 LQ4 image gives 365 tables, every checksum holds, and the stock version writes back byte for byte |
| Read Nissan images with RomRaider definitions | Works | Tried on test images only, not yet on a real one |
| Edit tables in the desktop app: grid, 3D surface, history, undo | Works | |
| Arrange tables, the scan tool and logs in pages that come back with the project | Works | See [Edit tables](../howto/edit-tables.md#arrange-your-work-in-pages) |
| Save versions, compare, restore, keep variants | Works | |
| Build an image from a version, with every check | Works | Written to a file for another tool to flash |
| Apply a patch definition to an image file | Works | One patch exists; its result has never been flashed |
| Read or write a controller over its bus from **Flash › Read Vehicle** / **Write Vehicle** | Simulator only | Over a CANable or the virtual car's wire, for a controller with a flash method. See [Reflash a controller](../howto/reflash.md) |
| Change tables while the engine runs (live tuning) | Planned | |

## Working with an AI

| Feature | Status | Notes |
|---|---|---|
| Connect Claude Code, VS Code or Claude Desktop over MCP | Works | See [Connect your AI client](../tutorials/connect-ai.md) |
| Read and edit tables, with a reason on every edit, shown live in the desktop app | Works | |
| List, save and restore versions, and make and switch variants | Works over MCP | The desktop app lists a version or variant the AI made only once the project is opened again |
| Propose edits for a person to accept, notes, pointing the app at a table | Works over MCP | The desktop app does not show proposals, notes or the AI's focus yet |
| Analyse an image no definition describes (tables, checksums, code, CAN messages) | Works | Tried on real Nissan and GM images. The code tools read SH-2, SH-2A and CPU32 images; the CAN tools read SH-2 images only |
| Plan and run a write to a controller (`prepare_write`, `write_controller`) | Simulator only | The plan is shown for approval, and the write runs only if it matches |

## Vehicles, buses and diagnostics

| Feature | Status | Notes |
|---|---|---|
| Watch and decode a CAN bus with a CANable, and record it as an MDF 4 or candump log | Simulator only | One real vehicle's bus has been logged with a CANable 2.0, key on and engine off, as a candump log. Its stock firmware cannot listen only. See [Monitor a CAN bus](../howto/monitor-can.md) |
| OBD-II scan tool: live data, trouble codes, freeze frame, readiness, vehicle information | Simulator only | Against the virtual car and a simulated controller over CAN, and a virtual GM P59 over J1850 VPW. See [Read live data and trouble codes](../howto/scan-vehicle.md) |
| Record the scan tool's live data as an MDF 4 log | Simulator only | Other tools read the file: asammdf, CANape, python-can |
| Play back a log in the desktop app, with open tables showing where the engine was | Simulator only | Tried on logs of simulated vehicles, not yet on a real vehicle's. See [Play back a log](../howto/scan-vehicle.md#play-back-a-log) |
| Nissan enhanced diagnostic data | Simulator only | About 196 values are read; one is named so far |
| Clear trouble codes | Simulator only | |
| Read and reflash a controller through its own boot loader (`patina flash`, the `read_controller` tool) | Simulator only | One method, for one Nissan engine controller, run against its emulated board. Its read has also taken a real controller's whole image, through `patina flash memory` (next row). See [Reflash a controller](../howto/reflash.md) |
| List a vehicle's modules and their software (`patina identify`), and read an unknown controller's memory (`patina flash memory`, the `read_memory` tool) | Works | On one real vehicle, a 2011 Infiniti QX56: its modules listed, and its engine controller (an SH7059) read in full, 1.5 MB with every checksum holding. Its transmission controller refuses the read. Also run against the emulated 9GC4B |
| K-line, J1850 and J2534 hardware adapters | Planned | J1850 works only on a simulated wire |

## Simulation

| Feature | Status | Notes |
|---|---|---|
| Simulated drive of an engine controller and a transmission controller, with Patina's own behaviour models | Works | `patina sim`; see [Watch two controllers talk](../tutorials/simulator.md) |
| Run a controller's own software on an emulated board, turning a simulated engine ([the virtual car](../howto/virtual-car.md)) | Works | Needs an image of a supported controller: today a Nissan VK56DE engine controller (software 9GC4B) and a GM P59 (operating system 12587603). A real 2011 QX56's VK56VD engine controller (software 11LS2E), read from the truck, starts, idles and drives in its virtual car (through its seven gears, full pedal and a hard stop) with its VVEL valve lift and no stored trouble code |
| Record a drive of the virtual car as an MDF 4 log: every bus frame, its values, the controller's named RAM | Works | See [Run the virtual car](../howto/virtual-car.md#record-a-drive) |
| Boot a transmission controller's own software on its emulated chip | Simulator only | One so far: a Subaru 5EAT controller (Denso, SH7058S, 2014 Tribeca) reaches its main loop and sends nothing yet. See [Subaru 5EAT TCU](../kb/subaru-5eat-tcu.md) |
| Simulation sessions over MCP (`sim_` tools): run a controller step by step, with checkpoints, memory probes and diagnostic requests | Works | SH7058 images in their vehicle; CPU32 images, with the transmission they shift, and bare chips on their board. See [Bring up a controller](../howto/bring-up.md) |
| Plan which controller to change for a drivetrain swap (the integration planner) | Planned | |

For the hardware Patina has definitions for, see [Known hardware](../reference/known-hardware.md).
