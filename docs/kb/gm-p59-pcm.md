# GM P59 PCM (OS 12587603)

The P59 is GM's 1 MB powertrain controller, a CPU32 of the Motorola MC68336/376 family. This
page covers operating system 12587603, from a community stock image of a 2004 2500 pickup with
the 6.0 L LQ4 and a 4L80E automatic, which the PCM also shifts. Patina knows it by running that
image's firmware from reset on an emulated MC68336 board with a simulated engine and
transmission. No real P59 has been run against Patina; no GM image has been flashed.

**In Patina:** the controller is `gm-pcm-p59` (size, the `4A FC` signature, the OS number at
`0x504`, the OS checksum; its emulated board in `[sim]`), the engine `lq4`, the transmission
`4l80e`, the vehicle `gm-2500-2004-lq4`. On the board the image boots, answers OBD-II over
J1850 VPW, cranks, idles and drives its 4L80E through the gears, in simulation sessions
(`sim_open` / `sim_run`) and the virtual car (`patina-bench` on a `vpw:` wire). The definition has no
tables: they come from a TunerPro XDF for the OS (see
[Read an image through TunerPro](../howto/read-tunerpro.md)).

**Full notes:** `notes/KNOWLEDGE.md` §2b in the repository, with every routine address and the
corrections made along the way.

Grades: [O] unless marked; [O, emulated] means seen on the emulated board, only as right as
the board model. Register meanings are from Motorola's manuals [M].

## The processor and memory map

| Fact | Grade |
|---|---|
| A CPU32 of the MC68336/376 family, not a plain 68332: it uses a QADC, 3.5 KB of TPU RAM and four 4 KB RAM modules | O |
| A GM custom member of the family; forum sources call it "a custom to GM spec 68332" | I; quote W |
| 24-bit addresses. Reset: stack pointer `0xFFCE00` (the end of TPU RAM), PC `0x440`, VBR 0 | O |
| A small task scheduler (task switch through `TRAP #7`, the periodic timer its tick); no CTM4 or TouCAN access, no CAN | O |
| Clock 24.000 MHz, from outside the chip. Corrected 2026-12-16: first taken as 24.117 MHz from the serial divisor | I |

| Range | What | Grade |
|---|---|---|
| `0x000000`–`0x0FFFFF` | Flash, 1 MB (CSBOOT). The OS checksum skips the calibration area `0x4000`–`0x20000` | O |
| `0x400000`, 128 KB | CS9 read/write, touched by a handful of routines; development memory | O; role I |
| `0xFF8000`–`0xFFBFFF` | Standard RAM, four 4 KB modules. The block at `0xFF8000` is kept on the standby supply | O; kept block I |
| `0xFFC000`–`0xFFCDFF` | TPU RAM, used as ordinary RAM (the stack) | O |
| `0xFFD000`, 2 KB | CS2: an 8-bit chip, 16 registers (range switch, pressure switches, watchdog) | O |
| `0xFFE000`, 2 KB | CS1: a GM peripheral ASIC, ~80 word registers (crank, fuel, spark, frequency inputs) | O |
| `0xFFF600` | J1850 data link controller (DLC); no chip select covers it, so likely on the chip | O addresses, I on-chip |
| `0xFFF200`, `0xFFFA00`, `0xFFFC00` | QADC; SIM / SCIM (ports, chip selects); QSM, QSPI RAM at `0xFFFD00` | O |
| `0xFFFE00`, `0xFFFF00` | TPU and its parameter RAM | O |

## Peripherals as the firmware uses them

**TPU.** It runs its mask-ROM functions: no microcode is loaded. The function numbers on this
mask do not follow Motorola's "A" mask. Corrected 2026-12-16 and 2026-12-17: the first reading
took them as the "A" mask's [I] and named channel 15 the crank decoder, channel 14 the cam,
and channels 4 / 5 the MAF and vehicle speed. The code says otherwise:

