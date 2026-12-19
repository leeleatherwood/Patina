# After bring-up: sourcing, running, checking and swapping

The bring-up guide (`site/src/howto/bring-up.md`) covers getting a controller's firmware to run an engine. This document
covers the rest of the path Patina exists for: finding and identifying an image, running and
diagnosing a virtual car, checking it the way a technician would check a real one, and
integrating a swap (a transmission, an engine, a controller) by changing calibration or code
on one side or both. It was written from the work that ran two cars side by side (an SH7058
ECM on CAN with a behaviour-model transmission, a CPU32 PCM on J1850 that shifts its own
transmission) and from preparing a transmission swap with no image of the transmission
controller yet (KNOWLEDGE §2a, §2b, §3a, §3b). Examples appear only as pointers.

## 1. Finding and identifying an image

### 1.1 Where images come from
| Source | What it gives | Cost / caveat |
|---|---|---|
| Community repositories of stock images | many OS / calibration versions, often with definitions | unlicensed: keep outside the repo, never in `defs/`; tests take paths from environment variables |
| Reading your own unit on the bench | the exact unit, including its EEPROM | needs the controller's read method (boot mode, debug port, a bench tool); some chips protect their internal flash from reading |
| Manufacturer update files | the whole program or calibration | often compressed and encrypted per manufacturer; community tools decrypt some |
| Tuning-file resellers | modified files | not a stock reference; avoid as ground truth |

Before looking for an image, find out **which controller actually holds the logic** (§4.1): a
transmission may be run by the engine controller, and then the "transmission ROM" is already
in the engine image.

### 1.2 Identifying what an image is for
- **Controller and software**: signatures and IDs from the controller definitions
  (`identify`), the OS / calibration number, the checksum layout (`find_checksums`).
- **Drivetrain**: calibration constants identify the hardware the image was built for. A
  gear-ratio table matched against `defs/transmissions/` names the transmission (ratios differ
  per transmission to two decimals); final drive, tire size, displacement and injector size
  do the same for the axle, the wheels and the engine. A file name or a forum label is a [W]
  hint only.
- **Interfaces**: the bus type and speed, the message identifiers it sends and receives
  (`find_can_messages`), the diagnostic addresses. A swap fails first on these (§4.2).

## 2. Running a virtual car

- **One car per port.** Each car serves its diagnostic wire on its own port; give each
  controller family its usual URI scheme (`tcp:` for CAN, `vpw:` for J1850). Patina holds one
  diagnostic connection: switching cars is a disconnect and a connect.
- **Release builds for real time.** A debug build falls behind real time; time it cannot make
  up is dropped, which changes anything timing-dependent (bus timeouts, rate checks, learned
  values). Check the car's headroom before trusting a timing symptom.
- **Saved state is the car's history.** The state folder (EEPROM, kept RAM) carries stored and
  permanent codes, learned values and counters from earlier drives, as a real controller does.
  When a symptom appears, first run the same thing on a fresh state: if it goes away, the
  cause is in the history, not the code. Experiments that write to controller memory run on a
  copy of the state, never on the folder a car uses.
- **Never close a car that shows a fault.** Its RAM is the evidence; once the car stops, the
  run is lost unless it was saved. Note what was done just before (key, starter, pedal,
  selector, diagnostic actions) and read the state while it runs.

## 3. Checking a car the way a technician would

Two faults in these bring-ups were found by the user, not by the tests: an engine that
would not rev past a low limit, and a diagnostic link that failed when several values were
asked at once. Both would have been caught by a fixed set of checks run on every car after
every change. The checks are generic; their limits come from data (the controller's own
tables and the vehicle definition), not from code.

