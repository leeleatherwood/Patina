# Bring up a controller in the simulator

**Status:** Works for SH7058 and MC68336 boards; written from the bring-ups done so far

How to get a controller's own software running on an emulated board, turning a simulated
engine, well enough to test tuning and swaps against it. This is expert work, usually done by
an AI with Patina's analysis and simulation tools, and it takes many sessions. This guide gives
the order that has worked, a test that ends each phase, and the causes found for the symptoms
seen so far.

Patina emulates two chips today: the Renesas SH7058 (SH-2E) and the Motorola MC68336
(CPU32). A controller on another chip needs that chip emulated first. The analysis tools also
read SH-2A code, which has no board yet.

## What you build

A controller's simulation lives in its definition, in a `[sim]` section: the chip, the board
around it (external chips, sensors, wiring to the engine), and the software versions it runs,
each recognised by bytes in the image. The engine's mechanics go in the engine definition's
`[sim]`. Every value carries an [evidence grade](../concepts/evidence-grades.md). What had to
be invented is graded [I] and kept as small as possible. What was seen by running the image in
the emulator is weaker evidence than what was seen on a vehicle, and is marked so.

## Ground rules

- **Suspect the model before the controller.** The controller's software is a shipped product.
  The simulation is new. So far, every time the controller seemed to do something strange, the
  simulation was at fault.
- **Read the controller's own figures.** It computes air per cylinder, fuel, spark, gear and
  speed, and it learns corrections. A learned correction far from neutral says how wrong the
  model is, and in which direction.
- **Model the device; don't hold memory.** Holding a memory value gets past a device that isn't
  modelled, but holds fight the software's own memory self-test and plausibility checks.
  Replace each hold with the device it stands in for as soon as the device is known. If a hold
  must stay, list the stores of the software's RAM self-test in its software's `ram_test`.
  Those stores pass the hold, so the test sees memory behave as memory.
- **Absent hardware degrades; it does not crash.** A chip that never answers or an actuator
  module that never replies makes the software quietly ignore inputs, cut fuel or hold a gear.
  When something does nothing, look first for what it asked the board and did not get.
- **Name a variable by two routes.** A memory address named from one routine is a guess.
  Confirm it a second way: an OBD-II PID that reports it, a sweep that moves it, or a second
  reader.
- **Self-tests are passed by holding state, never by changing the image.**
- **Every finding becomes data and a test.** Board wiring goes in the controller's `[sim]`,
  engine figures in the engine definition, and each fix gets a test that fails without it.
  Nothing lives only in a probe script.

## The phases

Each phase has an exit test. Don't start a phase until the previous one's test holds: a fault
two phases back looks like a new fault here.

