# Nissan VK56DE ECM (software 9GC4B)

The engine control module of the 2011 Nissan Armada's VK56DE 5.6 L V8, running software 9GC4B,
which no other tool's definition describes. Its processor is a Renesas SH7058 [I: not yet read
from a unit]; the 9GC4B image (1 MB) boots and runs on Patina's emulated SH7058 board [O].
Almost everything here was learned by running that image in the emulator, turning a simulated
engine for it and asking it for its own readings over OBD-II, and by reading its code with
Patina's discovery tools. The CAN protocol it shares with the VQ40DE's 9CJ3A ECM comes from
AllDogs' decode of that ECM, partly checked again in the 9GC4B. Register meanings come from a
community SH7058 header, not the Renesas manual. The software id `9GC4B` sits at `0x7000`
(also `0x8205`, `0xD15C`) [O].

**In Patina:** controller `nissan-ecm-vk56de-armada-2011` (its `[flash]` method and its `[sim]`
board, wiring and software), engine `vk56de`, message sets `nissan-legacy-pt` and
`nissan-legacy-body`, vehicle `nissan-armada-2011`, patch `nissan-9gc4b-8gear`. The image runs
in the virtual car (`patina-bench`), in simulation sessions (`sim_open` / `sim_run`) and in the technician
checks (`patina-bench --check`). Patina's flash engine reads and writes it through its own boot
loader, so far only on the emulated ECM.

**Full notes:** `notes/KNOWLEDGE.md` §2a and §2c in the repository, with every routine address
and the corrections made along the way.

Grades are explained in [Evidence grades](../concepts/evidence-grades.md). "O, simulator" is
the real firmware's behaviour against Patina's simulated engine or vehicle.

## Engine position

| Fact | Grade |
|---|---|
| Crank: ATU0 input capture A (TIA0), falling edges, vector 84; teeth 10° apart; a gap is an interval at least 1.5 × the previous one, looked for after 14 teeth | O |
| A 36-position wheel missing positions 17 and 35 ("36-1-1") gives sync and the right speed | O (a forum note also names it, W); the real tooth widths and gap layout not confirmed, I |
| Cylinder-ID cam: ATU1 capture E (TI1E), both edges, vector 100. The ECM expects groups of 1, 3, 4 and 2 edges, 90° of cam apart; a wrong sequence counts towards P0340 (above about 1000 rpm) | O |
| Corrected: first modelled as groups of 1, 2, 3 and 4, which synchronised but set P0340 from 1000 rpm. The real cam wheel is not confirmed | O, simulator; the real wheel I |
| Intake valve timing sensors: ATU4 captures TI4D (bank 1, vector 131) and TI4C (bank 2, vector 130); exactly one edge per alternate cylinder window, else P1140 / P1145 | O (I for the real wheel) |
| Firing order 1-8-7-3-6-5-4-2 | O |
| Cylinder 1's compression TDC is 245° after the tooth-0 edge: there the advance at each spark equals PID `0x0E` within 0.5°, 650–4500 rpm | O |

## Fuel and spark

| Fact | Grade |
|---|---|
| Injectors: ATU8 one-shot channels A–H = cylinders 1–8; width in 10 µs units × 3.125 | O |
| ATU8 channels O and P give 6 ms pulses every 102.5 ms; purpose unknown | O |
| Injector opening time: 0.47 ms at 14 V, 0.09 ms more per volt below (0.81 ms cranking at 10 V) | O, simulator |
| On a tip-in: a transient term (about +10 % for ~100 ms) and extra injections on single cylinders between the timed ones | O, simulator |
| Coils: the advanced pulse controller's pins PULS0–7 = cylinders 1–8. A coil charges while its pin is low (from ATU11's compare B) and fires as it rises (compare A) | O |
| Corrected: first read with the pins' arming as charge and spark, giving a "dwell" of 4.3 ms falling to 0.5 ms; the spark times were right | O |
| Scheduled dwell 4.3 ms at 650 rpm, 4.2 ms at 2000, 3.6 ms at 3500 | O |
| Advance with the engine held: −7° at 650 rpm, 31° at 1000, 40–41° above; 32° cold, 24° warm at 650 rpm | O |
| At a full charge and low speed the base calibration alone: 23° at 1720 rpm / 370 mg, −7° (its floor) at 1530 rpm / 713 mg | O |
| With no immobilizer partner on the bus no coil charges | O |

