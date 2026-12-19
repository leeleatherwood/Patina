# Crate map

This page tells you which crate, and which module in it, to open when you want to change
Patina. Each section lists a crate's purpose, its main modules and types, and the workspace
crates it depends on.

## How the crates layer

Patina is a Rust workspace. Every folder under `crates/` is a member, and so is every vendor
crate under `vendors/`. The crates form layers, and each layer uses only the ones below it:

1. **Core and data**: `patina-core` (frames, codec, units, evidence grades), `patina-defs`
   (definition files), `patina-session` (the shared session).
2. **Images and buses**: `patina-bus`, `patina-transport`, `patina-cal`, `patina-project`,
   `patina-flash`, `patina-obd`, `patina-log`.
3. **Simulation and analysis**: `patina-sim`, `patina-re`, `patina-virtual`, and
   `patina-vendor`, the one trait a vendor crate implements.
4. **Other tools' formats and vendor crates**: `patina-romraider`, `patina-tunerpro`, and
   `vendors/patina-nissan`.
5. **The engine and its front ends**: `patina-engine`, then `patina-gui`, `patina-bench` and
   `patina-cli`.

One rule holds everywhere: **code knows families; data knows members.** The core and generic
crates never name a specific engine, controller, transmission or vendor. Facts live in the
definition files under `defs/`. Behaviour that must run as code lives in a vendor crate such
as `patina-nissan`, and a definition selects it by name (`behavior = "nissan-legacy-ecm"`).
Each front end is a library whose `run` takes the vendor crates to build with; its binary is
two lines that pass the ones shipped in `vendors/`. A project with a vendor crate of its own
builds its own binary the same way, without changing Patina.

For the design behind these layers, see [How Patina fits together](../concepts/architecture.md)
and [Definitions and vendor crates](../concepts/definitions.md).

## patina-core

The types every other crate shares. It has no dependencies and knows nothing about any
particular controller.

- `can` — `CanFrame`.
- `codec` — `BitField`, `SignalSpec`, `MessageSpec` (with an optional CRC-8 byte, `crc8_j1850`)
  and `MessageSet`: decoding and encoding CAN messages bit by bit.
- `signal` — `Sig`, the canonical powertrain signals, each with its unit and, where it alone
  measures one, its quantity; and `SignalValues`.
- `quantity` — `Quantity` and `Unit`: the canonical units tables are stored in.
- `gear` — `GearCoding`, `GearState` and `GearReport` (true or virtual gears).
- `evidence` — `Evidence`, the grades M, O, I, D and W (parsed from the one letter).
- `hex` — bytes as hex text (`spaced` for reading, `compact` for writing down) and back (`parse`).
- `dtc` — trouble codes between their two bytes and their text ("P0455").
- `capitalized` — a message or a name as a sentence.

## patina-defs

Loads and checks the TOML definition files in `defs/`. A file's name is its id. Unknown keys
are errors, so typos fail loudly.

- `Library` — every definition loaded (`load`; `load_with` and `load_default` add a project's
  `defs/` over the library, `in_project` tells which came from it), looked up by id or name
  (`controller`, `engine`, `transmission`, `vehicle`, `patch`, `standard_table`,
  `message_set`), `describe_dtc`, and `cross_check` between them. Its maps are private, read
  through `tables()`, `controllers()`, `engines()`, `transmissions()`, `vehicles()`,
  `patches()`, `message_sets()`, `dtcs()`; `add` and `remove` change it.
- `schema` — `ControllerDef`, `EngineDef`, `TransmissionDef`, `VehicleDef` and their parts,
  one file each: `messages` (message sets), `controller`, `engine`, `transmission`, `vehicle`
  (a vehicle's `[sim]`: `VehicleSim`, `SimBus`, `SimNode`, `ObdAddress`); `mod.rs` holds what
  they share (evidence, provenance, the TOML parse).
- `calibration` — `CalibrationMap`, `MappedTable`, `StandardTable`, `Checksum`, `ImageId`:
  where tables live in an image and how they scale; `Import`, another tool's table that is a
  standard table (`[[table.import]]`).
- `flash` — `FlashDef`: a controller's `[flash]` section (method name, size, signature, the
  spans a write may change, checksums, method parameters).