| # | Phase | Exit test | What to look at |
|---|---|---|---|
| 0 | **Identify the image** | the reset path decodes cleanly, and the chip and its memory map are in the definition | the CPU and its exact variant, vector table, memory and chip-select map, software IDs (the `match` that recognises the image), checksums |
| 1 | **Boot without an engine** | it reaches its task loop and stays up for a minute of emulated time, with no reset | every peripheral register it sets up (timer functions, A/D queues, serial links, interrupt priorities); what it waits on: a watchdog, a memory marker, the ignition voltage, the key input |
| 2 | **Clock** | periodic messages go out at their period, and engine speed reads what the model turns | fit the clocks to something whose period is known: a 10 ms CAN message, a task tick, speed constants that only work out at one frequency |
| 3 | **Crank and cam** | the sync flag sets, PID `0C` reads the model's speed, and no cam or crank code is pending | wheel teeth, gaps and tooth widths; which cam edges, and where; a position chip on a serial bus; where cylinder 1 is |
| 4 | **Sensors** | every sensor PID reads what the model gives, across its range | move one input at a time and see what follows; read back the curve the software uses; multiplexed inputs; reference voltages and pull-ups; the battery voltage |
| 5 | **Outputs** | fuel and spark land on the right cylinder, in firing order, at sensible angles | each output pin against crank angle: injectors, coils, throttle motor or idle valve, cam phasers, relays, transmission solenoids |
| 6 | **What stops it running** | it cranks, starts and idles on its own fuel and spark, with no hold a device could replace | immobilizer or theft deterrent state; fault checks that cut fuel; self-tests; a companion chip's "ready" bit; an actuator module that never answers; the start phase's conditions |
| 7 | **Fit the engine model** | steady idle at the controller's target, fuel trims near neutral, pedal steps from idle to full drive off without a stall | the controller's own volumetric efficiency, injector constants, port fuel film, best spark; the idle air it commands against what the model needs |
| 8 | **Pending codes** | no pending codes after a few minutes of warm idle | for each code: the test that sets it, the inputs the test reads, and what the board must answer |
| 9 | **Communications** | every PID answers, no lost-communication codes, and the other modules' messages arrive at their periods | diagnostic frame timing and the transmitter's completion; flow control; the messages the controller expects from other modules |
| 10 | **Transmission** | it shifts through every gear at its tables' points and sets no transmission code in a drive | solenoids against gears, the range switch, speed sensors, the converter clutch; the torque messages between controllers |
| 11 | **Drive cycle and kept state** | the readiness monitors complete, the after-run finishes, and the next key cycle starts from its result | each monitor's enable conditions; power kept through the after-run; memory saved between drives |
| 12 | **Lock it in** | every finding is data in the definitions, with its grade, and a test that fails without it | board and wiring in the controller's `[sim]`; mechanics in the engine, transmission and vehicle definitions |