**Starting.** All eight injectors fire at once (the priming shot) once a coolant-dependent
count is reached in the start phase, which ends when the battery voltage taken at the start of
cranking reads above 13.5 V (a charging alternator) and about 110 ms have passed [O]. Cranking
fuel is about λ 0.2 at 20 °C [O, simulator]. Corrected 2026-12-16: first seen as a fuel cut; the
simulator's 14 V cranking supply ended the start phase before the priming shot.

## Air/fuel control

| Fact | Grade |
|---|---|
| Bank 1 air/fuel sensor: signal AN8, reference AN11; bank 2: AN20 and AN23. The ECM reads signal − reference, the reference clamped to 2.15–2.25 V (the sensor's floating ground) | O |
| Corrected 2026-12-16: AN11 / AN23 were first read as unknown inputs below which the ECM used a substitute lambda | O |
| Closed loop on these sensors (fuel system status 2); bank 1 is the odd cylinders | O, simulator (numbering also W) |
| Long-term trims (PIDs `0x07` / `0x09`): an 8 × 8 learned map per bank, limited to 90–110 % | O |
| Learning starts after about a minute off idle in a drive; or at once with a long-term trim outside 80–125 % | O; the second route D |
| P0101: measured over expected air must stay within about 0.6–1.4 at idle, 0.8–1.2 above, debounced 5 s | O |

## Analog inputs

Found by setting each input from 0.2 to 4.8 V and reading the ECM's own OBD-II values, and by
the codes each raises when shorted. AN3 and AN15 sit behind an external 8-position multiplexer
the firmware steps through. All [O] unless marked.

| Input | What it is | PID / codes |
|---|---|---|
| AN3 pos. 0 | coolant: 0.5 V → 123 °C, 1.0 V → 89, 2.0 V → 56, 3.5 V → 19, 4.5 V → −20 (Nissan's published curve, W) | `0x05`; P0117 / P0118 |
| AN3 pos. 1 | intake air temperature, same conversion | `0x0F`; P0112 / P0113 |
| AN3 pos. 2 | fuel tank temperature | P0182 / P0183 |
| AN3 pos. 3 | battery current: 2.5 V at 0 A, 0.245 A per count | P1550–P1554 |
| AN3 pos. 5 | power steering pressure; above about 2.2 V the ECM raises idle for steering load | P0550 |
| AN3 pos. 6 | read as barometric pressure (about 11.6 kPa per volt, 100 kPa at 4.0 V; 100 kPa substituted below 1.2 V) and as EVAP system pressure; so it is the EVAP sensor, reading absolute pressure [I]. Corrected 2026-12-17: first reported as on no input | `0x33`; P0452 / P0453 |
| AN4 | air flow: 0.5 V → 1.2 g/s, 1.0 → 3.9, 2.0 → 25, 3.0 → 83, 4.0 → 201, 4.8 → 355 | `0x10`; P0102 / P0103 |
| AN5 / AN17 | accelerator pedal D / E: 25 % per volt from 1.0 V / 50 % per volt from 0.5 V | `0x49` / `0x4A`; P2122 / P2123, P2127 / P2128, P2138 |
| AN6 / AN19 | throttle position A / B: opposite slopes, 25 % per volt, zero at 0.6 V / 4.4 V | `0x11` / `0x47`; P0222 / P0223, P0122 / P0123 |
| AN7 | throttle sensor A amplified, 4 × V(AN6) − 1.22 V | |
| AN18 | throttle sensor A again, compared with AN6 | P0605 |
| AN2 | throttle motor current, about 2.5 V at no current | P2118 |
| AN13 | throttle motor relay output (a fraction of it) | P2100 / P2103 |
| AN8 / AN20, AN11 / AN23 | air/fuel sensors bank 1 / bank 2, and their references | `0x24` / `0x28` |
| AN15 pos. 3 / AN10 | rear oxygen sensors bank 1 / bank 2 | `0x15` / `0x19` |
| AN14 | battery voltage, 8.16 V per input volt (a byte of 80 mV steps, wrapping above 20.4 V) | `0x42` |
| AN16 | EVAP purge solenoid output read back | P0445 / P0444 |
| AN26 / AN27 | knock sensors | P0327 / P0328, P0332 / P0333 |
| AN0, AN1 | monitoring inputs (AN0 reads back a port bit the firmware toggles) | P0605 |
| AN12 | a five-band switch ladder, like Nissan's cruise-control switch [I] | |

## Companion chips on the board

Each found from the check that fails without it (`[sim.board]` in the controller definition).

| Device | What the firmware checks | Grade |
|---|---|---|
| 25-series serial EEPROM on SCI2, 4 KB | keeps the P0603 counter; the after-run writes it | O |
| Three SPI chips on SCI3 | each transfer returns the previous command | O; output-driver control registers, it reads like, I |
| A chip on SCI0 | while the throttle runs, bytes `0xAA` and `0x55` by turns, else P0605 | O; what it is, I |
| A 50 Hz pulse on timer input TI3D | its period; without it P0605 | O; its source, I |
| A heartbeat on port H bit 8 | 20 checks without a change raise P0605 | O; modelled at 20 Hz, I |
| Port H bit 0 | held high, it lets the electronic throttle start | O; its source, I |
| External watchdog on port L bit 5 | toggled at least every 4 ms | O; timeout 50 ms taken, I |
| Valve timing solenoid read-backs, port J bits 9 / 8 | follow the commanded duty, else P0075 / P0081 | O |
| Key input port L bit 4; power relay hold port L bit 6 | | O |
| Park / neutral switch, port H bit 2, low in P or N | unchanged through starting and driving: P0850 after about 70 s at 90 km/h; read high in P, the start phase ends at once (no start fuel cold or after a stall) | O; Nissan's published logic agrees, W; the terminal's battery voltage in P / N (Nissan, W) is read inverted. Corrected 2026-12-17: first not found, then wired high |

**After key-off** the ECM holds its power relay, tests the throttle, the valve timing solenoids
and its EEPROM writes, seals its back-up RAM, then stops feeding the external watchdog,
expecting to be reset, about 5.5 s after key-off; a failed reset is P0605 at the next start [O].

## Electronic throttle and idle

| Fact | Grade |
|---|---|
| Idle air = warm-up terms + feedback + a learned value in back-up RAM (idle air volume learning) | O |
| The throttle's closed position is learned in the first after-run | O |
| Closed-loop idle engages after 25 × 100 ms with engine speed, the plate's air estimate and idle air steady | O |
| Warm idle: 641 rpm in Neutral, 653 rpm in Drive with the transmission and body modules on the bus; about 795 rpm with no transmission (U0101) | O, simulator |
| H-bridge motor on ATU6 PWM channels A (opens) and B (closes), cycle 320 counts | O |
| Spring rest ("limp home") calibrated at 56 counts, about 6 % open (6.2 % by the ECM's reading) | O |
| Key-on self-test: switches the motor relay and checks AN13 against AN14 (P2103, P2100) | O |
| P2101 while the plate stays off its target; P2118 follows it | O |
| After key-off: closed for about 1.4 s, swept to about half open and held, then released | O |
| Out of gear the target is capped: 0.245 at half pedal, 0.314 at full | O |
| All-zero torque bytes in the TCU's `0x174` (B0–B2) hold the throttle near idle whatever the pedal; zeros read as −400 N·m | O, simulator |
| Which of those torque values is a limit | not decoded, I |

Corrected 2026-12-16: first thought to need a chain of adaptive learning before it would open.
It opens; the simulator's held RAM had failed the ECM's RAM self-test (P0605), which stops the
throttle [O]. Corrected 2026-12-17: the self-test has three variants; one missed brought P0605
back after 9 minutes of driving (the bench's "won't rev above 1200 rpm"), as did a model spring
too weak to reach the full-pedal target (P2101, P2118); its gain is now 1.2 [I].

## Cam phasers (intake valve timing)

| Fact | Grade |
|---|---|
| Bank 1 / bank 2 timing solenoids: ATU7 PWM channels B / A | O |
| With the target at rest the timing must be within ±26 units (2 a crank degree) of rest, else P0011 / P0021 | O |
| In gear the ECM asks for up to about 30° of crank advance at moderate load | O |
| Its controller: feed-forward table, proportional and integral terms, scaled by battery voltage | O |
| The simulator's phaser: an integrating spool valve holding at 40 % duty | I |
| With it the cams follow within a few degrees at 36–43 % duty; EGR/VVT completes; no P0011 / P0021 | O, simulator |
| Corrected 2026-12-17: with fixed cams P0011 / P0021 came within about 12 s; a proportional phaser model wound the controller up to 73 % | O, simulator |

## CAN

| Fact | Grade |
|---|---|
| OBD-II on HCAN1, the powertrain bus on the diagnostic connector: `0x7DF` / `0x7E0`, answers on `0x7E8` | O |
| Received-message table at `0x976C`: 36 entries, each with an age counter (+1 per receive pass, about 10 ms) | O |
| Missing for 200 passes (about 2 s): `0x560` → U0101, `0x245` → P1212 and U1001, any other → U1001 | O |
| Codes it has but does not use under this calibration: `0x560` U1000, `0x358` U0140, `0x54C` U0164 | O |
| Reads the TCU's `0x174`, `0x176`, `0x177`, `0x560` and the body's `0x245`, `0x284`, `0x280`, `0x1A5`, `0x354`, `0x358`, `0x35D`, `0x625`, `0x342` (the gear report: [Nissan ECM ↔ TCU interface](nissan-ecm-tcu.md)) | O |
| `0x180` B0:B1 and `0x1F9` B2:B3 = engine speed × 8; air flow feeds `0x160` / `0x180`; the pedal moves `0x180` B5:B6 | O |
| Road speed only from the meter's `0x280` B4:B5 (0.01 km/h), reported as PID `0x0D`; the TCU's `0x176` does not move it (corrected 2026-12-16: the message set had B3–B5 unused) | O, simulator |
| Fuel level from `0x280` (10 bits, B2:B1); below raw 55 P0462 | O |
| P0607 is the CAN controller's self-test, at start and about 0.64 s in | O |

## Trouble codes and readiness

| Fact | Grade |
|---|---|
| Code table at `0x122E4`: 270 records, each a code and its monitor's flag bit | O |
| P0603 (back-up supply): an EEPROM counter, +3 on a start with RAM lost, −1 otherwise, reports at 10; a blank EEPROM reports it for four key cycles | O |
| P0461: the first run after a battery disconnect reports it (pending), the next does not | O |
| On a blank unit: P0603, P0461, and P1610 / P1612 (immobilizer, not investigated) | O |
| Rear O2 voltage checks P0137 / P0157, P0138 / P0158 under load | O, simulator (meanings M, SAE J2012) |
| Records with bit 2 of byte 4 set look like the readiness tests | I |

Readiness from cleared codes, driven in the VK56DE swap build [O, simulator]: misfire and components
complete from the start; fuel system and EGR/VVT after about 35 s at 90 km/h; catalyst after
about 8 minutes with coast-downs; O2 sensor and evap not in 25 minutes. Evap needs the tank,
purge and vent, not modelled (corrected below: they are modelled now). The air/fuel
delayed-response tests (P014C–P015D) are switched off by a calibration byte in 9GC4B [O]. The rear sensors' slow-response test (P0139 / P0159)
waits for the front mixture to stay on one side of the loop's target for about 25 s [O], which
the simulator's loop never gives [O, simulator].

**EVAP.** The valves' outputs [O]: the purge valve is ATU3 compare B, pin TO3B, pulsed once a
period with a width of period × duty (`0xFFFF254A`) / 4000; the vent valve is port E bit 2
(`0xFFFFF754`, mask `0x4`), high (closed) only while a leak test holds the system sealed.
AN16 reads the purge valve's circuit back.

Corrected 2026-12-17: the tank, purge and vent are now modelled (the engine definition's
`[sim.evap]`, every value [I]), and the leak test runs [O, simulator unless marked]:

- In a steady 100 km/h cruise the ECM closes the vent and draws the system down through the
  purge valve to a vacuum of about 2.2 kPa [O, code]. A vacuum at or past about 2.8 kPa ends
  the test without a judgement [O, code].
- When the vacuum holds, the ECM shuts the purge, keeps the system sealed about 28 s, opens
  the vent, and reports P0455, P0456 / P1456 and P0442 / P1442 passed.
- A leak is not judged in the drive that has it: with 0.8 mm² (about a 1 mm hole) or 10 mm²,
  neither raised a pending code.
- The EVAP readiness is still incomplete. Two of the monitor's tests have not run: record
  195 (P0456, a second very-small-leak test) and record 248 (P0451, the pressure sensor's
  performance).
- Asking for the readiness over OBD every 0.5 s delayed the test by 27 s and stopped it 1.3 s
  in.

## Reflash path

Run end to end on the emulated ECM on 2026-12-17: backup read, the 8-gear image written through
the ECM's own boot loader and read back. Never on a real ECM. AllDogs' `8hp-d40-ecm-flash`
describes the protocol on the 9CJ3A [W]; every step was found again in the 9GC4B [O].

| Step | Service |
|---|---|
| Read (engine running or not) | `10 C0`, `10 FB`, then `23 a3 a2 a1 a0 00 n` → `63` + n bytes (n ≤ `0x3F`) |
| Hand-off (engine stopped) | `10 85` → `50 85`, then `27 81` starts the boot loader; engine running: `7F 27 22` |
| Security access | `27 81` / `27 82`. Patina refuses an ECM whose loader expects a key it cannot compute |
| Erase | `31 81 82 F0 5A`, poll `31 81 01` (01 busy, 02 done); from `0x8000` on (about 8.5 s on a 9CJ3A, W) |
| Write | `34 82 a2 a1 a0 80` + 128 bytes coded as the loader expects + a CRC-16; answer ends `02` |
| Verify | `31 82 00`, `31 82 01` → `02` (the loader's sums over what it wrote) |
| Record | `34 83 00 00 00 30` + a 48-byte record + CRC (factory at `0x6F00`, dealer at `0x7000`, next `0x7100`) |
| Finish | `10 81`: the loader stops feeding the watchdog, which resets into the new software |

The loader talks on `0x7E0` / `0x7E8` and writes `0x8200` to the end of flash; it rewrites
`0x7000`–`0x8200` itself, so that span never reads back as the image. The application starts
only with `4E 48 55 F9` at `0xFFF84`. The software checks ALT and ALT2 (32-bit sum and xor
pairs) and two 16-bit sums [O]. Flash blocks: 0–7 4 KB, 8 `0x8000`–`0x1FFFF`, 9–15 128 KB [W:
npkern, the SH7058 manual]. See [Reflash a controller](../howto/reflash.md) and
[Apply a patch to an image](../howto/apply-patch.md).

## In the simulator

The board, its wiring and the wheels come from the firmware's behaviour (above). The engine's
mechanics are invented or fitted [I unless marked]: torque curve around the published 522 N·m
peak [W]; friction (Barnes-Moss); pumping loss [D]; an 8 L intake manifold; injector flow
4.6 g/s fitted to λ 1.0 at warm idle; opening time from the ECM's own compensation [O for the
times]; cold fuel as a vaporized share and an X–τ wall film [I, fitted; warm, the film the ECM's
own tip-out correction is made for]; best advance 28° at
300 mg to 16° at 800 mg; throttle spring gain 1.2 and plate inertia; cam phasers; catalysts
as 400 mg oxygen stores; a 200 A starter through 12 mΩ; battery current ripple; steering
pressure 0.3 MPa; the converter (K = 140). The immobilizer logic was not investigated; to run
the engine, the simulator holds the immobilizer's state satisfied in RAM for the run, never
changing the image.

Against this model [O, simulator] the firmware cranks at 221 rpm and runs from −30 to 88 °C
(warm within 1 s; 20 °C within about 1 s since the park / neutral switch's level was corrected, about 2.5 s before), idles near 650 rpm in closed loop, takes tip-ins
cleanly (λ peaks about 1.4), reaches 117 km/h in 25 s and stalls the converter at 2560 rpm
(not checkable: the converter is invented); released from there in Drive against the brake it
dips to about 400 rpm and idles again, and it restarts in Park after a stall. The technician checks' limits come from these
runs [O].

## Open questions

- The real crank and cam wheels' tooth widths and gap layout [I].
- What the SPI and SCI0 chips are; what drives the 50 Hz pulse, the heartbeat and port H bit 0.
- Port H bit 1: with bit 2 high it closes the throttle whatever the pedal (a brake switch? [I]).
- Inputs that feed RAM but raise no code: AN9, AN21, AN22, AN3 positions 4 and 7, AN15
  positions 2 and 6.
- Corrected 2026-12-17: the EVAP vent valve's output, listed here as unknown and inferred to
  sit behind the SPI output drivers [I], is port E bit 2, not behind those drivers [O] (see
  [Trouble codes and readiness](#trouble-codes-and-readiness)).
- What the EVAP monitor's two remaining tests (P0456's second test, P0451) wait for.
- How a real car meets the O2 sensor monitor's slow-response tests; the third long-term trim
  learning route, whose source has no known writer.
- Idle air flow: 9.8 g/s in a held run at 650 rpm, more than a warm VK56DE logs (4–6 g/s) [I].
- One run found the ECM still powered 60 s after key-off in Park, where the after-run
  otherwise ends in about 5.5 s.

## Related

- [Nissan ECM ↔ TCU interface](nissan-ecm-tcu.md)
- [Nissan enhanced (Consult) data](nissan-enhanced-data.md)
- [Evidence grades](../concepts/evidence-grades.md)
- [Run the virtual car](../howto/virtual-car.md)
- [The simulator and the virtual car](../concepts/simulator.md)