| Channel | Function | Role | Grade |
|---|---|---|---|
| 0 | 4 | Crank event: stamps the event time that keeps cranking alive, computes cranking spark; raised at every reference in the model | O handler; I what its pin carries |
| 1 | 5 | Tooth period for engine speed above about 500 rpm | O |
| 3 | 7 | Start-up delays; the cam input; a clock correction from words 3 and 4; word 2 checked against a ~1.4 MHz count, probably TCR2 | O; word 4's meaning and TCR2 I |
| 4, 5 | 15 | Transmission output speed, 40 pulses a turn (ch 4); the same kind of input, unused (ch 5) | O |
| 14 | 10 | Serial output: the throttle command to the TAC module | O |
| 15 | 11 | Serial input: the TAC module's answer | O |
| 2, 6–13 | 7, 14, 6, 8 | Not identified | — |

**QADC.** Externally multiplexed. Both queues run by themselves, continuous [M for the
encodings]; an emulator that converts only on the two software scans at start leaves the
firmware reading start-up values for ever.

**QSPI.** A background queue polls the external chips all the time, picked by chip-select
pattern; pattern `0xF` is shared, told apart by port C pins [O, emulated]:

| Chip | Role |
|---|---|
| Pattern `0xF`, port C bit 5 | Crank position chip: answers the tooth within the turn, 0–23; coil driver status read after it |
| Pattern `0xF`, port C bits 0–2 | Three output drivers; one carries the fuel pump relay (P0230) and the engine speed output (P0654) |
| Patterns `0xE`, `0xD`, `0xB` | Output drivers whose first word is fault status (EVAP purge and vent among them) |

**The ASIC on CS1.** The firmware halts unless `0xFFE0E0` reads `0x00A3` (an identification),
and waits on a free-running counter at `0xFFE1E4` (rate not known; 1 MHz assumed [I]). Its
interrupt (level-3 autovector) is the cylinder reference. It holds the per-cylinder fuel words,
the spark angle, the injector opening offset, the injection-end angle, frequency inputs (MAF on
channel 2, transmission input speed on channel 5), a cam edge counter and a PWM (the converter
clutch) [O]. Its channel words carry busy bits the firmware waits on [I]. Dwell and coil
sequencing happen inside it and are not decoded.

**The CS2 chip.** The range switch is on `0xFFD000` bits 7–4, the manual valve's pressure
switches on `0xFFD002` bits 2–0 [O]. While bit 6 of `0xFFD006` is clear the chip's inputs read
all low [O, emulated]. The external watchdog is at `0xFFD006` bit 7 [W: PCM Hammer].

## Diagnostics: J1850 VPW

| Fact | Grade |
|---|---|
| The PCM is node `0x10` (`J1850-10` in Patina) | O |
| At start-up it sends `68 EA 10 0A 01`, `49 92 10 01`, `88 53 10 04`, `E8 FF 10 03` (repeated) | O, emulated |
| Functional requests `68 6A F1 …` are answered `48 6B 10 …` | O, emulated |
| Mode 01 sent physically (`6C 10 F1 01 00`) is refused: `6C F1 10 7F 01 00 11` | O, emulated |
| It must hear its own frames back. Without the echo it counts frames lost, and after three it goes quiet for about 16 s | O, emulated; register meanings and the 16 s I |
| One frame per ~18 ms task, its own broadcasts first: an answer can come 0.7 s after the request | O, emulated |
| With no code stored it does not answer mode 03 at all (J1979 allows this on its older links [W]) | O, emulated |
| `09 00` answers `FC 00 00 00` (items 01–06, no ECU name); the VIN comes in five frames, the calibration IDs as 8 in 32 frames | O, emulated |
| CVNs (`09 06`) come only after a key-off: a CRC-16 over the image and its eight segments, computed in the after-run, kept in standby RAM; the PCM then powers itself down about 25 s after the key went off | O, emulated; standby RAM I |

## Engine position and speed