Once it runs, it can also be reflashed through its own boot loader, if a flash method exists
for it: see [Bringing up reflashing](#bringing-up-reflashing).

## Phase notes

Details that cost time in earlier bring-ups, by phase.

- **Phase 1.** The capture channel set for both edges with a high interrupt priority is usually the
  crank.
- **Phase 1.** A controlled reset shortly after start is usually the controller finding the
  ignition off: an analog channel reading 0 V.
- **Phase 1.** Mask-programmed coprocessors, such as a time processor unit, number their functions
  differently from mask to mask. Read what each channel does from its parameters, not from
  the generic manual's table. In Patina, which number is which function is board data.
- **Phase 2.** A PLL register value that gives no sensible frequency means the board's crystal sets
  the clock, not the register. Fit the clock instead.
- **Phase 3.** Some boards have a crank position chip on a serial bus. It answers the tooth, and
  status words on other transfer sizes. Answer only what each transfer size means.
- **Phase 4.** Multiplexed inputs step through their positions on a schedule. A position is read on
  the step *after* the one that selected it.
- **Phase 4.** The ignition or battery voltage feeds the injector opening time and several state
  machines. Wire it before you judge fuel.
- **Phase 5.** The injection angle can count to the start or the end of injection. Read the pulse
  when the injector fires, not at the reference tooth.
- **Phase 5.** An output that never moves may be held off by a fault (phase 6), not unwired.
- **Phase 8.** Codes for hardware the vehicle truly lacks are written down in the knowledge base,
  not silenced.
- **Phase 10.** A constant offset of a few percent in every shift point is usually the tire or
  final-drive calibration.
- **Phase 12.** Tests that need an image which cannot be shared read its path from an environment
  variable and skip without it.

## Symptoms and their causes

These are the causes found so far. Check them before tracing.

| Symptom | Causes seen |
|---|---|
| Resets a few seconds after start | the ignition voltage input reads 0 V; the watchdog is not fed |
| Never leaves its reset code: a loop polls one bit of a chip register | a piece of the chip not yet modelled. On the SH7058 a Denso boot waited on the NMI pin's level (ICR bit 15), a DMA RAM clear's transfer end, and watchdog overflows counted as an interval timer, now all modelled; the next one is read the same way, in the chip's manual |
| Speed reads wrong by a constant factor | a clock not fitted |
| Synced, but cam codes are pending | a cam edge that syncs but falls in the wrong tooth for the cam test |
| Synced, but no fuel | immobilizer state; a fault flag the injection routine tests; the start phase ended early, on the battery voltage or a switch read at the wrong level |
| The throttle never opens | a memory hold failing the memory self-test, which disables the throttle |
| Every input behind one chip is ignored (the range stuck in Park) | the chip's status or "valid" bit reads 0 |
| A lost-communication code for an actuator, and its function idle | a module on a serial link never answers |
| The idle hunts | the model breathes better than the calibration expects |
| Fires and catches after a key-on crank, then leans out and stalls; started straight from reset it runs | no start signal: the controller never sees the start, so it keeps the air flow meter out of its air model. Wire the input to the board's `starter` switch. Do not fit the model's injectors to make up for it |
| Stalls when cranked within a second or so of key-on, starts later | the controller's key-on routines not finished (the 11LS2E: its throttle's check, about 1.5 s); `sim_open` waits 2 s |
| Cam timing codes (P0011 / P0021) with the phasers at rest, then the idle hunts and stalls | the cam wheel's edges syncing but not where the controller measures its valve timing: find the angle it expects (the 11LS2E: 100° of crank from its reference tooth to the first cam edge after each gap) and move the whole wheel, which keeps the cylinder pattern. A fault-driven fail-safe (its VVEL's) can be what stalls it |
| A partner on a private bus timed out or failing its check (P1606) although its messages are replayed | the controller challenges it: give the message set's reply an `answers` entry (the byte it echoes, complemented or not) |
| A device code (P062B) for chips on a serial channel | nothing answering on that channel: `[[sim.board.responders]]` with the replies the checks accept |
| Lean on tip-in, stall on a pedal step | injection read at the wrong time; port film vapour dropped; volumetric efficiency flat across load; an injector offset missing |
| Dies when the pedal is released in gear | a port film larger than the controller's own tip-out correction expects |
| Fuel trims drift apart between banks | each bank's sensor reading every cylinder instead of its own |
| An air/fuel sensor reads as substituted | its reference input not driven |
| Closed loop drives it rich until it misfires | oxygen sensors not wired |
| Circuit codes at idle | reference voltages, pull-ups or output drivers' status words not answered |
| Diagnostic answers come late, get lost, or arrive seconds apart | the transmitter's completion never reported; frames not given time on the bus |
| A module stops answering after a broadcast | it is waiting for flow control on a multi-frame answer |
| A monitor never completes | an input the model lacks: catalyst oxygen storage, sensor response, tank pressure. See [Make the readiness monitors complete](monitors.md) |
| A value only appears after a key cycle | it is computed in the after-run |
| A named variable behaves oddly | it was named from one route only, and wrongly |
| A request is accepted (flow control sent) but never answered | an interrupt source not modelled: the task that answers runs on that tick |
| Won't fire | coil polarity (`coil_active_low`); the wheel pattern and its offset; immobilizer state |
| Starts, then dies; no fuel while cranking | the start phase's conditions: the supply sagging while cranking (the starter's current, `starter_a`), the park / neutral switch's level; cold fuel (`fuel_vapor`) |
| Idle too high | `friction`, `pumping`, `volumetric_efficiency`; the idle air path |
| Cam timing (VVT) codes | the cam phaser (`[sim.cam_phaser]`) and its `direction`: which way the cam wheel's teeth move as it advances |
| Rear oxygen sensor or catalyst tests never run | catalyst oxygen storage (`[[sim.catalysts]]`); the rear sensors wired to `lambda_post`, the gas after the catalyst |

## Let the software tell you what it waits for

A controller's software shows what its board lacks by what it waits for. `check_board` boots
the image for a stretch of emulated time and reports, in one call:

- **Polling loops.** The first blocker on every board is a loop at one place in the code,
  reading one register that nothing answers. `check_board` lists each loop with the
  addresses it polls. Answer the register (a fixed value, a status bit, a counter) and move
  on. Record each answer as board data, with its grade.
- **Interrupts installed but never taken.** A vector with a handler of its own that never
  runs is a timer, capture or serial channel not modelled.
