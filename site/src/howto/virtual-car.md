# Run the virtual car

**Status:** Works with your own image of a supported controller

The virtual car runs a controller's own software on an emulated board, turning a simulated
engine, in real time. You drive it from its window, and Patina reaches it over its
diagnostic connector exactly as it would reach a real vehicle. See
[The simulator and the virtual car](../concepts/simulator.md) for what is real in it and what
is modelled.

## Before you start

- An image of a supported controller: today a Nissan VK56DE engine controller with software
  9GC4B, or a GM P59 with operating system 12587603. Patina recognises it by its software;
  it does not include these images.
- The virtual car program, built from the repository folder:

  ```sh
  cargo install --locked --path crates/patina-bench
  ```

  Always use a release build like this one. A debug build cannot keep up with real time, and
  the time it loses changes anything that depends on timing.

## Start the car

```sh
patina-bench 9GC4B.bin
```

Without an image, a file dialog asks for one. Patina identifies the image, builds the board,
the engine and the rest of the vehicle from its definitions.

The window's left side has one section per module on the bus. For the engine controller:

| Section | What you control |
|---|---|
| **KEY AND STARTER** | **Turn key on** / **Turn key off**, **Crank (hold)**, **Start engine** (cranks until it runs) |
| **PEDAL AND LOAD** | the accelerator and the engine load |
| **CONDITIONS** | what the sensors report: coolant and intake temperature, battery, barometric pressure… **Defaults (warm)** resets them |
| **SELECTOR AND BRAKE** or **GEARBOX** | the transmission: selector position and brake, and for a transmission the engine controller shifts itself, its gear, solenoids and converter clutch |

The rest of the window is the inside view: engine speed, throttle, each cylinder's injection
and spark, the output pins, named values in the controller's memory, and every message on
each bus. You can unplug a module from its bus to see how the others react.

## Connect Patina to it

The car serves its diagnostic connector on a local socket. **DIAGNOSTIC WIRE** in its window
shows the address. Connect to it as to an adapter on a real vehicle:

- in the desktop app's scan tool, choose **Channel URI** and enter
  `tcp:127.0.0.1:35000?mode=normal` (a GM P59: `vpw:127.0.0.1:35000?mode=normal`);
- from your AI: `connect_vehicle` with the same URI;
- from the command line: `patina monitor tcp:127.0.0.1:35000`.

Patina sees only what a real diagnostic connection shows. To put the car's controller on a
real bus instead, through a CANable: `patina-bench IMAGE --wire "slcan:COM5?mode=normal"`.

One car serves one port. To run two cars at once, give the second its own:
`--wire "tcp:127.0.0.1:35001?serve&mode=normal"`.

## The car's memory

Like a real controller, the virtual one keeps its memory between runs: learned values,
stored codes and counters carry over to the next drive. It is kept in
`.patina/ecus/IMAGE_FILE_NAME` in the [active project](../concepts/projects.md) (give
`--project FOLDER` to choose it), and **Save the car's state now** writes it at once.

- `--state none` starts fresh and keeps nothing.
- `--state FOLDER` keeps it somewhere else.

When a symptom appears, run the same thing on a fresh state. If it goes away, the cause is
in the car's history, not in the software. And while a car shows a fault, do not close it:
its memory is the evidence. Save its state first.

## Record a drive

**Record a log** writes the car to an MDF 4 log (`.mf4`) in `.patina/captures/` until
**Stop recording**: every frame on its buses, its values every 100 ms of emulated time (engine
speed, throttle plate and motor duty, pedal, load, coolant, brake, gear, road speed) and the
controller's named RAM values. Open it in Patina with **File › Open log…**: tables show where
the engine was as the log plays, as they do for a live vehicle. See
[Play back a log](scan-vehicle.md#play-back-a-log). asammdf and python-can read it too.

Over the bench's MCP endpoint, an AI records with `record_log`.

## Run without a window

| Option | Does |
|---|---|
| `--headless SECS` | runs for SECS seconds and prints what the car does |
| `--start` | cranks the engine at power-up until it runs |
| `--check` | runs the technician checks as fast as the emulator goes, and prints them |
| `--vehicle ID` | puts the controller in another vehicle definition; `none` runs it alone |
| `--gear-report R` | how the vehicle's transmissions report gears: `true`, or `virtual:N` (capped at N); for example true gears to an engine controller reflashed to take eight |
| `--mcp PORT` | serves the car's own MCP endpoint on `127.0.0.1:PORT`, so an AI can drive it: the driver's seat, the inside view, recording a log, saving its state and the technician checks |

The technician checks are the ones a mechanic would make: `start`, `idle`, `free_rev`,
`stall`, `pull`, `diagnostics` and `no_pending_codes`. Pick some with `--check=`:

```sh
patina-bench 9GC4B.bin --check=start,idle,free_rev,stall
```

```text
Nissan ECM, VK56DE (2011 Armada) in 2011 Nissan Armada, VK56DE, 5-speed automatic: 4 passed, 0 failed, 0 measured, 0 skipped (41 s emulated)
  PASS  start             running at 707 rpm
  PASS  idle              678 rpm (range 662–699, σ 10), plate 3.2 %  [limit 500–800 rpm]
  PASS  free_rev          up to 6181 rpm, plate up to 88 %, back to 666 rpm  [limit at least 5000 rpm]
  PASS  stall             2561 rpm against the brake  [limit 2200–2900 rpm]
```

## If it goes wrong

| What you see | What to do |
|---|---|
| `Only one usage of each socket address … is normally permitted` | Another car, or another program, already uses port 35000. Close it, or start this one with its own `--wire` port |
| **Which rig does this image run on?** | No definition recognises the image's software. Choose a rig only if you know the image is for that board |
| The car runs slower than real time | Use a release build, and close other heavy programs |

## Related

- [Read live data and trouble codes](scan-vehicle.md)
- [Reflash a controller (simulator only)](reflash.md)