- `patch` — `PatchDef` and `Edit`: one software version's byte edits.
- `dtc` — `DtcSet`: a file of `dtcs/`, trouble codes and what they mean.
- `edit` — `ControllerToml`: a controller definition's TOML edited in place, comments kept
  (name, calibration size and ID, each table's place, dropping a table or the checksums).
- `OwnDefinition` and `Library::with_own` — a definition that came with an image, used in
  place of the library's. A failure is a `TableError`, which names the calibration table at
  fault when it is one table's (`check_stock` in `patina-cal` fails the same way), so an
  importer can leave that table out and try again.
- `place` — where Patina works: `project` (the active project: `--project`, made the
  process's with `choose`, else `$PATINA_PROJECT`, else the nearest folder holding a
  `patina.toml` or sitting in `projects/`) and `state_dir` (its `.patina/`, or the per-user
  folder with none), and `image_dirs` (where images are kept: the active project's `images/`,
  then every project's). Every `.patina/` path goes through it.

Depends on: `patina-core`.
Tests: `tests/repo_defs.rs` loads and cross-checks every definition in the repository.

## patina-session

The shared session: one calibration draft, edited the same way by people, AI clients and
scripts. Every command is recorded as an event, and replaying the log rebuilds the exact state.

- `session` — `Session`: edits, proposals, notes and write plans. `prepare_image_write` binds a
  whole-image write to its SHA-256.
- `event` — `Event`, `EventKind`, `ImageWrite`, `DiagnosticAction`; `to_jsonl` / `from_jsonl`
  for the journal.
- `ops` — `Op`, the edit operations, and `Change`.
- `state` — `State`, `Proposal`, `WritePlan`: what replaying the events gives.
- `table` — `Table`, `Axis`, `Grid`, `Cells`.

It has no workspace dependencies.
Tests: `tests/session.rs`.

## patina-bus

A deterministic in-memory CAN bus for the simulator and tests.

- `VirtualBus` — frames sent by node, optionally traced.
- `candump_line` — a traced frame in candump's log format.

Depends on: `patina-core`.

## patina-log

Logs as ASAM MDF 4 files, written as they happen and read back. The scan tool,
`patina monitor --log` and the virtual car record with it, and log playback reads with it.

- `Writer` — CAN frames in the ASAM bus-logging layout (`CAN_DataFrame`, `CAN_RemoteFrame`)
  and groups of decoded signals, each signal with its unit and, when it has one, its quantity.
  Each channel group has a data group of its own. A group's records are kept in memory and
  appended every second of log time as a data block in a chain of data lists. The links and
  counts are updated only after the data is in the file, so the file is valid after every
  flush and a crash loses at most the last second.
- `Layout`, `Group`, `Signal` — what a log holds when it is created. `Writer::add_group` adds
  a signal group while it runs, for a message first seen later; its blocks are written at the
  end of the file and then linked in.
- `read_signals` — the numeric channels of a sorted MDF 4 file, each with its own sample times,
  its unit and the quantity its comment names. Through the `mf4-rs` crate (pinned), which does
  not read unsorted files such as CANedge loggers write.
- `mdf` — the MDF 4.10 blocks the writer uses, laid out with their links resolved.

Depends on: `patina-core`.

## patina-transport

Vehicle networks and the adapters that reach them. Tools talk to a channel trait for a
network family, never to a particular adapter. CAN channels open listen-only unless the URI
says `mode=normal`.

- `can`, `kline`, `j1850` — the channel traits `CanChannel`, `KLineChannel`, `J1850Channel`
  and their configurations. `CanChannel::now` is the clock a channel's timeouts count: the
  computer's for an adapter, the controller's emulated time for `lockstep:`.
- `network` — `Network` and `NetworkFamily`: what the wire is.
- `uri` — `ChannelUri`, an adapter and its settings in one string.
- `adapter` — `AdapterKind`, `AdapterStatus` and `Registry`. Planned adapters are listed but
  refuse to open. `Registry::family` says which network family a URI reaches: an adapter that
  opens more than one says per URI (`network_of`).
- `slcan` and `serial` — the SLCAN driver for a CANable; `slcan::Device`, the adapter's side
  of the protocol, which the served socket and the mock adapter run.
- `tcp` — SLCAN over a socket (`tcp:HOST:PORT`); with `?serve`, `SlcanServer` plays the
  adapter.
- `vpw` — J1850 VPW frames over a socket: `VpwClient` and `VpwServer`.
- `loopback` — `LoopbackBus`, channels wired to each other in memory.
- `mock_slcan` — a simulated CANable for driver tests.

Depends on: `patina-core`.
Tests: `tests/slcan_mock.rs`.

## patina-cal

Controller images and their calibration maps. It decodes an image to standard tables and
builds a new image from them, with checks.

- `Registry` — codecs and checksum algorithms by name. `decode`, `build` (round trip, values as
  shown, nothing else moved, checksums valid), `check_stock`, `fix_checksums`, `compose` (demo
  and test images) and `apply_patch` (a `PatchDef` on a stock image).
- `codec` — the `Codec` trait and the `Generic` codec.
- `checksum` — the `ChecksumAlgorithm` trait; `Sum`, `Xor`, `Crc32`.
- `identify` and `read_id` — which controller definitions an image fits; `checksum_holds`.
- `import` — what the interfaces that convert another tool's definitions share (RomRaider,
  TunerPro): axes, `MappedTable`, catalogue entries and spans, the checksums' TOML and order
  (`checksum_order`), `walk` for definition files, `FolderCache`; `import::expr`, other tools'
  scaling expressions turned into linear or reciprocal scalings; `import::units`, how both
  read units text: `infer` (one reading for every format: `Deg F` a temperature, `Time (ms)` a
  time, a rate such as `mph/s` a plain number) and `lambda_form` for an equivalence ratio.

A family whose layout needs code adds its codec or checksum to `Registry::new`, by the name
its definitions use.
Depends on: `patina-core`, `patina-defs`, `patina-session`.
Tests: `tests/demo.rs`, `tests/layouts.rs`, `tests/patch.rs`. `PATINA_BLESS=1 cargo test -p
patina-cal` regenerates `projects/demo/images/demo-ecm.bin`.

## patina-project

Tune projects: one folder per vehicle with a git repository underneath (gitoxide). Patina never
pushes.

- `Project` — `create`, `open`, `save` a version, `versions`, `compare`, `build`, `identify` an
  image, `set_definition`, variants (`new_variant`, `switch_variant`) and flash records
  (`record_flash`, kept on their own git ref). `start_from_read`: a project with one
  controller, from its image as read, in the slot its controller's kind names.
- `Manifest`, `StockRecord`, `Version`, `FlashRecord` (its `FlashResult`), `TableChange` — what
  a project stores.
- `session_id` / `split_id` — session table ids of the form `<slot>:<standard id>`.

Depends on: `patina-cal`, `patina-defs`, `patina-session`.
Tests: `tests/project.rs`.

## patina-flash

What **Flash › Read Vehicle** and **Write Vehicle** read and write through, and the core's
flash engine.

- `Interface` and `Interfaces` — an interface gives an image plus the definitions that could
  describe it (`Read`, `Candidate`, `Definition`). `hardware` wraps a transport adapter;
  `ImageFile` is a plain image file.
- `method` — reading and reflashing a controller over a `CanChannel`. Vendor crates supply a
  `Method` (its steps); `read_controller` and `flash_controller` enforce the checks: the
  confirmed SHA-256, the `[flash]` definition, a full backup before erasing, read-back after.
  `recover_controller` writes a controller a stopped write left in its boot loader (which
  refuses reads), the backup that write kept standing for it; refused while it answers reads.
  `read_memory` reads a few bytes with a method, whatever controller is there;
  `read_range` a long stretch in pieces, each checked, able to go on after a stop.
  Writing and recovering fail with a `FlashError`: `Untouched` (refused, or stopped before reprogramming began)
  or `Changed`. `Methods`, `identify`, `flashable`, `for_image`, `Progress`.

Depends on: `patina-cal`, `patina-core`, `patina-defs`, `patina-transport`.

## patina-romraider

RomRaider as an interface. It finds the RomRaider XML definition that identifies an image and
converts it into a controller definition and table catalogue that travel with the project.
It never writes into `defs/`.

- `convert` — `Definitions`, a folder of RomRaider definitions: `describe` one image,
  `convert` every ROM; `standards`, the RomRaider tables `[[table.import]]` in `defs/tables/`
  names as standard tables.
- `table` — one RomRaider table as a standard or vendor table: scaling, storage, axes.
- `checksum` — RomRaider's checksum names as Patina's checksums.
- `interface` — `RomRaider`, the Read / Write Vehicle interface.
- `xml` — the XML reader, with template inheritance.

Depends on: `patina-cal`, `patina-core`, `patina-defs`, `patina-flash`.
Tests: `tests/import.rs`.

## patina-tunerpro

TunerPro as an interface. An XDF fits an image when its size matches and every checksum it
names holds. Tables, constants and flags are converted; what cannot be represented is listed,
never guessed. It never writes into `defs/`.

- `xdf` — `Xdf`, one XDF definition (`load`, `parse`).
- `convert` — `Xdf::describe`: whether it fits an image, and the converted definition if it
  does (if not, a `Misfit`: why, and whether a checksum left to a plugin is the reason); `standards`, the XDF tables `[[table.import]]` in `defs/tables/` names as standard
  tables.
- `table` — one XDF table, constant or flag as a standard or vendor table, with its axes.
- `checksum` — XDF checksums as Patina's, including those TunerPro leaves to a plugin.
- `units` — numbers from axis labels and titles.
- `interface` — `Definitions`, a folder of XDFs each tried against an image (`describe`), and
  `TunerPro`, the Read / Write Vehicle interface.

Depends on: `patina-cal`, `patina-core`, `patina-defs`, `patina-flash`.
Tests: `tests/xdf.rs`.

## patina-sim

The generic powertrain simulator. Engine, gearbox and vehicle models are built from
definitions; controllers' bus behaviour comes from vendor crates. Time advances in 1 ms
steps and runs are reproducible.

- `controller` — the `EcmBehavior` and `TcuBehavior` traits, and `Behaviors`, the registry
  vendor crates fill (`register_ecm`, `register_tcu`).
- `sim` — `Simulation::build` from a `SimSetup`; `default_gear_report`.
- `engine`, `gearbox`, `vehicle` — `EngineModel`, `Gearbox` (its `Range`, from a selector
  letter with `Range::from_lever`), `Vehicle` (the one road load every simulation uses, with
  `FULL_BRAKE_MPS2` and `PARK_HOLD_MPS2`).
- `converter` — the torque converter every simulation uses, from the transmission
  definition's `[converter]`: `torque`, `lockup`, and `balance` (where an engine settles
  against it).