- **Registers no model behaves for.** The chip model keeps them as plain storage.
- **Gaps between watchdog feeds.** The first feed after a reset can come much later than the
  running interval.
- **Frames sent per identifier, and the trouble codes** the controller reports at the end.
- **Against the real vehicle**, with `capture` (a candump log of its bus): each identifier sent
  beside the same identifier in the log, with period, length and the bytes that hold one value
  in each, the positions that disagree, and the log's identifiers the run never sent (other
  modules, or what the board lacks).

In a simulation session, `sim_probe` `writes` and `reads` show which code writes or reads a
variable or a register at run time, with its value. Counting the reads and writes per address
of an external chip shows which registers matter and how they are set up. Several output
registers were found this way, by what the software wrote, not by disassembly.

## Use the controller as the instrument

- **The OBD-II PID table names the key variables.** Each PID's handler reads one memory
  variable with a scale: engine speed, manifold pressure, coolant, airflow, spark.
  `map_obd_pids` finds each PID's memory variable and scale for you: it runs the image on
  its rig, asks it every PID, and watches which memory the answer comes from.
- **Sensor curves by read-back.** Set one input at a time to known voltages and read the PID.
  That is the sensor's curve as the controller sees it. `map_analog_inputs` does it for every
  input: each set low and high on a fresh controller (a fault one input's extremes set would
  colour the next), the PIDs that follow it, and each read across 0.25–4.75 V, beside what the
  definition wires there. Run it on a board copied from a sibling before trusting the copy.
- **Find the multiplexed inputs by watching, not guessing.** A plain input the firmware
  samples while the multiplexer rests at one position looks, to a sweep, like an input behind
  it at that position. `sim_probe` `reads` of the A/D result registers, with `writes` of the
  select register, shows the routine that steps the position and the inputs it reads at each
  step: those go in `[sim.board.mux]` `channels`.
- **Pending codes are a to-do list.** Each one is a circuit or plausibility test the board
  fails.
- **Map the fault reporting first, as data.** Put the fault record table in memory and the
  code table in the image into the software's `[sim.software.faults]`. Then `sim_probe`
  `records` shows each record that changes, with its trouble code, as it happens. Every later
  "why" starts at a report site. The report routines (fail, pass, check) take a constant
  record number. On SH-2, a record number above 127 is loaded as `mov #-N` followed by
  `extu.b`: record 256 − N.
- **Learned corrections are the model's error.** Fuel trims and other adaptations sit at
  neutral only when the engine model behaves as the calibration expects. A correction learned
  far from neutral at one operating point, then applied at another, is the usual cause of a
  fault during a transient.

## Build the engine model from the calibration

The calibration is the maker's model of the engine. Take from it what it holds, graded [D]:
volumetric efficiency by speed and pressure, injector flow and dead time, the port fuel film,
the end-of-injection angle, best spark by load. Check injector constants at two operating
points: a pair fitted at idle alone can be 20 % off at full load. Where the controller corrects
for a model term (transient fuel, a film, a delay), its correction is the measure of that term.
Invent only what the calibration does not hold (inertia, friction, manifold volume), and grade
it [I].

Spark is the exception: the calibration has nothing to give the model. The model must turn
the advance the controller commands into torque, and its efficiency against advance is the
least-known part of it.

Fit each field of the engine definition's `[sim]` from the controller, at steady states (idle,
part load, full load, several speeds):