| Check | How | Passes when |
|---|---|---|
| **Free rev** | neutral / park, pedal steps to full | speed reaches the controller's own limiter; plate follows the pedal map |
| **Full-throttle pull** | in drive, full pedal from rest | shifts near the controller's own shift table at that throttle; no torque-cut gaps missing |
| **Stall speed** | drive, brake held, full pedal | converter stall speed in the expected band; no fault set |
| **Idle** | warm, all ranges, loads on and off | speed within the controller's target band, adaptations near neutral |
| **Cold start** | state at ambient temperature | starts, warm-up idle follows the controller's tables |
| **Diagnostic conformance** | every supported PID alone and in multi-PID requests; codes (stored, pending, permanent); freeze frame; readiness; vehicle information (VIN, calibration IDs, verification numbers) | every request answered within the protocol's timing; answers decode |
| **No faults** | a scripted drive cycle | no pending codes on a healthy car |
| **Readiness** | the drive cycle the monitors need | every supported monitor completes, or the reason it cannot is known |

### 3.1 Diagnosing a limp mode
A limp mode looks like an engine fault. Read, in this order:
1. **What the driver asked against what the actuator did**: pedal, target plate, actual
   plate, actuator duty. A plate resting on its spring with zero duty is not an engine
   problem.
2. **The controller's enables**: throttle control enabled, closed-position learned, fuel and
   spark enables, the transmission's limp gear.
3. **The codes and their fault reactions**: each code's reaction (throttle on its spring, fuel
   cut above a speed, a fixed gear) explains the symptom. The reactions are in service
   manuals [M] and in the controller's code; they belong in the controller definition (§5).
4. **Only then the model**: actuator strength, mechanics, sensor curves.

## 4. Swaps

A swap is a negotiation between controllers that were never designed to meet. Patina's job
is to show, before anything is flashed, what each side believes and what has to change.

### 4.1 Questions to answer first
1. **Who controls what.** Integrated powertrain controller, or engine and transmission
   controllers apart? If integrated, the donor's transmission logic is already in an engine
   image; if apart, both images are needed.
2. **Can they hear each other at all.** Bus type, speed and addressing must match (a
   J1850-only controller cannot talk to a CAN-only one); otherwise a different controller
   generation or a translator is needed.
3. **The interface.** Which messages each side sends and expects, their encodings, their
   ranges, their checksums and counters, their timeouts.
4. **What each side assumes about the other.** Gear count, ratios, torque reduction requests
   and their units, engine torque reporting, the selector, speed sources.
5. **Security.** Immobilizer pairing, VIN checks, signed or encrypted updates, read
   protection.
6. **The physical side.** Speed sensors and their pulses per turn, range switch coding,
   solenoids, park lock, wiring.

### 4.2 Decoding both sides
For each message the other side sends, follow its receive handler in the receiving image to
the RAM it fills and every use of that RAM (`find_can_messages` with `trace`, `trace_variable`). Record
per signal: the range the receiver accepts, what it does with values outside it, and which
values change its behaviour. The decisive findings are usually range limits: a receiver that
accepts gears 1–7 maps an 8th gear to its default, which can be a valid gear with a different
meaning.

### 4.3 The options, cheapest first
| Option | Changes | When |
|---|---|---|
| **Report within the receiver's range** | the sender's calibration or code (cap or remap values: "virtual gears") | the receiver's logic only needs a plausible value |
| **Teach the receiver** | the receiver's code and per-value tables, as a patch | the receiver must act on the true values (ratios, torque per gear) |
| **Teach the sender** | the sender's code | the sender has room for a new message profile |
| **Translate** | a small module between them | neither image can be changed (protected, signed) |

### 4.4 Proving it in the simulator
1. Put both sides on one bus: the real image where one exists, a behaviour model from the
   definition where it does not.
2. Run the same drive with each option and compare, per gear and per event: what the receiver
   believes, what it does (torque cuts, shift and lockup requests, limits), which faults it
   sets.
3. Express a code change as a **patch definition**: per site the bytes expected and the bytes
   written, the software it matches, the checksums to recompute. The patch refuses any other
   image and is checked by rebuilding.
4. Carry a patch to a sibling software version by finding each site again by its code and
   data, not by its address.
5. Only then flash, and capture the first drive (§6).

## 5. Proposed MCP tools (generic)

Ordered by how much time they would have saved here. They complement the bring-up tools in
the bring-up guide (`site/src/howto/bring-up.md`). Items 1–3 are built: the bench's own MCP
endpoint (`patina-bench --mcp PORT`) with `status`, `set_controls`, `read_recording`,
`record_log` (a drive written as an MDF 4 log), `save_state` and `run_checks`; the names below
are the ones proposed.