- `scenario` — scripted drives such as `launch_and_cruise`, summarized as a `RunSummary`.

Depends on: `patina-bus`, `patina-core`, `patina-defs`.

## patina-obd

An OBD-II client over any `CanChannel` (ISO-TP) or any `J1850Channel` (J1850 VPW). It knows
nothing about where the bus goes.

- `Obd` — `read_pid`, `supported_pids`, `freeze_frame`, `read_dtcs`, `clear_dtcs`,
  `vehicle_info` (`identity` to leave the VIN out), `engine_rpm`, `readiness`,
  `enter_session`, `read_did`; `Obd::j1850` for a J1850 link;
  `can_channel` lends the channel to a non-OBD exchange.
- `detect_modules`, `discover_modules`, `set_target` — several modules on one bus.
- `addressing` — `Addressing` (11-bit or 29-bit identifiers, or J1850) and `Module`: request
  and answer ids, J1850 headers; `OBD_FUNCTIONAL` and `J1850_FUNCTIONAL` are the broadcast
  addresses.
- `j1850` — requests on a J1850 link and their multi-frame answers.
- `error` — `Error`, `Result`.
- `isotp` — send and receive, with flow control (`send_with_flow`); `Listener` gathers answers
  from frames seen on a bus.
- `pid` — the standard PID catalogue (`lookup`), and what a PID measures (`quantity`): how a
  table axis that names its quantity finds the live reading that indexes it.