| Fact | Grade |
|---|---|
| A 24x crank wheel: a 15° tooth | D |
| A reference every 6 teeth (48 ÷ cylinders), at teeth 0, 6, 12, 18: 65° before each cylinder's top dead centre | O; 65° D |
| Engine speed in RAM at `0xFFA562`, rpm × 5.12: from the ASIC's tooth period below about 500 rpm, from TPU channel 1 above | O |
| Corrected 2026-12-16: the RAM word first read as engine speed (`0xFFB4A2`) is the ignition voltage, QADC channel 6 | O |
| On the cam's first rising edge the tooth (from the position chip) and the cam level place the cylinder; later cam interrupts mean lost sync | O |
| The cam test wants one new cam edge at cylinder index 1 and one at index 5; none sets P0342, more P0341 | O |
| The cam edges lie among teeth 3–7; modelled rising at crank 420°. Corrected 2026-12-17: first modelled at tooth 8 (480°), which set P0342 and P0343 | D; the P0342 / P0343 O, emulated |
| Firing order 1-8-7-2-6-5-4-3, cylinder index 0 taken as cylinder 1 | O, emulated; index 0 = 1 I |

**Engine states:** 2 stopped with the key on, 1 cranking, 3 running, 4 a stall timed out,
5 power down [O]. Cranking becomes running when speed passes a coolant table (400 rpm cold to
100 rpm hot) and enough references have come; the PCM syncs at 150 and 220 rpm [O, emulated].

## Fuel and spark (summary)

**Fuel** [O]: air per cylinder is GM's dynamic airflow model, a weighted blend of the MAF's air
and a speed-density air (a VE table by manifold pressure and speed, times a correction learned
from the MAF, held to 0.5–1.5) → base fuel at 1/14.68 → a wall-film transient correction →
× short-term trim → pulse width → one ASIC word per cylinder. The opening time for the supply
voltage is a separate word the PCM writes to the ASIC, which adds it to each pulse [I].

| Fuel fact | Grade |
|---|---|
| The pulse is 3.4 mg a ms through zero (4.2 ms for 14.35 mg at idle, 14.0 ms for 47.1 mg at full load) | D |
| The opening time is 4 ticks (0.06 ms) at 13.95 V, 29 at 10 V, 133 at 6 V | D |
| Wall film read from the PCM: X 0.08, τ ~0.09 s at idle; X 0.24, τ 0.2–0.3 s from 87 kPa up | D |
| End of injection: a coolant table while cranking, another running cold, a constant once warm | O |
| Their unit, "Lo Res Periods" in the XDF, read as degrees before top dead centre: warm 500° (closed-valve injection), cold running 315°, cold cranking 230° | unit W; degrees I |
| Two fault checks cut fuel: the SIM's registers read back against the reset table, and a background RAM test | O |

**Spark** [O]: a sum of terms (base, idle, tip-in and others), rate limited, written to the
ASIC as (65° − advance) in 1/256 of a tooth. Base spark is a high-octane table blended toward a
low-octane one by knock, both 29 × 25: rows by air per cylinder (0.08 g + 0.04 g a row),
columns by speed, 400 rpm + 200 a column to 2400 rpm (column 10), then 400 a column to
8000 rpm. Corrected 2026-12-17: the columns were first read as 200 rpm a column throughout.

| Spark fact | Grade |
|---|---|
| Spark of −3 to −10° at full load below 600 rpm is the calibration's own (high-octane table at 0.64 g: −8.1° at 400 rpm, −3.0° at 600) | O |
| A −2.5° retard for about 0.35 s after a pedal step, then fading out over 0.2 s; its trigger not traced | O, emulated; tip-in retard I |

## The throttle: a TAC module on a serial link

This calibration is drive-by-wire: the IAC stepper's codes are off and the TAC module's are on
[addresses W from the XDF; values O]. Idle air is throttle opening, sent to the Throttle
Actuator Control module. Corrected 2026-12-17: idle air was first "not found" and the model
held the plate at a fixed idle bypass [I].