1. **A virtual car's own MCP endpoint** (the bench, not the Patina engine): the driver's seat
   (`set_controls`: key, starter, pedal, selector, brake, load, conditions) and the
   simulator's inside view (`snapshot`: speed, plate, actuator duties, named RAM, per-cylinder
   firing, bus traffic). Patina still reaches the car only over its diagnostic wire; the
   endpoint is the person at the bench. Today an AI cannot press the pedal, so every symptom
   the user reports has to be reproduced by a throw-away program.
2. **`check_car`**: the checks of §3 as one call against a running car or an image on its
   vehicle, each with its numbers, its limit and where the limit came from. Run after every
   merge that touches a car.
3. **`save_car_state` / a flight recorder**: write a running car's RAM, EEPROM and
   registers to a folder on request, and keep the last minutes of controls and snapshots in a
   ring buffer that is written with it. Evidence of a fault survives the car stopping.
4. **`explain_limp`**: read the codes and the controller's enables over the wire or from a
   snapshot, and report the active fault reactions and what they do, from the controller
   definition's fault-reaction table.
5. **`identify_drivetrain`**: match an image's calibration constants (ratios, final drive,
   tire size, displacement, injectors) against `defs/` and report what the image was built
   for, with the constants that decided it.
6. **`read_image_table`**: a named table or constant from an image through any definition
   (Patina's, an XDF, a RomRaider definition) in engineering units, without creating a
   project. Definitions from other tools stay [W] and are not copied.
7. **`compare_interfaces`**: two controllers (two images, or an image and a message set):
   per message and signal, who sends it, who reads it, the accepted range and the behaviour
   outside it, and where they disagree.
8. **`swap_scenario`**: a vehicle variant with the swapped parts on its bus, driven through
   a script with each option of §4.3, returning the receiver's beliefs against the truth per
   event and the faults set.
9. **`port_patch` and `apply_patch`** over MCP: carry a patch definition to a sibling
   software version (sites found again by code and data, each reported with its evidence),
   and write a patched copy of an image (draft tier; never a flash).

## 6. Proposed knowledge and data

- **Fault reactions in controller definitions**: per code, what the controller does
  (actuator to its spring, fuel cut, limp gear, lamp), graded, from service manuals [M] or
  code [O]. Feeds `explain_limp` and makes limp modes readable.
- **The check limits** (§3) as data: per controller from its own tables (limiter, shift and
  lockup tables, idle targets), per vehicle (stall speed band, final drive, tires).
- **Transmission control interface per transmission definition**: who controls it
  (integrated or its own controller), solenoid table, range switch coding, speed sensors,
  and, for a separate controller, the messages it exchanges with the engine controller.
- **A controller-family catalogue in KNOWLEDGE**: per family and generation, the CPU, the
  bus, the read method, the protections, the community resources, each graded [W] until
  Patina verifies it. Answers "can this be simulated and flashed, and what would it take"
  before any image is found.
- **Image sourcing notes**: where stock images and update files for each family are found,
  how they are packed, and the licensing of each (images and definitions from other tools
  stay out of the repo).
- **The diagnostic trouble code catalogue**: generic codes with descriptions complete, and
  manufacturer codes per controller where known, so no code is shown without a meaning.
- **Swap records**: per swap studied, the interface comparison, the option chosen, the patch
  definitions and the simulation results, as entries a later swap of the same parts reuses.
- **Capture checklist for a swap**: what to log on the first real drive (both sides'
  messages, the receiver's beliefs over diagnostics, the faults) to confirm what the
  simulator predicted.

## 7. Working with several AI sessions on one repository

These cars were built by several sessions at once, merging into one checkout. Two costs
recurred:
- A build or test run in the main checkout while another session was mid-merge failed on
  conflict markers or half-merged code, and read as a regression. Before building there,
  check for a merge in progress (`.git/MERGE_HEAD`); merge in a worktree where possible.
- Two branches each correct on their own broke each other when merged: a field added on one
  side, a new caller without it on the other. Run the full suite after every merge into
  master, with every image test enabled, before restarting the cars on it.