- `dtc` — `Dtc`, a code decoded from its two bytes (what it means: `patina_defs::Library::describe_dtc`).
- `readiness` — `Readiness`, the I/M monitors.
- `vendor` — the `VendorDiagnostics` trait and `VendorRegistry`: enhanced data from a vendor
  crate, keeping this crate vendor-free.

Depends on: `patina-core`, `patina-transport`.
Tests: `tests/j1850.rs`, `tests/loopback.rs`. Example: `wire`.

## patina-re

Deciphering an image that no definition describes, and running controller firmware on an
emulated board. Results say how they were found, so a definition built from them can carry
its evidence. This is the largest crate, and it is optimized even in dev builds.

`analysis` — reading an image:

- `arch` — `Arch` (SH-2, SH-2A, CPU32), `detect` from the reset vector, `decode` and
  `disassemble` per CPU; `Code32`, CPU32 code found by following it from the vectors, and the
  tables it looks up (`find_tables`: `LookupRoutine`, `TableUse`).
- `code` — literal-pool `references`, `call_sites` with the register values a call is given, and
  `tail_calls` (a `jmp @rn` to a routine, the caller's frame popped) the same way.
- `maps` — lookup routines, their argument conventions, and every table looked up with its
  axes (`find`).
- `checksum` — checksums that hold on an image, found from the stored values (`find`; `Found`,
  with `split` for a pair that leaves out the word where two 16-bit sums meet).
- `flow` — data flow through a routine (`trace`), `influence`, and the `Index` of RAM readers
  and writers (`writers`, `readers`).
- `xref` — cross-references to an address (`Xref`; `sh` for SH-2E, `Code32::walk` for CPU32).
- `can` — CAN identifier tables in an image and the message flows through the code
  (`message_flows`, `sent_signals`).
- `lookup` — one CPU32 table lookup decoded or evaluated by running the firmware.
- `port` — carrying tables from one image to a related one (`port`, `regions_of`).

`sh` — the SH-2 / SH-2E decoder (the module itself); `Cpu::Sh2a` adds the SH-2A's
instructions. `ONCHIP_BASE`: where the family's on-chip RAM and registers begin.

- `sh::emu` — SH-2 / SH-2E / SH-2A interpreter (`Machine`); hardware plugs in as `Device`s on
  the emulated clock, raises `Irq`s and starts `Transfer`s (DMA) the machine carries out on
  its bus; `pin_byte` holds RAM bits for a run.
- `sh::sh7058::chip` — SH7058 peripherals: `Sh7058`, the `Io` register file, `Timer16`,
  the DMA controller (`dmac`), the watchdog (`wdt`, both modes), `Hcan`, clock-synchronous serial `SyncSerialDevice`s such as `Eeprom25`, `ShiftRegister`, `Repeater` and `Responder`, `AnalogMux`.
- `sh::sh7058::flash` — the SH7058's on-chip flash controller (`FlashCtl`), for reflashing
  through a boot loader.
- `sh::sh7058::board` — a whole SH7058 image run from reset on its `Board` (`Sim`,
  `Watchdog`, `CPU_HZ`).

`cpu32` — the Motorola CPU32 decoder (the module itself), its `tbl*` table lookups included;
`ADDR_MASK`, its 24 address lines.

- `cpu32::emu` — the CPU32 interpreter (`Machine`), with exception frames and interrupts.
- `cpu32::mc68336` — MC68336 peripherals (`Mc68336`), the J1850 data link (`Dlc`), external
  chips as `Registers`, QSPI peripherals as `QspiDevice`s.
- `cpu32::tpu` — TPU time functions by `Kind`; which function number is which is data.
- `cpu32::board` — a CPU32 board as data (`Board32`) and the rig built from it (`Rig32`),
  `TransmissionIo`, `Frequency`.
- `cpu32::crank` — a crank wheel seen through a CPU32 board's decoder (`Crank`, `CamSpec`,
  `PositionSpi`, `Firing`).