| Fact | Grade |
|---|---|
| Command, 4 bytes on TPU channel 14: bits 0–9 the commanded rotation (10…`0x3F2`), a message number, status bits, a checksum | O |
| Answer, 7 bytes on TPU channel 15: accelerator pedal, plate rotation, fault flags, the echoed message number, a checksum; refused unless all of them check | O |
| PID 11 reads the plate's rotation; the PCM compares it with its command (P1516) | O |
| With no module answering it stores U0107 | O, emulated |
| The idle airflow request becomes an effective area, then a rotation through the PCM's `ETC Throttle Rotation Vs. Throttle Area` table | O |

## Sensors

Found by moving one input at a time on the emulated board and reading the OBD PIDs.

| Input | Where | What it reads | Grade |
|---|---|---|---|
| Coolant | QADC ch 20 | 1.0 V 125 °C, 2.5 V 77 °C, 3.9 V 42 °C; above ~3.95 V a second curve (a dual-range sensor whose pull-up the PCM switches) | O, emulated; dual-range I |
| Intake air | QADC ch 22 | 0.5 V 88 °C, 2.5 V 27 °C, 4.5 V −16 °C | O, emulated |
| Manifold pressure | QADC ch 57 | About 19 kPa a volt: 0.5 V 19 kPa, 4.75 V 100 kPa | O, emulated |
| Mass air flow | ASIC ch 2 (frequency) | 1500 Hz 1.58 g/s, 2800 Hz 6.36, 8000 Hz 121, 12000 Hz 417 | O, emulated |
| Ignition voltage | QADC ch 6 | 1/256 V, 25.5 V full scale; 3, 5 and 8.5 V thresholds | O |
| Oxygen sensors B1S1, B2S1, B1S2, B2S2 | QADC ch 0, 1, 2, 3 | Pin read as 4.5 × the sensor: an amplifier on the board | O; amplifier I |
| 5 V references A / B | QADC ch 16, 18 | Must read 4.41–4.72 V (P0641 / P0651); held at 4.56 V | O; held value I |
| Fuel tank pressure | QADC ch 11 | 0.1–4.9 V (P0452 / P0453); held at 1.5 V | O; held value I |
| Transmission fluid temperature | QADC ch 24 | P0712 at 7 counts or less; held at 1.97 V (~80 °C) | O; scale and held value I |

## The 4L80E it shifts

| Fact | Grade |
|---|---|
| The calibration is a 4L80E's (a type byte; the other value selects the 4L60E's tables) | O |
| Shift solenoids A and B on port E bits 2 and 3; [A, B] = [1,0] [0,0] [0,1] [1,1] for 1st–4th | O |
| Ratios from the calibration: 2.482, 1.482, 1.000, 0.750; reverse 2.077, the word beside them | O; reverse's meaning I |
| Range switch: P R N D 3 2 1 read as levels `0x60`, `0xC0`, `0x50`, `0x90`, `0x00`, `0xA0`, `0x30` on the CS2 chip | O |
| Output speed: TPU channel 4, 40 pulses a turn. Input speed: ASIC channel 5, 31 pulses a turn; the measured ratio reads 2.50, 1.48, 1.00 in 1st–3rd | O; ratios O, emulated |
| Converter clutch: the ASIC's PWM channel 0, ramped from about 33 % to 99 % over 15 s once applied | O; duty as apply I |
| Line pressure: a force motor on a driver PWM; not modelled | O |
| Axle ratio 4.10, from the calibration | O |
| Drive in D at 30 % pedal: shifts at 15.6, 26.8 and 40.5 mph by the PCM's speed (tables: 15.0, 25.4, 38.4); an earlier drive applied the converter clutch at 51.2 mph in 4th (table: 49.6) | O, emulated; table columns as throttle I |
| The PCM's vehicle speed reads 5 % under the model's; not resolved | O, emulated |

## Trouble codes seen

Each code below set, or its test failed, on the emulated board; what answers it now is in the
board definition [O, emulated].