| Engine model field | Fit it from |
|---|---|
| `volumetric_efficiency`, `volumetric_map` | the controller's speed-density air (its volumetric efficiency table) against the model's air; its learned air-flow correction gives the ratio |
| `injector_gps`, `injector_dead` (and, on a CPU32 board, the crank outputs' `injector_offset`) | the controller's injector flow constant; its opening-time table by supply voltage; any offset its output chip adds to each pulse |
| `fuel_film`, `fuel_film_map`, `fuel_vapor` | the controller's transient-fuel (wall-film) model: the share that wets the port wall and its time constant, by temperature and load |
| `mbt_advance`, `mbt_by_air` | the controller's base or best spark tables at the same load |
| `idle_bypass`, `friction`, `pumping`, `inertia` | the idle air the controller commands at a steady warm idle, against the air the model needs |
| `manifold_l` | the controller's air estimate against the model's air per cylinder through a pedal step, a lift-off and a stop from a coast: they should rise and fall together. A manifold that fills faster than the controller's model of it leaves the controller's fuel behind its air: lean and stalling as the air rises, rich and misfiring as it falls |
| `tdc`, `ivc_btdc` | the controller's angle constants; the cam's published timing |
| `[torque]` | published curves [W] or invented [I]: the controller does not know torque unless it has a torque model |

`decode_lookup` shows what one of the controller's table lookups reads: the table, its axes
and the memory inputs that move them. On CPU32 images, `evaluate_lookup` gives the value the
controller's own code computes from a table for inputs you state.

Most model faults are found by printing, through one event such as a pedal step, the
controller's own estimates beside the model's true values: air per cylinder, fuel, manifold
pressure, each burn's mixture and advance. Where they part, follow the controller's chain
upstream until one term disagrees.

## Board device kinds

What a controller definition's `[sim.board]` can hold, and the symptom that says you need
it. Which fields a board takes depends on its chip: `sh7058` or `mc68336` (the CPU32 family).

| Device | Fields | Chip | Need it when |
|---|---|---|---|
| driven pins, the key input | `pins`, `key` | SH7058 | the software reads a strap or the key |
| fixed analog inputs | `analog` | both (a 10-bit reading on SH7058, a voltage on MC68336) | it reads a fixed voltage: the supply, a divider |
| power hold, external watchdog | `power_hold`, `watchdog` | SH7058 | it resets, or the after-run never ends or ends at once |
| ignition input | `ignition` | MC68336 | the key-off after-run: the channel the ignition voltage is read on reads 0 V with the key off |
| kept RAM | `kept_ram` | MC68336 | memory kept on the standby supply between drives |
| clocks | `ips`, `fsys`, `fref`, `clock_evidence` | MC68336 | always: instructions per second, the system clock, the periodic timer's reference. The SH7058's clock is fixed in the emulator |
| analog multiplexer | `mux`, `muxed` | SH7058 | one analog channel carries several sensors, switched by port pins |
| loopback | `looped` | SH7058 | it reads back its own output on an input |
| PWM read-back | `pwm_senses` | SH7058 | it checks a solenoid or driver output through a sense input |
| square waves | `pulses` (timer inputs), `waves` (port inputs) | SH7058 | a heartbeat or a fixed-frequency input must be present |
| output registers | `outputs` | SH7058 | outputs driven by register bits, which you want logged as pins |
| switches | `switches` | SH7058 | a switch outside the board on a port input, set by name (a park / neutral switch) |
| SPI shift registers, EEPROM | `shift_registers`, `eeprom` | SH7058 | output-driver chips report status words; settings live in a serial EEPROM |
| fixed SPI chips | `spi` | MC68336 | a chip on the serial peripheral bus answers a fixed word |
| serial repeaters | `repeaters` | SH7058 | a companion chip echoes a serial channel |
| frequency inputs | `frequencies` | MC68336 | air flow, vehicle or turbine speed counted as a frequency |
| serial actuator | `serial_throttle` | MC68336 | an actuator module talks on a serial link |
| I/O chips | `chips` with `counters`, `fixed`, `read_masks`, `inputs` | MC68336 | an I/O chip counts edges, latches levels or holds status bits the software tests |
| time processor functions | `tpu` with its `kinds`, such as `holds` (a parameter word held at its nominal value) | MC68336 | the software reads a channel's parameter words |
| crank decoder | `crank`, with its `outputs` | MC68336 | the software must see the engine turn; fuel and spark are read from an output chip |
| transmission | `[sim.board.transmission]` | MC68336 | the controller drives solenoids and reads a range switch and speed sensors |

CAN frames fed to an SH7058 controller on a schedule are set by the tools for a run, not
written in the definition.

The controller's `[sim.wiring]` joins the board to the engine. Besides the wheels, sensors and
coils, it can wire `phasers` (each cam phaser's solenoid duty and cycle registers, by the
wheel it turns) and `evap` (the EVAP purge and vent valves' drives: a PWM duty, a timer pin's
share of time high, or a port bit). The mechanics behind them are the engine's
(`[sim.cam_phaser]`, `[sim.evap]`).

A new kind of device is a model in Patina's code plus a field here. It never names a
controller in code.

## The tools, by phase

All of these are MCP tools, most of them in the [analyze tier](../reference/mcp-tools.md#analyze-tier);
the diagnostic ones are in the [observe tier](../reference/mcp-tools.md#observe-tier).

| Phase | Tools |
|---|---|
| 0 | `inspect_image`, `disassemble`, `find_references`, `find_checksums`, `find_tables`, `trace_variable` (SH-2, SH-2A and CPU32 code) |
| 1–2 | `check_board`; a simulation session (`sim_open`, with `controller` `"bare"` for a chip with no board yet; `sim_run`; `sim_probe` `writes` and `reads`; `sim_read`); `run_routine` |
| 3 | the session: `sim_run` with `start` set, `until` an engine speed |
| 4 | `map_obd_pids`, `map_analog_inputs`; the session: `sim_run` setting `analog` (a reading or volts, multiplexer positions), `frequency` or `pins`; `sim_obd` |
| 5 | the session: `sim_read` `pins` and `cylinders`; `sim_probe` `pins` |
| 6, 8 | `trace_variable`; `read_trouble_codes` on the virtual car; the session: `sim_run` setting `hold`, `sim_probe` `writes`, `stops` and `records` |
| 7 | the session: steady states (`pedal`, `load_nm`, `hold_rpm`), `sim_read` `values` and `cylinders`; a `schedule` for a timed script, `sim_probe` `engine` and `burns` for the engine's truth beside the controller's figures; `decode_lookup`, and on CPU32 images `evaluate_lookup`, for the controller's own tables |
| 9 | `find_can_messages`, with `trace` (SH-2 images); the session in its vehicle (`sim_read` `can`, `sim_obd`; on the board runner, `sim_run` setting `connect` to unplug a module from its bus); the diagnostic tools on the [virtual car](virtual-car.md) |
| 10 | the session: setting `selector` and `brake` |
| 11 | `read_readiness` on the virtual car; the session: `sim_obd` `01 01`, `sim_save_state`, `sim_open` with `state` or `fresh` |

**A simulation session** keeps one emulated controller open across calls. Emulated time moves
only in `sim_run`, so every run can be repeated exactly. `sim_checkpoint` and `sim_restore` try
several inputs from one moment. An SH7058 image runs in its vehicle and a checkpoint copies the
whole machine. A CPU32 image, a controller named by hand, or a bare chip runs on the board
runner, where a restore replays the inputs. With `start` false the key is on and the engine
stopped, for protocol work: `sim_send` puts a raw frame on the diagnostic wire, such as a
session switch.

**`sim_probe`** chooses what each line of `sim_run` shows: the controller's variables (memory
and chip registers, scaled and named), the engine's truth by name, each interval's burns, and
every instruction that writes or reads an address range, with the instruction that made it:
it finds accesses a static search misses. A `schedule` on `sim_run` makes a timed script (key,
starter, pedal, selector, brake, conditions).

## Pitfalls

- **Unknown clocks.** Check every clock rate against two independent quantities before
  trusting anything measured in its ticks.
- **Units from names.** Community definitions are [W] leads, sometimes wrong: check against
  the code.
- **A switch's level is not a pin's.** A service manual gives the voltage at the controller's
  terminal; the input may invert it. A switch that only has to change looks right at either
  level. Test the logic that reads the level: a cold start, and a restart after a stall in
  park.
- **A fit for one case is invented for the others.** A port film fitted for cold starts was
  four times what the controller's own tip-out correction expects when warm, and the first
  tip-out stalled the engine.
- **A too-perfect engine.** Ideal mechanics make a controller fuel wrongly. Matching what it
  expects matters more than textbook values.
- **The emulator's own bugs look like firmware behaviour.** Check the emulator against the
  chip's documented rules before hunting in the software.
- **Fault reactions look like engine behaviour.** A controller that lost a module on its bus
  drops into a limp mode. Fix the codes before tuning the engine model.
- **Runs that end badly leave codes.** A run stopped without a key-off and its after-run leaves
  memory that the next start reads as a power loss. Start fresh when comparing.
- **Follow a variable to its consumer before you calibrate against it.** A value computed
  before a correction once looked like the controller's air estimate. It gave a wrong model
  constant that a later fix had to undo.
- **Check conservation in the model by hand.** Fuel injected must equal fuel burned plus fuel
  left on the port walls. Air through the throttle must equal air into the cylinders plus the
  manifold's filling. Nothing checks this for you. A dropped share of fuel once hid behind
  another fault until the injection timing changed.
- **Output meanings stay [I] until a real board is captured.** What an output chip's register
  means (counted from which reference, in which unit) cannot be observed in emulation.
- **A RAM self-test can have several variants.** A hold must pass the stores of all of them.
  With one variant missing, a hold ran for 9 minutes of driving, then raised a memory fault
  that stopped the electronic throttle. It looked like an engine that would not rev.
- **One input, two quantities.** An input that reads like a constant can be a sensor that
  only reads the constant most of the time. On the
  [Nissan VK56DE ECM](../kb/nissan-vk56de-ecm.md), the "barometric" input is the EVAP system's
  pressure, atmospheric only while the vent is open. Read every check on an input before you
  call it a constant.

## Bringing up reflashing

Once the controller runs, the last rung is reflashing it through its own boot loader. It is
reached when Patina's flash engine backs the controller up, writes an image through the
loader, reads it back equal (apart from what the loader rewrites itself), and the reset
controller runs the new software. How to run a reflash is in
[Reflash a controller](reflash.md). This section is about making it work on a new
controller.

The sequence is nearly the same everywhere: a programming session, security access, erase,
transfer the blocks, verify, a record of the new software, reset. What differs per vendor is
the coding of the blocks, the checksums and the key. Those are the vendor's flash method.
Patina's core enforces the checks around it.

1. **Find the hand-off into the loader.** The programming-session handler sets a flag and
   jumps or traps into the boot code at low flash. The loader sets up its own bus mailboxes,
   its own tick and its own interrupt table, and each needs the board to answer.
2. **Model the chip's flash controller, not the loader.** On the SH7058 the chip copies its
   own program and erase routines into RAM, and the loader calls them. Patina runs those
   routines natively at their entries, while the CPU keeps taking interrupts: the loader
   keeps answering polls during an erase.
3. **Prove the block coding on the controller's own routines.** Before any write, run the
   loader's coding and CRC routines in the emulator on random inputs and compare them with
   the flash method's code. Patina's Nissan method is checked this way against the 9GC4B's
   own loader.
4. **Debug the protocol in lockstep.** The `lockstep:IMAGE?mode=normal` channel runs the
   emulated controller only while Patina waits on it, so every run is the same and a failure
   can be inspected where it happened. The flash method must wait by listening on the
   channel, never by sleeping on the wall clock, or the controller's time does not pass. Its
   deadlines count the channel's clock (`CanChannel::now`), never the computer's: otherwise a
   wait covers more or less of the controller's time as the emulator runs faster or slower,
   and runs stop being the same.

## Related

- [Make the readiness monitors complete in the simulator](monitors.md)
- [Reflash a controller (simulator only)](reflash.md)
- [Run the virtual car](virtual-car.md)
- [Decipher an image with no definition](decipher-image.md)
- [The simulator and the virtual car](../concepts/simulator.md)
- [MCP tools: analyze tier](../reference/mcp-tools.md#analyze-tier)
