# Make the readiness monitors complete in the simulator

**Status:** Simulator only

Use this to get a controller's readiness monitors to complete while its software runs in
Patina's simulator. A monitor is a test the engine controller runs on one of its emission
systems. It waits for its enable conditions, runs a test that watches the system respond,
and reports a pass or a fail. The readiness bits (OBD-II mode 01, PID 01) say which monitors
have completed since the codes were last cleared.

In the simulator, a monitor completes only if the model gives the physical response its test
looks for. A model that holds a quantity constant makes the monitor wait forever, usually
with no trouble code at all.

## Before you start

- The controller runs in the simulator: it starts, idles and drives with no pending codes.
  See [Bring up a controller in the simulator](bring-up.md), phases 0 to 10.
- Its fault reporting is mapped: the record table and the code table in the software's
  `[sim.software.faults]`, so a session can show each record as it changes.
- A simulation session open on it (`sim_open`). Read the readiness with `sim_obd` `01 01`,
  or with `read_readiness` on the [virtual car](virtual-car.md).

## Steps

1. **Find the monitor's report sites.** The monitor's trouble codes lead to its records in
   the fault map. The pass is often reported by a separate routine. Drive with `sim_probe`
   `records` on, and see which records change.
2. **Walk back from each report site.** The branches before it compare memory against the
   calibration: temperatures, speed and load windows, time since start, fuel level, "other
   monitor done" flags, a test state machine. Note each condition and its calibration
   address. `find_references` and `trace_variable` show where each variable comes from.
3. **Check the conditions live.** Drive to where the test should run and take a checkpoint
   there (`sim_checkpoint`). Watch the condition variables (`sim_probe` `watch`) and see
   which one blocks. Change the drive (speed, temperatures, idle time) or the model until it
   holds.
4. **Then check the test itself.** It commands something (a valve, a fuel cut, a lean or rich
   step) and measures a response. The model must give that response.

## Checkpoint before a rare moment

A monitor's test can come minutes into a drive. Reach it once, take a checkpoint
(`sim_checkpoint`), and ask each question from there (`sim_restore`): watches, the writers of
an address, output pins, OBD. A restored session runs on exactly as the original would.
Around the moment:

- Read memory before, during and after it (`sim_read` `dump`). Keep the bytes whose values
  during the test differ from all their values around it: those hold the test's state.
- Compare the outputs (pins, PWM registers, output-driver words) in the same windows: that is
  the actuator the test commands.

## What each monitor needs

| Monitor | Typical test | What the simulator must give | In Patina |
|---|---|---|---|
| **Misfire** | crank speed variation per firing, against load and speed | combustion torque per cylinder; no torque from a cylinder that does not burn | modelled: each firing's work. A burn outside about λ 0.6–1.6 is a misfire. Nothing commands a misfire on purpose |
| **Fuel system** | short- and long-term fuel trims within limits | closed loop: each bank's air/fuel sensor reading its own cylinders' mixture | modelled: each sensor reads its bank's cylinders (`cylinders`) |
| **Comprehensive components** | every input in range and plausible against the others; the outputs' circuits | every sensor wired with a plausible curve; read-backs of outputs | per board: sensor curves, `pwm_senses`, `looped`, `switches`, `outputs` (see [Board device kinds](bring-up.md#board-device-kinds)) |
| **Catalyst** | the rear sensor's switching against the front's (oxygen storage), often after a fuel cut | oxygen storage per catalyst; the rear sensor reading the gas after it | modelled: `[[sim.catalysts]]` in the engine definition, rear sensors on `lambda_post` |
| **Oxygen sensor** | response time and amplitude; slow-response tests on a fuel cut and its recovery | sensors that follow the exhaust they see, a fuel cut's air included | modelled. On the [Nissan VK56DE ECM](../kb/nissan-vk56de-ecm.md#trouble-codes-and-readiness) the rear sensors' slow-response test never runs: it waits for a mixture the simulator's loop never gives |
| **Oxygen sensor heater** | heater current or resistance within a time | heater circuits read back as the controller expects | not modelled |
| **EVAP** | vent closed and purge open, the tank pulls a vacuum (large leak, purge flow); sealed, the vacuum decays slowly (small leak); often after a cold soak or a key-off | the tank's vapour space pressure, from purge flow, vent, leak and fuel vapour; the pressure sensor on its input | modelled: `[sim.evap]` in the engine definition, its pressure the sensor quantity `evap_kpa`, its valves wired by the controller's `evap`. Add a leak with `sim_run` `set` `evap_leak_mm2` (SH7058 vehicle sessions) |
| **EGR** | the commanded flow changes manifold pressure or a valve position | EGR flow into the manifold | not modelled |
| **Variable valve timing** | cam position follows the command within a time and an error | cam phasers that move with the solenoid's duty, and the cam wheel read back | modelled: `[sim.cam_phaser]` in the engine definition, solenoids wired by the controller's `phasers` |
| **Thermostat** | coolant reaches a temperature within a time for the load | coolant warming from the engine's heat against the radiator | not modelled: coolant is an input. Set it or schedule it (`coolant_c`) |
| **Secondary air** | air pump flow seen by the front sensors | air injected into the exhaust | not modelled |

## What holds every monitor back

- **Pending or stored faults** in related systems. Many monitors wait while a component fault
  is pending. Clear the simulator's own faults first: phase 8 of
  [Bring up a controller in the simulator](bring-up.md#the-phases).
- **Time since start, and drive cycles.** Many tests run once per drive cycle and need a
  key-off and key-on between them. Use `sim_save_state` (a real after-run), then `sim_open`
  again.
- **Cold-start conditions.** Some tests need a start with coolant near the outside air's
  temperature. Set coolant and intake air together (`coolant_c`, `intake_c`), as after a
  night.
- **Other windows**: fuel level and tank temperature (EVAP), barometric pressure (altitude),
  battery voltage.
- **Asking too often.** On the VK56DE ECM, asking for the readiness every 0.5 s delayed the
  EVAP leak test by 27 s and stopped it 1.3 s in [O, simulator].

## A constant in the model stops a monitor silently

A sensor the model holds still leaves its monitor waiting forever, usually with no code. A
rear oxygen sensor with no catalyst model, or a tank pressure with no tank, are examples.
When a monitor never completes and no code says why, look for the quantity its test watches
and check that the model moves it.

## Changes that upset monitors

Tuning and swaps can stop monitors that completed before:

| Change | Monitors at risk |
|---|---|
| Cam swap | variable valve timing, misfire (idle quality), fuel system (trims) |
| Catalyst removal | catalyst |
| Injector or fuel pressure change | fuel system, until the trims learn again |
| Transmission swap | the controller's torque-reduction and gear plausibility checks; comprehensive components (missing or new messages) |
| Forced induction | fuel system, misfire, any test with a load window |

Run the same scripted drive (a `schedule` on `sim_run`) on the stock and the modified image,
then compare the fault records and the readiness. The difference shows what the change
breaks before a car does.

## If it goes wrong

| What you see | What to do |
|---|---|
| A monitor never completes, no code | find the quantity its test watches and make the model move it (above) |
| The test starts, then stops without a result | it gave up on a limit: read the branch that ends it, and compare the model's response with the limit |

## Related

- [Bring up a controller in the simulator](bring-up.md)
- [Nissan VK56DE ECM (9GC4B)](../kb/nissan-vk56de-ecm.md)
- [Read live data and trouble codes](scan-vehicle.md)
- [MCP tools](../reference/mcp-tools.md)