`mem` (crate-private) — the memory both `Machine`s embed: RAM, the flat on-chip area, holds.

`plant` — the machine a controller drives:

- `engine` — the digital engine a controller runs: `Engine`, `EngineSpec`, `Wheel`, `Sensor`,
  `Controls` (`Controls::warm`), `ThrottleMotor`, `CamPhaser`, `ValveLift`, `Catalyst`, `Evap`. It reads and
  drives the controller's chip through `ChipView` and `EngineIo` (`io.rs`; the SH7058 implements
  them; a CPU32 board, whose own crank decoder makes the teeth, uses `Engine::detached`). One
  file per part: `spec`, `wheel`, `sensors`, `actuators`, `air`, `fuel`, `combustion`, `evap`,
  `catalyst`, `battery`.
- `actuator` — a serial throttle module as data (`SerialThrottle`, `ThrottleLink`).
- `drivetrain` — the solenoid-selected gear behind the simulator's converter and road load
  (`Drivetrain`).

Top level:

- `rig` — `Rig`: board, engine wiring and software needs from a controller definition's
  `[sim]`; `identify` / `for_image` by signature, `find_image` (an image by its software, from the
  projects' `images/`), `start`, `start32`; `EcuState`,
  the kept EEPROM and RAM; `Faults`; `Chip`, the chips with an emulator (`[sim] cpu`), which
  the runners dispatch on.
- `board` — a controller image on its emulated board, whichever chip: `Target` (what the
  bring-up report reads, with `Frame`, `Wire`, `Region`), `Board` (an SH7058 `Sim` or an
  MC68336 `Rig32`, run by the virtual car and the simulation sessions alike; its analog
  inputs read and set, with the multiplexer's positions and the looped inputs) and `driven`.
- `bringup` — what an image is missing from its board: `observe` (spin loops, vectors,
  unmodelled registers, watchdog gaps), `ask_codes`, `trace`, for any `Target`.

Depends on: `patina-core`, `patina-defs`, `patina-sim`.
Tests: `tests/sh2a.rs`, `tests/emu.rs`, `tests/cpu32.rs`, `tests/discover.rs`, `tests/rig.rs`,
`tests/bringup.rs`, `tests/p59.rs`. Tests that need a real image find it by its software in
the projects' `images/` folders (`rig::find_image`) and are skipped without one. Example:
`cpu32_boot`.

## patina-virtual

The virtual car's runtime: a controller image on its rig, with its vehicle's other
controllers on the same buses. Patina reaches it only through its diagnostic connector, as
it would reach a real car.

- `car` — `Car` runs an image on its own thread, paced to wall-clock time (10 ms slices,
  1 ms while a tester talks on its wire)
  (`Car::start_unpaced` for as fast as the emulator goes); `Snapshot`, the flight recorder
  (`Record`, `recording_csv`), a log of the car (`Car::log_to`: its records, named RAM and
  every bus frame, as MDF 4 through `patina-log`) and `UnpacedCar`, the same car run by a script on
  the caller's thread. In files: `runner` (the car's thread and its commands), `view` (the
  inside view: `Snapshot`, `Power`, `GearboxView`, CAN statistics), `report` (the recorder,
  the log, captures, `recording_csv`, `snapshot_json`).
- `vehicle` — a vehicle definition's `[sim]` made into `Bus`es of `Node`s. In files: `bus`
  (`Bus`, every frame to every member but its sender; `Bus::tap` keeps every frame for a log),
  `build` (`build`, `build_with`, `vehicles_for`), `nodes` (the `Node` trait,
  `DrivetrainState`; `nodes/transmission`: `TransmissionNode`; `nodes/replay`: `ReplayNode`).
- `session` — `Session`, an image driven run by run with `Inputs`, a `Schedule` and `Probes`,
  asked over OBD, copied whole with `fork`.
- `check` — technician checks (`run`) with limits from the controller definition (`Limits`).
- `lockstep` — `Lockstep`, the controller alone on its wire, where emulated time passes only
  while the tester waits and is the channel's clock; opened as `lockstep:` for reading and
  reflashing.
- `pidmap` — `map`: each OBD-II mode 01 PID's RAM variable and scale (`PidMap`), found by
  asking the image on its rig with variables held.
- `inputmap` — `map`: what the controller reads on each analog input (`InputMap`): each set
  low and high, on a fresh controller, and the PIDs that follow it read across its range.
- `channel` — a running car's connector in process: `CarCan`, `CarJ1850`.
- `responder` — `ObdResponder`, OBD-II answers for a node that runs no firmware.
- `SimChannel` — a `Car` as a `CanChannel`, opened as `sim:`; an image whose diagnostic link is
  J1850 VPW opens on it instead, once its controller is on the bus.

Depends on: `patina-core`, `patina-defs`, `patina-obd`, `patina-re`, `patina-sim`,
`patina-transport`.
Tests: `tests/session.rs`, `tests/vehicle.rs`, `tests/check.rs`, `tests/cpu32_car.rs`,
`tests/eight_hp.rs`. Examples: `drive` (a command line over `Session`), `reflash`, `scan`, `live`.

## patina-vendor

The one interface a vendor crate implements, so a program registers each vendor in one place.

- `Vendor` — a vendor crate's contribution: `behaviors` (its simulated controllers), `flash`
  (its flash methods), `diagnostics` (its enhanced diagnostics, if any).
- `behaviors`, `flash_methods` — every listed vendor's behaviours or flash methods together.
- `install`, `installed` — the program's vendor list, set once, for what can reach it only
  through the process (a channel opened by URI, such as `drive:`).

Depends on: `patina-flash`, `patina-obd`, `patina-sim`.

## patina-nissan

In `vendors/`. The first vendor crate: Nissan behaviour that cannot be data. Message layouts, gear codings,
timeouts and trouble codes still come from the definitions.

- `ecm` — `LegacyEcm`, the simulated `nissan-legacy-ecm` behaviour.
- `tcu` — `LegacyTcu`, the simulated `nissan-legacy-tcu` behaviour.
- `codes` — shared helpers for that protocol's messages.
- `consult` — Nissan enhanced diagnostics as a `VendorDiagnostics` provider (`diagnostics()`).
- `ncs` — `Ncs`, the `nissan-ncs-can` flash method: reading and reprogramming through the
  controller's CAN boot loader, with its block coding and CRC-16.
- `Nissan` — the crate as a `Vendor`, the value a program's vendor list holds.

Depends on: `patina-core`, `patina-defs`, `patina-flash`, `patina-obd`, `patina-sim`,
`patina-transport`, `patina-vendor`.
Tests: `tests/scenarios.rs` (end-to-end simulated drives), `tests/ncs_rom.rs` (the flash
method checked against a real ECM image, skipped without one). Examples: `scan22`
(mode-22 identifiers on the emulated ECM), `services` (which services it answers).

## patina-engine

The engine process. It owns the session and its journal, the definitions and the diagnostic
connection to a vehicle. Every front end, AI clients included, is its client.

- `Engine` — the engine itself; `options::Options` opens one from command-line flags, with
  the program's vendors registered (`Options::open`); `options::Args` reads a program's
  arguments for every front end.
- `tools` — the MCP tool catalogue: `all`, `list`, `call`, and `Tier` (observe, analyze,
  draft, vehicle, write), which sets each tool's read-only and destructive hints. One file per
  group: `session`, `image`, `project`, `diagnostics`.
- `mcp` — the Model Context Protocol, independent of transport (`Connection`, `handle`).
- `http` — the HTTP server on 127.0.0.1: `/mcp`, the `/events` stream, `/health`.
- `bridge` — `patina mcp`: a stdio server that relays to the engine at a port, opening a new
  session when that engine restarts and starting one when given the means (`run`'s `start`).
- `args` — what the tools share in reading arguments: `parse`, `Addr` (a number or hex text,
  with checked `u32` / `u16` / `u8`), `hex`, `round`, the address and image schemas.
- `diag` — the shared diagnostic connection (`Engine::diagnostics`), with
  `register_adapter` and `register_vendor`; it starts with `host::registry()`.
- `host` — what every program hosting the engine offers: `adapters` (the virtual vehicle
  `sim:`, `lockstep:`, the simulated drive `drive:`), `registry`, and `interfaces` (Read and
  Write Vehicle: lockstep, RomRaider, TunerPro).
- `drive` — a `patina-sim` drive as a listen-only CAN channel (`drive:jr913e`), with the
  installed vendors' behaviours.
- `flash` — reading and writing controllers over that connection (`Engine::flash`), with the
  core's flash engine; the connection is busy meanwhile. `Flash::backup_for` names a version's
  backup; `record` is a tune project's record of a write (none when nothing was changed).
- `discover` and `discover32` — the image-analysis tools, routed by CPU (`arch_of`); SH-2-only
  tools refuse CPU32 images (`sh_only`).
- `pidmap` — `map_obd_pids` and `map_analog_inputs`, the tools over `patina_virtual::pidmap`
  and `patina_virtual::inputmap` on the car the image runs in.
- `project` — `OpenProject`, a tune project worked on through the session (versions, variants,
  builds, flash history; the desktop app keeps one open), and the tools `list_versions`,
  `save_version`, `restore_version`, `create_variant`, `switch_variant`.
- `sim_session` and `sim_board` — simulation sessions over MCP (`SIM_TOOLS`): the vehicle
  session for SH7058 images, the board runner (`Boards`) for CPU32 rigs and bare chips;
  `sim_session::Sims`, owned by the `Engine`, keeps both (one name space, `MAX_SESSIONS`).
  Each tool checks its arguments, then calls the session's runner through the `SimRunner`
  trait (`BoardRunner`, `VehicleRunner`).

Depends on: `patina-cal`, `patina-core`, `patina-defs`, `patina-flash`, `patina-obd`,
`patina-project`, `patina-re`, `patina-romraider`, `patina-session`, `patina-sim`,
`patina-transport`, `patina-tunerpro`, `patina-vendor`, `patina-virtual`.
Tests: `tests/engine.rs`, `tests/diagnostics.rs`, `tests/flash.rs` (a fake controller),
`tests/sim_session.rs`, `tests/pidmap.rs`, `tests/lookups.rs`, `tests/find_references.rs`,
`tests/discover_cpu32.rs`, `tests/bringup.rs`, `tests/j1850_car.rs`.

## patina-gui

The desktop app (eframe and egui, with egui_dock). It hosts an engine in its own process and
serves MCP on port 7878 unless started with `--no-mcp`. It is built for tuning by hand. A
library: `patina_gui::run(vendors)`; `main.rs` passes the vendors shipped with Patina.

- `app` — the main window: `App` and its setup. Its parts, under `app/`: `update.rs` (the
  frame loop, readings, log playback), `actions.rs` (the person's and the project's actions),
  `open.rs` (opening projects, tables, logs, the scan tool), `bars.rs` (menu and status bars),
  `panels.rs` (calibration tree, properties, history), `versions.rs` (the project section:
  variant, save, versions), `dialogs.rs` (save, build, new variant, shortcuts, about),
  `tabs.rs` (the dock's tab viewer, the table toolbar, the live readings strip).
- `app/scan.rs` — the OBD-II scan tool tab, a client of the engine's diagnostic connection;
  it records logs with `patina-log`. `app/scan/poller.rs` is its background poller.
- `app/log.rs` — the log tab: an MDF 4 (or older CSV) log played back, its cursor the
  operating point.
- `app/pages.rs` — pages: named layouts of tabs, saved in the project's state folder.
- `app/flash.rs` — **Flash › Read Vehicle** and **Write Vehicle**.
- `grid` — the table grid editor; it scales to fill its area and draws the operating point.
- `gauge` — big-number tiles for live readings (the scan tool, the strip above a table).
- `surface` — the 3D surface for 2-D tables and the graph for 1-D ones.
- `model` — view state copied from the session; live readings by quantity, with what follows
  from them (`derive`: air mass per cylinder from air flow and engine speed), and the operating
  point on a table (`operating_point`).
- `theme` — palette and fonts.

Depends on: `patina-cal`, `patina-defs`, `patina-engine`, `patina-flash`, `patina-log`,
`patina-obd`, `patina-project`, `patina-romraider`, `patina-session`, `patina-transport`, `patina-tunerpro`,
`patina-vendor`, `patina-virtual`; its binary on `patina-nissan`.

## patina-bench

The virtual car as a program. It opens an image, finds its rig and vehicle, and runs it in
real time. Patina reaches the car only through its diagnostic wire. A library:
`patina_bench::run(vendors)`; `main.rs` passes the vendors shipped with Patina.

- `app` — the window: one section per module on the bench (key, starter, pedal, selector,
  conditions, plugging nodes in and out) and the simulator's inside view.
- `wire` — the car's diagnostic wire, a channel picked by URI (`tcp:`, `vpw:` or a real
  adapter).
- `mcp` — the bench's own MCP endpoint (`--mcp PORT`, off by default): `status`,
  `set_controls`, `read_recording`, `record_log`, `save_state`, `run_checks`.

Flags include `--wire`, `--vehicle`, `--gear-report`, `--rig`, `--state`, `--headless` and `--check`.
Depends on: `patina-core`, `patina-defs`, `patina-obd`, `patina-re`, `patina-sim`,
`patina-transport`, `patina-vendor`, `patina-virtual`; its binary on `patina-nissan`.

## patina-cli

The `patina` command, as a library: `patina_cli::run(vendors)`; `main.rs` passes the vendors
shipped with Patina, installed for the process (`patina_vendor::install`). Its adapters and
interfaces are the engine's (`patina_engine::host`). `flash read` / `memory` / `write` / `recover`
run the core flash engine.

- `lib.rs` — `run`: the help text and the dispatch to the subcommands.
- `commands` — one file per subcommand or group: `read_write` (`read`, `write`), `patch`,
  `flash` (`read`, `memory`, `write`, `recover`), `identify`, `monitor`, `sim`, `defs`, `info` (`interfaces`,
  `permissions`, `ports`, `adapters`, `networks`).
- `monitor` — watch a CAN channel and decode what the definitions describe; log it as
  MDF 4 (`patina-log`) or candump.
- `serve` — `patina engine` and `patina mcp`.
- `defs_check` — what `patina defs` checks beyond loading: names this build must have
  (behaviours, codecs, checksum algorithms, flash methods), checksum settings,
  `[flash.params]`, every controller's and vehicle's `[sim]` loaded without running.
- `docs` — renders this site's generated reference pages from the code. `cargo test -p
  patina-cli` fails when one is out of date; `PATINA_BLESS=1 cargo test -p patina-cli docs`
  writes them again.

Depends on: `patina-bus`, `patina-cal`, `patina-core`, `patina-defs`, `patina-engine`,
`patina-flash`, `patina-log`, `patina-obd`, `patina-project`, `patina-re`, `patina-romraider`, `patina-sim`,
`patina-transport`, `patina-tunerpro`, `patina-vendor`, `patina-virtual`; its binary on
`patina-nissan`.
For every command and flag, see [Command line](../reference/command-line.md).