| Code | Why | Now |
|---|---|---|
| U0107 | No TAC module answering | Answered by the modelled module |
| P0641, P0651 | 5 V references outside 4.41–4.72 V | Held at 4.56 V [I] |
| P0230 | Fuel pump relay driver: the position chip answered for every driver | Port C selects modelled |
| P0452 | Tank pressure 0 V | Held at 1.5 V [I] |
| P0342, P0343 | Cam edges at the wrong teeth | Edges moved (above) |
| P0443, P0449; P0351–P0358 | EVAP purge / vent driver status unanswered; coil driver status answered by the position chip | Answered "no fault" [I] |
| P1810 | No transmission behind the PCM | 4L80E modelled |
| P0717 | Input speed unfed once the truck moved | ASIC channel 5 fed |
| P0712 | Fluid temperature 0 V | Held at 1.97 V [I] |

Driver and coil status is answered 0 because the tests read set bits as faults [I]. A 60 s
drive then fails no transmission test. Still failing, none set as pending: P0462 (fuel level),
P0522 (oil pressure), P0622 / P1637 (generator), P0856 (traction control input), P1626 (theft
deterrent fuel enable) and a code-table entry `0xD000` [O, emulated].

## How the simulator runs it

| Part | How | Grade |
|---|---|---|
| Clock | 24 MHz, taken to come from outside the chip | I |
| ASIC | Its identification, counter, busy bits, frequency inputs, and the outputs read at each reference; not its internals | O / I as above |
| Theft deterrent | Its exchange is not decoded. To run the engine, the simulator holds its fuel disable clear in RAM for the run, never changing the image | — |
| TAC module | Follows each command with a 30 ms lag, answers 1.5 ms after it, pedal 10 at rest to 290 fully down | I |
| Plate opening; flow capacity | From the rotation through the PCM's own rotation-to-area table; 3.5 × that area fraction, fitted at idle | D; I |
| LQ4 mechanics, torque curve | Invented around the published peak (about 488 N·m at 4000 rpm) | I; peak W |
| VE, wall film, injector flow and opening time | From the PCM's own tables and figures | D |
| Injection timing | The end angle the PCM writes to the ASIC, 90° a unit | I |
| Torque against spark | A generic best-torque curve (28°); real MBT at low speed unknown | I |
| Converter, shift time (350 ms), chassis except the axle | Invented | I |
| Not modelled | Hydraulics (line pressure, pressure switches closing on it), a manual low limiting the gear, shift quality, dwell | — |

From the key [O, emulated]: it cranks, catches and idles near 715 rpm, λ 1.01–1.02, spark
14–16° (about 30 kPa in N, 41 kPa in D with the VE table); a full pedal step in D dips to about
430 rpm and pulls away at 26 mph in 4 s. The virtual car runs it in real time, about 7.5×
headroom. Corrected 2026-12-17: an idle that hunted (the model breathing 18 % better than the
calibration expects) and a stall on a pedal step were faults in the model, none in the PCM.

## Open questions

- The ASIC's clocks (counter assumed 1 MHz [I], frequency-input time clock taken as
  66.2 kHz [I]), where it counts the injection angle from, and how it sequences dwell and coils.
- What drives TPU channel 0's pin, what channel 3's word 4 measures, the roles of channels 2
  and 6–13, and the chip on QSPI pattern `0x7`.
- The drivers' other status bits; the coolant pull-up output; the 5 % vehicle speed gap.
- The tip-in retard's trigger; the other spark tables' branches; whether the P59 accepts a
  physical clear (mode 04); the theft deterrent's exchange.
- A real P59 on a bench: everything above is from one image on an emulated board.

## Related

- [Evidence grades](../concepts/evidence-grades.md)
- [Run the virtual car](../howto/virtual-car.md)
- [Bring up a controller in the simulator](../howto/bring-up.md)
- [Read an image through TunerPro](../howto/read-tunerpro.md)
