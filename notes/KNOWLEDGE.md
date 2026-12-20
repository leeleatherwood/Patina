# Patina — Knowledge seed

What is known so far, 2026-12-15. Evidence grades: **[M]** manual / factory, **[O]** observed,
**[I]** inferred, **[D]** derived, **[W]** web source not independently verified. Corrections go
in as new entries; nothing here is silently edited. Facts about one controller live here; the
method that found them, general to any controller, is in the bring-up guide
([site/src/howto/bring-up.md](../site/src/howto/bring-up.md)).

## 1. Vehicles

A build's vehicles, and what is known about them, are in its project (`projects/`). Stock
vehicles are in `defs/vehicles/`.

## 2. Nissan VQ40DE ECM ↔ TCM interface (AllDogs decode)

Source: AllDogs Offroad's `8hp-tcu-open` (github.com/alldogsoffroad), `docs/reference/nissan-ecm-tcm-interface.md`
— bench ECM DH1 / 23710-9CF0A / software 9CJ3A / SH7058 (MY2014 Frontier) plus logs of a 2015
Frontier. **Not yet confirmed for the Armada VK56DE ECM** — expected to be the same family [I].

- Diagnostics on CAN 0x7E0 / 0x7E8, 8-byte padded frames; 1 MB ROM dumped with no security
  (`10 C0 → 10 FB → 23 <addr32> 00 <len>`) [O].
- Reflash over CAN through the ECM's own boot loader, read-back verified, stock restorable
  (AllDogs `8hp-d40-ecm-flash`) [O].
- TCM → ECM, all 10 ms [O]:
  - **0x174** (8 B): B3 low nibble = engaged gear, high nibble = target gear (equal = no shift);
    B4[3:0] rolling counter. ECM accepts gear nibbles **< 8**; ≥ 8 becomes 1st [O].
  - **0x176** (7 B): B0:B1 output-shaft speed, B2:B3 turbine speed; B6[3:0] counter [O/I].
  - **0x177** (6 B on the truck): B4 = torque-reduction level on upshifts (ECM applies it as
    spark retard, B4/256 = fraction of net torque); B5[6:3] shift type, 0xF = none [O].
  - **0x560** (100 ms): B0 ATF temp (°C + 50) [I]; pages 0x10–0x17 TCM calibration ID + CVN for
    OBD Mode 09; fault-bitmap pages must be 00 [O].
- Loss of 0x174 / 0x176 / 0x177 → U1001; loss of 0x560 → U0101 [O].
- ECM → TCM [O/I]: **0x180** (rpm, actual + demand torque as 12-bit raw·5−4000 in 0.1 Nm,
  10-bit pedal, counter), **0x182**, **0x160** (pedal with complement check), **0x1F9** (rpm).
  No checksums on the TCM→ECM frames [O].
- Gear use inside the ECM [O]: ~55 readers; 5-entry ratio table (clamped), 8-entry tables
  elsewhere; enable window gears 1–5; one top-gear test hard-coded to 4. Memory-safe for 6–7.
  → basis for the **virtual-gear** approach.

### 2a. VK56DE ECM (9GC4B) hardware use, from running its firmware [O unless marked]

Observed by booting the image in Patina's SH7058 simulator and turning a digital engine for it
(`simulate_image`); register meanings from a community header, not the Renesas manual.

- **Crank:** ATU0 input capture A (TIA0), falling edges, interrupt vector 84. 10° teeth; a gap
  is an interval ≥ 1.5 × the previous one (calibration byte 0x8B71 = 192/128), looked for only
  after ≥ 14 teeth (0x8C00). A 36-position wheel missing positions 17 and 35 ("36-1-1", which
  a forum note also names [W]) gives sync and the right speed; so does one missing 16, 17, 34
  and 35. The real tooth widths and gap layout are not confirmed [I].
- **Cylinder-ID cam:** ATU1 capture E (TI1E), both edges, vector 100. The routine at 0x2D180
  counts the short intervals in each group of edges (0xFFFF239D) and, at a group's end,
  keeps the count as the group's identity (0xFFFF2120); the next group must have
  [2, 0, 3, 1][count] (a table copied to the stack from 0x22654), else 0xFFFF2EAA counts up
  and P0340 (record 55) is reported at 0x83D8 (4; 0xA0A28, enabled above about 1000 rpm).
  So the wheel gives groups of 1, 3, 4 and 2 edges, 90° of cam apart: modelled as teeth
  rising at 0, 100, 180, 200 and 270° of cam, the first 90° wide and the rest 10°
  (`Wheel::widths`). The earlier model (groups of 1, 2, 3 and 4 teeth) synchronised but
  set P0340 from 1000 rpm. The real wheel is not confirmed [I].
- **Intake cam timing (VVT):** ATU4 captures C and D (both edges, vectors 130 / 131), each
  sampled at alternate cylinders of the firing order (1, 7, 6, 4 / 8, 3, 5, 2). The handler
  keeps the capture less ATU1's counter at the last crank tooth (0xFFFF1682, from OSBR1 at
  0x2C040) and the teeth counted since the cylinder window opened; 0xDF5CC makes them an
  angle into the window, 2 units a crank degree (0xFFFF2498 bank 1, 2499 bank 2), and
  0x9D1FE the valve timing 0xFFFF17DF / 17E0 = angle − 0x832C / 0x832D (100 / 104) + 128.
  With the target at rest (0xFFFF2513 = 0x80) it must be within 0x80 ± 26 (0x8922 /
  0x8923), else P0011 / P0021 (0x9D8C6 → 0xFFFF3D4C). Modelled with teeth 45° of cam wide
  (one edge per counted window) at −17.25° (bank 1) and +29.5° (bank 2) of cam: 0x80–0x84.
  The ECM's target stayed at rest at 2000 and 3500 rpm in the simulator, so the advanced
  side is not exercised (the cam does not move in the model).
  - **Cam phasers (2026-12-17).** Driving in gear the ECM asks for advance (0xFFFF2513 up
    to 0xBC at moderate load) and, with the cams fixed, reported P0011 / P0021 within about
    12 s. Its controller (0xDFE50): the error 0xFFFF1290 ≈ target + reading − 0x100 (the
    reading 0xFFFF17DF / 17E0 *falls* as the cam advances), an integral 0xFFFF1C78
    (0xDFF92), and the output 0xFFFF1C68 / 1C6C (0xE021E / 0xE025A: a feed-forward from
    table 0xE3E2 plus a gain on the error) scaled by the battery voltage (0xFFFF1159) into
    the duty 0xFFFF265A / B (0xE0318) [O]. The engine model now turns each intake cam wheel
    by its solenoid's duty as an integrating spool valve: hold at 40 % duty, 200° a second
    per unit of duty away from it, 0–40° of crank, back to rest below 900 rpm
    (`[sim.cam_phaser]`, wiring `phasers`) [I]. The ECM then holds the cams within a few
    degrees of its target (at 36–43 % duty), the EGR/VVT monitor completes and P0011 /
    P0021 are not reported [O, simulator]. A proportional model (duty sets the angle) made
    its controller wind up to 73 % and report them anyway.
- **Injectors:** ATU8 one-shot channels A–H = cylinders 1–8 (fired in the order 1-8-7-3-6-5-4-2);
  pulse width in 10 µs units × 3.125 → counts at φ'/32; widths over 16 bits are finished
  through the end-of-pulse interrupt. ATU8 O and P give 6 ms pulses every 102.5 ms (unknown).
- **Spark:** the coils are the SH7058's advanced pulse controller (APC) pins PULS0–7,
  cylinders 1–8, fired in the firing order. Per the hardware manual (section 12), POPCR
  (0xFFFFF700) bits 7–0 drive their pin high at ATU11's compare A (GR11A, 0xFFFFF5C2), bits
  15–8 drive theirs low at compare B (GR11B, 0xFFFFF5C4). A coil charges while its pin is
  low and fires as it rises: at start-up the ECM raises all eight (POPCR 0xFF, 0x28FC6);
  each tooth (0x2C700…) it sets GR11B to the coming coil's charge start (0x2C9E2 / 0x2CA9E,
  or the tooth itself, 0x2C908) and arms that coil's bit in the high byte (0x2CA08 / 0x2CAC4 /
  0x2C93C), then sets GR11A to its spark (0x2C802: a tooth count, 0xFFFF164A, then the tooth
  period × a fraction) and arms its bit in the low byte (0x2C820); each compare's interrupt
  clears its byte again (0x2EB56, 0x2EBFA). Vector 136 (0x2EF00) ends a charge at once
  (GR11A = TCNT11 + 2) only for a pin it reads low, through the ports: PULS0–4 on port D bits
  8–12, PULS5 on port B bit 15, PULS6 on port D bit 13, PULS7 on port G bit 0 (0x2EFA2). The
  chip model drives the pins (`Sh7058::puls`, pin events "PULS0"–"PULS7") and the read-back;
  the engine model charges on the fall, fires the coil's own cylinder on the rise
  (`coil_active_low`) and logs the dwell. Scheduled dwell, compare B to compare A: 4.3 ms at
  650 rpm, 4.2 ms at 2000, 3.6 ms at 3500. With cylinder 1's TDC 245° after the tooth-0 edge
  (`tdc`), the advance at each compare A is what the ECM reports over OBD-II (0x0E), within
  0.5°, from 650 to 4500 rpm (−7° held at 650, 31° at 1000, 40–41° above): so that is where
  the firmware places TDC. (Read earlier as the coils themselves, POPCR's arming and clearing
  looked like charge and spark: the spark times were right, as compare A's interrupt clears
  the byte, but the "dwell" was the time from arming to the spark, 4.3 ms at 650 rpm down to
  0.5 ms at 3500.)
  Arming the charge (the high byte) needs 0xFFFF47D4 bit 7 clear (0x2C92C, 0x2CA00, 0x2CABC).
  That bit follows the immobilizer (NATS) state: with no immobilizer partner on the simulated
  bus the firmware holds it set (writing 0x8A each loop at 0xDDEC4 / 0xDEC4C / 0xF506A), so no
  coil charges. The NATS logic itself is left alone. To run the engine in the simulator, hold
  0xFFFF47D4 bit 7 at 0 — the valid-key state — with `simulate_image`'s `hold_ram`
  (`Machine::pin_byte`, which keeps the masked bits through every write, race-free); the coils
  then fire. It holds this run's RAM only, never the ROM — an emulator affordance (the ECM
  can't be driven from outside this way on the vehicle), not an immobilizer delete. Held so,
  the ECM cranks the engine, catches, and settles to a steady ~1210 rpm fast idle on its own
  combustion (4° advance, 4.35 ms dwell, lambda ~1.15).
- **0x180 B0:B1 and 0x1F9 B2:B3** = engine speed × 8.
- **Analog inputs** (A/D channel = ADDR register index). Found by setting each input from 0.2
  to 4.8 V with the engine held and asking the ECM for its own readings over OBD-II (service
  01 on 0x7DF, answers on 0x7E8; the simulator answers once HCAN's IRR receive flag is
  modelled), and by listing the RAM words, CAN fields and spark advance that follow each:
  - **External analog multiplexer** in front of **AN3** and **AN15**: its position is port
    register 0xFFFFF74E bits 15–13; the routine at 0x2A79C steps it through all eight
    positions, sampling both inputs at each and storing them per position (0xFFFF1DD4 area).
  - **AN3 position 0 coolant** (OBD 0x05), **position 1 intake air** (0x0F; the same
    conversion, table 0xE38E): 0.5 V → 123 °C, 1.0 V → 89 °C, 2.0 V → 56 °C, 3.5 V → 19 °C,
    4.5 V → −20 °C — Nissan's published coolant curve [W] — moving the advance (32° cold,
    24° warm at 650 rpm) and 0x551 B0. **Position 6 barometric pressure** (0x33): about
    11.6 kPa per volt, 100 kPa at 4.0 V; below 1.2 V the ECM substitutes 100 kPa.
  - **AN4 air flow** (0x10): 0.5 V → 1.2 g/s, 1.0 V → 3.9, 2.0 V → 25, 3.0 V → 83, 4.0 V → 201,
    4.8 V → 355 g/s. It feeds load and torque (0x160 / 0x180).
  - **AN14 battery** (0x42): 8.16 V per input volt, held in a byte of 80 mV steps that wraps
    above 20.4 V (an unwired 2.5 V reads 0 V).
  - **AN6 / AN19 throttle position A / B** (0x11 / 0x47): opposite slopes, 25 % per volt,
    zero at 0.6 V / 4.4 V. **AN5 / AN17 accelerator pedal D / E** (0x49 / 0x4A): AN5 25 % per
    volt from 1.0 V, moving 0x180 B5:B6; AN17 50 % per volt from 0.5 V (the half-voltage track).
  - **AN8 / AN20 bank 1 / bank 2 air/fuel sensors** (0x24 / 0x28, lambda and volts): lambda
    0.68 at 1.0 V, 0.76 at 1.5 V, 0.90 at 2.0 V, 0.98 at 2.2 V, 1.26 at 2.5 V, 1.85 at 2.8 V,
    at least 2 above. **AN11 / AN23** go with them: below about 2 V the ECM reports a fixed
    lambda (1.47; with the engine fired, 1.05) for that bank, and AN11 below 0.5 V drops the
    advance to about 4° [O]; what they are electrically is not known. (2026-12-16: they are
    the sensors' reference — the ECM reads signal − reference — see "Air/fuel feedback" in
    the warm idle notes below; the λ per volt above was measured with them at 2.5 V, which the
    ECM clamps to 2.25 V.)
  - **AN15 position 3 / AN10 bank 1 / bank 2 rear oxygen sensors** (0x15 / 0x19: the input
    voltage, out of range above 1.275 V).
  - **AN12 switch ladder**: decoded into five voltage bands (0–0.53, 0.92–1.39, 1.9–2.26,
    2.89–3.17 and 3.92–4.1 V; table 0x2512C) by the routine at 0xF5600, like Nissan's
    cruise-control steering switch (MAIN, CANCEL, SET/COAST, RESUME/ACCEL, none) [I]. AN1 is
    read in the same routine.
  - **AN15 positions 0 / 1** are read with the bank 1 / bank 2 air/fuel sensors (routines
    0x5DD04 / 0x5DC22) [I].
  - **AN3 position 2 fuel tank temperature**: P0182 / P0183 with it shorted low / high.
  - **AN3 position 5 power steering pressure**: P0550 (record 59) at 0 or 5 V. Stored at
    0xFFFF1E00, a quarter of it at 0xFFFF185C; at or above 114 (about 2.2 V; back below
    104, cal 0x897E / 0x897F) 0xFFFF47B9 bit 1 is set (steering load: idle up) and the
    idle speed feedback stays off. Unmodelled, it read 2.5 V. The engine model gives it
    0.5 V + 0.4 V per MPa, 0.3 MPa by default [I].
  - **AN16 EVAP purge solenoid circuit** (the output's voltage read back): P0445 at 0 V,
    P0444 at 5 V.
  - **AN18 throttle sensor A again**: the check at 0x9F890 compares it with AN6 and raises
    P0605 when they differ by 23 counts or more (a monitoring copy of the same sensor).
  - **AN0 reads port 0xFFFFF74E bit 4 back**: the firmware toggles that bit every check
    (0x9F930, through 0x42CE0) and counts a fault when AN0 does not follow (high above 200,
    low below 150, in counts / 4; 0x9F75E, 0x9F82C) — P0605.
  - Trouble codes confirm the pedal and throttle inputs: AN5 P2122 / P2123, AN17 P2127 /
    P2128 (both P2138), AN6 P0222 / P0223, AN19 P0122 / P0123.
  - **AN7 throttle sensor A amplified**, 4 × V(AN6) − 1.22 V (fine resolution near closed,
    saturating at 5 V from about 24 % opening): the throttle routine averages AN6, AN7 and
    AN18 together (0x40C90); positions 64 × (AN6 − 120) and 16 × (AN7 − 230) counts
    (0x40DE4, 0x40E1A), the 120 and 230 being learned offsets the firmware defaults to when
    the EEPROM holds none (0xF0A08). Left at 2.5 V the ECM holds the plate shut at idle.
  - **AN2 throttle motor current** (about 2.5 V at no current): read into 0xFFFF2922, which
    must sit in 115–139 with the motor off (P2118 otherwise; 0xD5578). Not in the control
    loop.
  - **AN13 throttle motor relay output**: see the electronic throttle below.
  - Not identified (no code within 10 s shorted low or high, no OBD reading): AN1,
    AN11, AN22, AN23, AN26, AN27, AN3 positions 4 and 7, AN15 positions 2 and 6 (the
    rear O2 and air/fuel diagnostics need a running engine, so these may still be
    sensors whose checks did not run). AN9, AN21, AN15 positions 4, 5 and 7 are not used;
    AN24, 25 and 28–31 are not read. The trouble-code table (0x122E4: 270 records of the code
    and its monitor's flag bit) names what else to expect: knock sensors (P0327–33), sensor supply (P0643). Fuel level
    comes over CAN from the meter on these trucks [W] (P0462 with nothing sending it).
- **Companion devices on the board** (`[sim.board]` in `defs/controllers/nissan-ecm-vk56de-armada-2011.toml`), each found from the check that
  fails without it:
  - three SPI chips on SCI3 (clock-synchronous), selected low by 0xFFFFF74E bits 5, 6, 7. The
    firmware sends each the commands of its table at 0x233F0 (21 entries of select register,
    select bit, command word, result and copy pointers) and checks that the next transfer to
    the same chip returns the previous command (0x43230) — modelled as 16-bit shift
    registers (output drivers' control registers, it reads like) [I];
  - a 50 Hz pulse on TI3D (ATU3 capture D, falling edges, 128 cycles a count): the capture
    interrupt (0x31210) rearms a 20-tick timeout and stores the period (0xFFFF4656, 5625–6875
    counts accepted); without it P0605 (0x9EFBA) [I for what drives it];
  - a monitoring chip on SCI0 (clock-synchronous, no select): each byte the firmware
    receives is stored (0xDD4F4); while the electronic throttle runs, a check (0xD6A7A)
    counts unless they are 0xAA and 0x55 by turns, and raises P0605 at 10 — modelled as a
    device answering 0xAA, 0x55, … (`chip::Repeater`) [I for what the chip is];
  - port H bit 0 (0xFFFFF72C) held high: an input that lets the electronic throttle start
    (0x3AE88 → 0xFFFF47D1 bit 3) [I for what drives it];
  - port J bits 9 / 8 (0xFFFFF76C): the bank 1 / bank 2 intake valve timing solenoids'
    outputs read back (0x3AED6 → 0xFFFF2A61), low while a solenoid is on. The solenoids are
    driven by ATU7 PWM channels B (0xFFFFF592) and A (0xFFFFF590), cycle 0x101D (0xFFFFF58A /
    0xFFFFF588), the duty from 0xFFFF265A / B (0xE06D4). A mismatch with the commanded state
    (0xFFFF3C80/81, 0x9E030: duty 0 off, 0xFF on) counts to P0075 / P0081 (0x9DF4E,
    0x9DFC6); the after-run commands both fully on to test them. Modelled as `PwmSense`: low
    while the duty is at least half the cycle;
  - port H bit 8: a heartbeat from another chip on the board. The firmware samples port H
    every 10 ms (0xF56E6, two reads that must agree) and restarts a 100 ms timer
    (0xFFFF4ABD) on each change of bit 8 (0xF5794). While 0xFFFF47B1 bit 7 is set (a supply
    reading 0xFFFF3D68 of at least 125 × 4, and port H bit 3; 0xF574E) it counts 20 checks
    without a change to P0605 record 110 (0x9E978); with the bit clear it expects no change.
    Modelled as a 20 Hz square wave (`PinWave`) [I for what drives it and how fast];
  - port L bit 5 feeds a watchdog outside the processor (toggled at least every 4 ms). The
    after-run's last check (0xBC550, P0605 record 95) masks interrupts and stops feeding it
    for 400 ms (200 × 20000 ATU0 counts), expecting to be reset: it clears 0xFFFF6464 bit 0
    first and sets it only if it is still running afterwards; the next start reports that
    (and, with the key on, repeats the test). Modelled as `sim::Watchdog`: unfed for 50 ms
    after key-off, the board powers down (the reset lets the power relay output go)
    [I for the timeout];
  - the AN0 loopback and the AN18 throttle copy above.
- **Electronic throttle** (the rig's `throttle_motor`: `[sim.wiring]` + the engine's `throttle_body`):
  - the motor is an H-bridge on ATU6 PWM channels A (0xFFFFF510, opens) and B (0xFFFFF512,
    closes), cycle 320 counts. The direction comes from the position controller's sign
    (0xFFFF3DD9: 0xF0 / 0x0F); its target is 0xFFFF46BE (/ 4: 0xFFFF29BE's units) and the
    plate's position 0xFFFF2AD0;
  - the spring's rest ("limp home") position is calibrated at 56 counts (0x8C26), about 6 %
    open; the controller feeds forward about 0.105 duty a count below it, so the model's
    default spring below rest is stiff and its return spring above rest soft;
  - key-on self-test (state counter 0xFFFF44C2, 0xD6340): relay off at state 5 (AN13 at
    least 37 below AN14, raw / 2 units; P2103 otherwise), the relay switched on by port F
    bit 10 (0xFFFFF74E, 0xD66A0) at state 10, AN13 still 37 below AN14 at 14, AN13 at least
    37 at 16 (P2100 otherwise), then ready (0xFFFF48EE bit 2). AN13 reads a fraction of the
    relay's output: about half of AN14 is modelled [I for the divider];
  - P2101 (record 76) counts while the plate stays above or below its target (0xD570C);
    P2118 follows it whenever P2101 is set (0xD5664).
  - After key-off the ECM drives the plate fully closed for about 1.4 s, then sweeps it to
    about half open and holds it (a ramp in 0xFFFF4552, 0xEF8E2) with a feed-forward that
    grows with the opening (× 0x70A a count above rest), then lets it return to rest. The
    P2101 count runs during the sweep (armed by 0xFFFF2870, blanked only while 0xFFFF47B3
    bit 6 is set). With a return spring that is too soft the feed-forward over-drives the
    plate, the drive saturates both ways and P2101 is reported; spring gains 0.6–0.8 hold
    it (0.7 modelled; 0.55 brings another record, 60).
  - In the simulator the ECM holds the plate at its target: about 5.5 % at idle with the
    engine held at 650 rpm (OBD 0x11), more with the pedal pressed.
  - **Full throttle in gear (2026-12-17).** On the bench the engine "would not rev above
    1200 rpm": with the pedal down in D the plate stopped at 0.747 (duty 0.98), short of the
    ECM's target 0xFFFF46BE 0xB5C (/ 4: 727 counts; the plate reads about 822 counts per
    unit, 0xFFFF2AD0), and within a second the ECM reported P2101 (records 71 / 76) and
    P2118 (record 206) and stopped the throttle: drive 0, the plate at its rest 0.062 until
    the next key cycle, the engine near 800–880 rpm. The model's motor could not open the
    plate further: settled opening = rest + gain × duty, so gain 0.7 ends at 0.762. Out of
    gear the ECM caps the target (0.245 at half pedal, 0.314 at full), so P and N never
    reached it. The spring gain is now 1.2 [I]: the key-off sweep (above) passes without
    P2101 at every gain from 0.7 to 1.2 since the plate was given inertia, and full pedal
    holds the target at 0.68 duty [O, simulator]. That supersedes the 0.6–0.8 above.
  - The same runs showed the engine turning slower with more pedal against the brake
    (1720 rpm at 20 %, 1530 at 50 %). The ECM's own advance falls at a full charge and low
    speed: 23° at 1720 rpm / 370 mg, −7° (its floor, 0xFFFF1239) at 1530 rpm / 713 mg,
    +2° at 2175 rpm. The final advance 0xFFFF1238 (OBD 0x0E reports cal 0x83D0 −
    0xFFFF1242, a copy) is built at 0x50236 from 0xFFFF134E (0x4FFA0: stepping one degree a
    pass towards 0xFFFF256F, a snapshot of 0xFFFF2615 in the block 0xFFFF25BE →
    0xFFFF2518 copied at 0x213E8), which is 0xFFFF19D4 = 0xFFFF25BF + 0xFFFF25FA − 64 −
    0xFFFF25C6 − 0xFFFF1352 − 0xFFFF16E6 + 0xFFFF134C off idle (0x4E578; at idle
    0xFFFF25F7 − 0xFFFF25C6): only 0xFFFF25BF (0x46 → 0x37) and 0xFFFF25FA (0x1C → 0x11)
    moved, so it is the base calibration, no correction or torque request (0x177 B4 = 0)
    [O]. The engine model took its best advance as 28° at any charge, so −7° left 40 % of
    the best torque; it now falls from 28° at 300 mg to 16° at 800 mg (`mbt_by_air`) [I].
    Against the brake: 1720 rpm at 20 % pedal, 2465 at 50 %, 2560 at full (converter
    310–335 N·m); driving off: 117 km/h in 25 s, to 5435 rpm in 2nd [O, simulator]. The
    converter (K = 140) is invented; no published stall speed for the RE5R05A was found to
    check 2560 rpm against.
  - Under load the ECM also reports P0137 / P0157 (records 141 / 142) and P0138 / P0158
    (139 / 140) [O, simulator]; by the standard meanings, the bank 1 / bank 2 rear oxygen
    sensors' low and high voltage checks [M, SAE J2012]. Not looked into: the model's rear
    sensors may not answer load the way the ECM expects.
- **CAN timeouts:** the ECM's received-message table (0x976C, 36 entries of identifier << 5)
  has an age counter per message (0xFFFF4123 + 10 × entry, byte 1), +1 every receive pass
  (about 10 ms), reset when the message arrives; at 200 (about 2 s) the check (0x9FB92)
  reports it: the TCU's 0x560 as U0101, 0x245 as P1212 and U1001, any other as U1001 (a few
  identifiers have codes of their own under calibration conditions this one does not meet:
  0x560 U1000, 0x358 U0140, 0x54C U0164). With the mock transmission (0x174 / 0x176 / 0x177 /
  0x560) and `defs/messages/nissan-legacy-body.toml` on the bus (0x245, 0x284, 0x280, 0x1A5,
  0x354, 0x358, 0x35D, 0x625, 0x342: what the ECM reads from each is in its notes), none
  is reported.
- **Readiness monitors in the simulator (2026-12-17).** Driven in the VK56DE swap with the
  `drive` example (`readiness`: mode 01 PID 01 over the diagnostic bus), from a state with
  the codes just cleared [O, simulator]:
  - fuel system and EGR/VVT complete after about 35 s of steady 90 km/h cruise (5th, locked,
    1500 rpm); catalyst after about 8 minutes of 90 km/h cruise with coast-downs to 70.
    Misfire and components were already complete.
  - O2 sensor and evap did not complete in 25 minutes, including 2000 rpm cruise at
    120 km/h with ten fuel-cut coast-downs. The rear O2 voltage tests pass (records
    137–142 → 0x000400, which appears to mean "passed this trip": P0420 / P0430 took it
    when the catalyst monitor completed) [I]; the air/fuel sensor response tests (P0133 /
    P0153, records 215–218; P014C–P015D, 253–260) and the rear sensors' slow response
    (P0139 / P0159, 241 / 242) never ran. Their enabling conditions are not known yet.
  - Evap (P0455, P0456, P0442, P0451: records 47, 186, 188, 195, 248) needs the EVAP
    system's pressure sensor, purge and vent valves, none modelled. The pressure sensor is
    not on AN1, AN11, AN22, AN23, AN26 or AN27 (none raises P0452 / P0453 at 0 or 5 V in
    40 s); it may be one of the multiplexed inputs.
  - Records whose byte 4 has bit 2 (0x04) set look like the readiness monitors' tests
    (P0420, P0455, P0441, P0137–39, P0133, P014C–P015D, P0128, P0111…); 0x10 also marks
    circuit checks (P0443, P0130) [I].
  - Driving raises codes the model cannot satisfy: P0011 / P0021 (intake cam timing,
    records 177 / 178: the model has no cam phasers following the timing solenoids) and
    P0850 (park / neutral switch, record 20: no switch input modelled), pending in the
    first drive, confirmed in the second. P0011 / P0021: fixed the same day (cam phasers,
    §2a valve timing).
  - P0850 is still reported after about 70 s at 90 km/h. Not found yet: its input. Port H
    (0xFFFFF72C) bits 1–15 all held high from D kept it away, but also capped the throttle
    and kept the transmission in 1st; no single bit does. Bits 1 and 2 high together close
    the throttle whatever the pedal, like the two brake switches (brake overrides pedal)
    [I]. The P0850 check itself is not located; its record's flag field (0x09, 0x01) does
    not map onto the fault bits at 0xFFFF644E the way P0011's does.
  - **P0850, found (2026-12-17).** The park / neutral switch is port H bit 2 (0xFFFFF72C):
    read at 0x3AD60 into 0xFFFF48BB bit 1 (config byte 0x8CC6 bit 1 clear selects bit 2;
    set, it would read bit 4) and reported in the status byte 0xFFFF3968 bit 2 (0x314DE)
    [O]. Held at one level through a drive the ECM reports P0850 after about 70 s at
    90 km/h; held high from the shift into D (a change) it does not (85 s) [O, simulator].
    That fits Nissan's published logic, "the PNP signal does not change while starting and
    driving" [W]. The level in P / N (battery voltage, from Nissan's service information
    [W]) is not confirmed: the ECM's control does not tell the levels apart in these runs.
    The board's `switches` now carry it (`park_neutral`), set from the selector by the
    vehicle (`Drive::switches`); a 100 s drive sets no P0850.
  - **The park / neutral switch's level, corrected (2026-12-17).** The port reads **low in
    P or N** [O], not high as wired above (the terminal's battery voltage in P / N [W] is
    read through an inverting input). The start phase tells the levels apart: 0xFFFF48BB
    bit 1 (the switch, set with the pin high) clears 0xFFFF2672 bits 2 and 3 (set in D and
    R with the pin high: 0x0C), and the start-phase routine ends the start (0x3B4A6 →
    0x3B56C: 0xFFFF26E9 bit 5) while injection is enabled (0xFFFF47BC bit 7) unless
    0xFFFF2672 bit 3 is set (or cal 0x8B0B bit 7, clear in the 9GC4B). With the pin high
    in P [O, simulator]:
    - a fresh unit at 20 °C never fired (no start fuel, back to 0 rpm), where the cold-start
      runs of 2026-12-16 (made before the switch was wired, the pin then low) ran in about
      3 s;
    - after a stall in D the ECM, moved to P, ended the start phase with the engine
      stopped, and cranking in P gave no start fuel: it caught only on the port film and
      died. Kept in D (cranking allowed in the simulator) it restarted.
    With the pin low in P / N both start: 20 °C runs within about 1 s, fast idle 1480 rpm at
    2.5 s, 1224 rpm at 30 s; after the stall in D, P and the starter it fires its priming
    shot and runs. A 100 s drive following the selector still sets no P0850 [I: not rerun
    for 100 s; the technician checks' drive raises none].
  - Port H bit 1 and 2 high together close the throttle whatever the pedal (the earlier
    sweep): with bit 2 the switch, bit 1 is another input; what it is is not known.
  - **The O2 sensor monitor's tests (2026-12-17)**, found by their reports: each test calls
    0x88960 (fail) and 0xCCD98 (pass, it appears) with its record [O]:
    - P014C–P015D (A/F sensor delayed response, records 253–260): judged at 0xB0CBC from
      four counters at 0xFFFF2DA2 against cal 0x8E94, reported at 0xB0A1E (fail) /
      0xB0A8E (pass). The module computing them (0xAD488, 0xAEB7A, 0xB0824, called at
      0xA9C64) runs only when cal byte 0x11BFE has a bit set; in 9GC4B it is 0, so these
      tests never run in this calibration [O]. Whether the readiness bit waits for them is
      not known.
    - P0133 / P0153 (A/F sensor slow response, records 215–218): reported at 0xA36DC from
      pass / fail flags 0xFFFF335C / 0xFFFF33A1, set inside the compiled module 0xAA0A8
      (called at 0xA9B6A; runs: cal 0x11BE0 = 0xF0). The flags stayed 0 at steady 60, 100,
      120 and 140 km/h and through coast-downs with fuel cut of up to 6 s [O, simulator];
      the module's enabling inputs are not worked out.
    - P0139 / P0159 (rear O2 slow response, records 241 / 242): judged in 0x96C30 (called at
      0x948DC / 0x948E2), enabled per bank by cal 0x11BF9 bits 1 / 0 (0x13: both). It
      builds a "not ready" mask; in the drives two bits stay set: 0xFFFF384F needs
      0xFFFF24D1 bit 0 or 1 (written by the compiled model at 0x605A4), and 0xFFFF2610 (a
      word per bank, from a floating-point model at 0x67B3C: value × 2560) must reach 0x280.
      Both stay 0 through cruise and coasts [O, simulator]; what they represent is not
      known.
  - **The rear O2 slow-response test's two blockers, traced (2026-12-17):**
    - 0xFFFF2610 ≥ 0x280 comes with a long drive. Its chain: the float model's flag
      0xFFFF9955 needs 0xFFFF478C ≥ 38 (cal 0x8DCE / 64). 0x478C is latched at 0xB9152
      from 0xFFFF39C6, which follows 0xFFFF397C = (0xFFFF29B2 − 50) × 64 (0xB8F7E), or a
      filtered model of it once 0xFFFF4894 bit 5 is set. That bit is set at 0xB8DA0 when
      0xFFFF395C passes 0xFFFF390C. 0x395C is integrated at 0xB8C72 from air flow × (0xFFFF39CC
      − cal 0x8C2A): an exhaust or catalyst warm-up estimate [I]. 0x29B2 / 0x29B1 are the
      block-copy mirrors of 0xFFFF2ACA / 2AC9 (written at 0x3BD08 from a table of the intake
      temperature). From a warm start at 100 km/h, 0x4894 bit 5 came at about 100 s and 0x2610
      reached 0x9F8 by 140 s [O, simulator].
    - 0xFFFF24D1 needs a 25 s timer. 0xFFFF936C is latched (0x62378) when the timer at
      0x6228A completes: routine 0x2789A, counter 0xFFFF92EC, limit 0xFFFF933C = cal 0x8853 ×
      10 = 2540 passes. The timer counts while 0xFFFF9263 is set (cleared in fuel cut). It
      restarts whenever 0xFFFF925F rises (previous value in 0xFFFF92C3). 0x925F (0x62406) is
      set when bank 1's measured air/fuel ratio 0xFFFF473E falls below the closed loop's
      target 0xFFFF4788 (read by the fuel feedback at 0x46BBC, 0x4D4DA, …). 0x473E is ×500
      AFR, copied from 0xFFFF9034, which is table 0xF7FE (axis 0x10A0C) of the A/F sensor
      reading 0xFFFF2D60 plus corrections (0x41248) [O]. So the timer needs the front
      mixture to stay on one side of the target for 25 s without fuel cut. In the simulator
      the closed loop holds the reading on the target (14.61 / 14.64 against 14.62, one A/D
      count either side), so the timer restarts every second or so in steady cruise
      [O, simulator]. How a real car gets 25 s on one side (a deliberate rich or lean
      period, or a target the loop does not track) is not known [I]; the A/F slow-response
      module (0xAA0A8) and the target model (0x66xxx) are where to look next.
    - P0139 / P0159 are also records 137 / 138 (137–142: P0139, P0159, P0138, P0158,
      P0137, P0157). In a drive where the rear sensors kept the last burn's reading through
      fuel cut (the model before the change below), both went 0x000000 → 0x00C04B after a
      coast; that looks like a slow-response fail [I]. With the sensors seeing air in fuel
      cut they stay 0x000000.
  - **The simulator's exhaust, corrected (2026-12-17).** Until now an oxygen sensor kept the
    last burn's lambda through fuel cut (the port film's trace of fuel made every
    cut-off firing a misfire, and misfires were not shown to the sensors), so the front
    sensors read stoichiometric in every coast. Now every firing's exhaust reaches them
    while the engine turns. A bank's sensor mixes its cylinders' exhaust by fuel over air
    (air alone counts as zero fuel). The rear sensors read the gas after a catalyst modelled
    as an oxygen store (`[[sim.catalysts]]`: 400 mg, buffered lambda 0.985–1.005, both
    [I]). In steady cruise the stores drain toward empty (the closed loop runs a touch
    rich); a coast fills them in a second or two [O, simulator].
  - **EVAP pressure sensor: not found (2026-12-17).** No unidentified A/D input (AN1, 2, 9,
    16, 21, 22, 24, 25, 28–31; AN3 positions 4 and 7; AN15 positions 0–2 and 4–7) raises
    P0452 / P0453 at 0 or 5 V in 40 s of idle. A RAM diff at 0 vs 5 V (key on, engine
    stopped, deterministic) shows what each feeds: AN9 / AN21 → 0xFFFF3D56 / 3D54 (and
    1DE4 / 1DE2), AN22 → 0xFFFF110C / 1194 / 45B3, AN3 position 4 → many (0xFFFF10F8,
    113E–1143, mirrored at +0x88), AN3 position 7 → 0xFFFF2AAD, AN15 position 2 →
    0xFFFF2AAC (and the logger at 0x97CEC with 0xFFFF2610 and the battery), AN15 position 6
    → 0xFFFF1164 / 11EC, AN16 → 0xFFFF2D2E; AN24, 25, 28–31 feed nothing [O, simulator].
    The EVAP module (0xBD000–0xC6000) reads 0xFFFF111E throughout, which only the start-up
    data copy writes (0xD340): a constant, not the reading. The P0452 / P0453 reports are
    at 0xBEC44 / 0xBEC6A, from 0xFFFF26A7 bit 0 / 0xFFFF26A8 bit 7.
  - **EVAP pressure: AN3 position 6, the input read as barometric pressure (2026-12-17).**
    Correction to the entry above: the EVAP module's 0xFFFF111E is not a constant. The
    copy at 0x20F0E (through 0x22050) refreshes 0xFFFF10E0–0xFFFF1167 from 0xFFFF1168–11EF
    every pass, and 0xFFFF11A6 (copied to 0x111E) is filtered at 0x3FF08 from 0xFFFF1DF6
    (× 64, weight cal 0x8322). 0x1DF6 is AN3 stored by the multiplexer routine's step 7
    (0x2A9DC). Each step reads AN3 at the position the previous step set: step k sets
    position k (port 0xFFFFF74E bits 15–13, e.g. 0x4000 at step 2, 0xC000 at step 6), so
    step 7 holds **position 6**. The stepping is skipped for a pass whenever the scheduler
    flag 0xFFFF84B9 bit 4 is set (0x2AAC6 → 0xFFFF1783) [O]. P0452 / P0453 (records 182 /
    183) are judged at 0xBF604 on the high byte of 0x111E: below cal 0x8544 (0x16, about
    0.43 V) low, at or above cal 0x8543 (0xF6, about 4.8 V) high, once 0xFFFF29B0 ≥ cal
    0x857F and 0xFFFF109A ≥ cal 0x8590 [O]. The same input is what reads as barometric
    pressure (PID 0x33, 100 kPa at 4.0 V). So the VK56DE ECM's EVAP system pressure sensor
    reads absolute pressure, and the ECM takes the barometric pressure from it [I]: the
    "barometric" sensor of the definitions is the EVAP sensor, and the leak tests will see
    only atmospheric pressure until the tank, purge and vent are modelled. (The judging
    routine keeps the reading in 0xFFFF345B; the flags are 0xFFFF26A7 bit 0 and 0xFFFF26A8
    bit 7, set at 0xBF638 / 0xBF662.)
  - **The EVAP valves' outputs (2026-12-17), partly.** AN16 reads back the purge solenoid
    (P0444 / P0445, records 170 / 171). The vent valve (P0447, records 48 / 185) is reported
    from the output-driver checks at 0x33E0C, among the outputs the firmware drives through
    its SPI shift registers [I]; which bit it is is not found.
  - **The EVAP valves' outputs, found (2026-12-17).** Correction to the entry above: the
    vent valve is not behind the SPI drivers. It is port E bit 2 (0xFFFFF754, mask 0x4),
    written at 0x42D7E from 0xFFFF4906 bit 2; high (closed) only while the leak test holds
    the tank [O]. The purge valve is ATU3 compare B, pin TO3B (GR 0xFFFFF4A4): the routine
    at 0x6F150 sets TIOR 0xFFFFF4AB to raise the pin at a match (GR = TCNT + 2), then to
    lower it the pulse width later; the width 0xFFFF2144 = period 0xFFFF2140 × duty
    0xFFFF254A / 4000 (0x6F0C8; at least 125, none at a duty of 0), pulsed while
    0xFFFF26EF bit 7 (set periodically at 0x6ED90) [O]. The duty is about 0x0E5F (92 %) in
    a 100 km/h cruise [O, simulator]. The SPI smart-driver table at 0x233F0 (20-byte
    entries) sends constant commands, diagnostic reads: the outputs themselves are port and
    timer pins [I].
  - **The EVAP leak test (2026-12-17)**, run in the simulator with the EVAP system modelled
    (`[sim.evap]`, all [I]) [O, simulator unless marked]. In a steady 100 km/h cruise the
    ECM sets 0xFFFF4827 bit 6 (0xC47AC), closes the vent and draws the tank down through
    the purge valve: the duty 0xFFFF254A ramps 0x14 every 250 ms to 0x230, then follows a
    PI loop (0xC4ECE; error 0xFFFF2FF2 offset by 0x8000, integral 0xFFFF389E capped at cal
    0x8820 << 8, gains from cal 0x85D5 / 0x8953) on the vacuum = (0xFFFF2DDE − 0xFFFF111E)
    × cal 0x8950 (112) / 32 (0xBE7F0), to the target 0x2800 (cal 0x923C + 4, or + 8 by
    0xFFFF487A bit 7: the same value), about 2.2 kPa [O, code]. A vacuum at or past cal 0x87E8
    << 8 (0x3200, about 2.8 kPa) ends the test unjudged (0xC4F6C → 0xC5370: 0xFFFF32B4 bit
    0, 0xFFFF32B6 bit 3; 0xFFFF4827 bit 6 cleared at 0xBE940) [O, code]. When it holds,
    the ECM shuts the purge, keeps the tank sealed about 28 s (it rose 0.13 kPa, the
    model's fuel vapour), opens the vent and reports P0455, P0456 / P1456 and P0442 /
    P1442 (records 47, 186–189 → 0x000400) passed. With a purge path of 8 mm² the vacuum
    overshot to 2.86 kPa and every attempt ended unjudged; 4 mm² and 2.5 mm² both settle
    near 2.6 kPa and pass. Asking for the readiness over OBD every 0.5 s delayed the test
    by 27 s and stopped it 1.3 s in.
  - **The EVAP readiness is still incomplete (2026-12-17)** after that pass, at the end of
    the drive and at the next key-on [O, simulator]. Two of the monitor's tests (byte 4
    0x14) have not run: record 195 (P0456, a second very-small-leak test) and 248 (P0451,
    the pressure sensor's performance). Both are reported from 0xC9300–0xC9556: 195 from
    0xFFFF644D (bits 0x60 fail, 0x18 pass) while 0xFFFF48D9 bit 0 is clear; 248 from
    0xFFFF6463 (bit 6 fail, bit 5 pass) once 0xFFFF47BC bit 7 is set (enabled by cal 0x11BFD
    bit 7, set) [O, code]. After those drives the ECM stayed powered at least 40 minutes
    with the key off. With a 1 mm hole (0.8 mm²) it closed the vent about 7.5 minutes after
    key-off and held it closed to the end without a judgement; with no leak it never
    closed the vent. The model's fuel temperature is fixed, so a sealed tank does not cool
    after the drive; whether the key-off test waits for that is not known.
  - A leak in one drive is not judged in that drive: with 0.8 mm² the sealed tank lost
    1.5 kPa in its 28 s hold, with 10 mm² no vacuum formed; neither raised a pending code
    [O, simulator].
  - Before the model, with the sensor at a fixed reading, the ECM ran a shorter test with
    the vent closed and no purge (530 → 552 s) and reported P0455 (record 47): start
    pressure 0xFFFF2E1A and time 0xFFFF36AE, the drop 0xFFFF305E (0xC6226–0xC62D8,
    0xBE7F0 less a time allowance, cal 0x894C = 0) judged at 0xC6C14 against cal 0x90CC
    (0x0600 in 0xBE7F0's units, about 0.33 kPa), once 0xFFFF29B0 is in [cal 0x85A1, 0x85A2), 0xFFFF10B6 in
    [cal 0x85BF, 0x85C0) and 0xFFFF109A ≥ cal 0x85A7 [O, simulator]. How this stage relates
    to the drawn-down test above is not worked out.
  - With the key off at a standstill in Park the ECM was still powered 60 s later.
  - AN26 and AN27 are the knock sensors: P0327 / P0328 on AN26 (0 / 5 V), P0332 / P0333 on
    AN27 (records 149–152). AN1 at 0 V raises P0605 (record 110), another monitoring input.
  - Closing the bench saves the RAM while the engine runs (no key-off, no after-run); the
    next start reports P0603 and P0605, as after a power loss mid-drive [O, simulator].
- **Fuel level** comes from the meter's 0x280 (B2 top bits : B1, 10 bits) × 38.75
  (0x40244); below 0x0840 (raw 55) P0462. P0461 (0xBF0EC) tracks the level's minimum and
  maximum and reports a spread over 4107; after a RAM clear both start at 0, and the level
  is only computed about 2.5 s after start, so the first run after a battery disconnect
  reports it (pending); the next key cycle does not.
- **P0607** here is the CAN controller self-test (0xE1160, from 0xE1646): the flag registers
  (RXPR, RFPR, UMSR, IRR) written with ones must read back 0, configuration registers keep
  their values (with 0xFFFF48CF bit 0 → 0xFFFF48DE bit 2, 0xA05CC). It runs at start and
  again about 0.64 s in, after the firmware resets the controller (MCR bit 0, 0xE1602).
  The hardware's reset clears the transmit acknowledgements (IRR bit 8 reads them); a frame
  waiting for a mailbox the firmware has just emptied lands a frame time later, not at once.
  Without both, the second test failed on a warm start.
- **P0603** is the back-up supply check: at start (0x289E4) RAM is kept if its marker
  (0xFFFF665A = 0xAA55) and check pass; otherwise RAM is cleared and 0xFFFF6461 bit 5 set. A
  counter loaded from EEPROM word 7 (0x9BEDA) goes +3 on such a start, −1 otherwise (0 to
  13) and reports P0603 at 10 (reset to 0 when 0xFFFF4918 bit 1 is set). The after-run
  writes the counter back to EEPROM. A blank EEPROM's 0xFF starts it at 13: P0603 is
  confirmed for the first four key cycles and passes from the fifth (counter 9), leaving a
  stored code — what an ECM with an unprogrammed EEPROM would do.
- **Key-off and the after-run:** port L bit 4 is the key input; port L bit 6 holds the ECM's
  power relay (set at start, 0x29536). After key-off the ECM keeps running: it tests the
  throttle (above), the valve timing solenoids (fully on) and its EEPROM writes, then
  seals its back-up RAM (0x28980: checksum into 0xFFFF6658, 0xFFFF665C = 0x6997) and starts
  the watchdog test (P0605 record 95, above), which ends it about 5.5 s after key-off.
  Were it to survive, 0x2954C releases the relay and keeps feeding the watchdog until the
  key returns, then restarts (trapa #63).
- **Trouble codes in the simulator:** with those, P0605 clears and the sensor range checks run
  (coolant shorted: P0117 / P0118 in under 10 s; intake air P0112 / P0113; air flow P0102 /
  P0103), and the electronic throttle runs with no fault. Over key cycles (`key_off_ms`
  with saved EEPROM and RAM), with the 5AT and the other modules on the bus, the ECM's
  codes are: P0603 (blank EEPROM: confirmed for four key cycles, above), P1610 and, from
  the second key cycle, P1612 (immobilizer: not investigated, on purpose), and P0461 on
  the first run (a battery reconnect, above).
- **Idle speed control** (0xFFFF46BE, the idle throttle target; routines around 0x55AD6 –
  0x56480 and 0x75450):
  - the air for idle is 0xFFFF1B7C = 0xFFFF19E4 + 0xFFFF13D6 (warm-up: coolant and
    intake-air tables 0xF5AE / 0xF5CE, 0x49B3A) + 0xFFFF13D0 (over engine speed, table
    0xF66E), plus 0xFFFF606C (back-up RAM) = the feedback 0xFFFF3BDE + the learned value
    0xFFFF5B12 (back-up RAM, its complement kept at 0xFFFF50BA), clamped (0x56424);
  - the feedback (0x56020) integrates 0xFFFF291C − 0xFFFF29BC (gain 0x866E / 0x866F,
    limits 0x8253 / 0x8254 × 16) while 0xFFFF489B bit 3 is set. Learning (0x562AC,
    0x56374) moves 0xFFFF5B12 by the feedback, or by steps of 0x84F8 when it is past
    0x89D7, within 0x8255 / 0x8256 × 16: Nissan's idle air volume learning;
  - 0xFFFF489B bit 3 needs, among others (0x55B0C – 0x55EB0): the throttle's closed
    position learned (0xFFFF6454 bit 7, back-up RAM, set by 0xF0E52 once the throttle
    readings settle, which happens during the after-run, so from the second key cycle;
    cleared by 0xBD450 when the RAM is lost), no steering load (above), 0xFFFF268A bit 6
    (0x436F0: closed throttle at a stop, settled) and, in that, 0xFFFF24CA zero, an OR of
    status checks (0x51010 – 0x51168). One of those (0x51D72) is 0xFFFF47C6 bit 7, a copy
    of 0xFFFF47D4 bit 7, set by 0xDEC1A from the immobilizer state (0xFFFF5C2C, 0xFFFF4401)
    — not investigated, on purpose.
  - [Superseded in part, see the correction of 2026-12-16 below.] Holding 0xFFFF47D4 bit 7 at 0 (the immobilizer satisfied; `hold_ram`, see the Spark
    note) clears that gate: 0xFFFF47C6 bit 7 and 0xFFFF24CA then read the enabled state,
    and 0xFFFF268A bit 6 is set once the engine idles. The one gate still unmet is the
    learned closed position (0xFFFF6454 bit 7). So with the immobilizer held the engine
    runs and idles, but open loop: warm (88 °C) it holds ~1200 rpm with the plate at its
    6.2 % spring rest, the ECM not driving the throttle, because closed-loop idle never
    engages.
  - [Superseded, see the correction of 2026-12-16 below.] The closed-position learn (0xF0E52, a step in the after-run task chain 0xF1148) does
    not complete in the simulator even with the immobilizer held. It is gated first by
    0xFFFF48C3 bit 4 (a learn-enable, clear in the sim); forcing that bit set, the routine
    passes the first gate (0xF0E7E) but still bails at a later throttle-reading stability
    check (the diffs at 0xF0E82 / 0xF0E96 / 0xF0EAE and the compare at 0xF0ED4, reading a
    block indexed off 0xFFFF3E04 that is near zero with the engine off), so 0xFFFF6454 bit 7
    and 0xFFFF48F6 bit 3 stay clear and the learn never takes. Reproducing a real warm idle
    (~650 rpm) needs that learn to run, which looks like a throttle/sensor-model gap in the
    after-run (the plate at rest and its two position readings as the learn expects), not a
    single RAM bit — a larger piece of work. (The after-run itself ends with the ECU letting
    its external watchdog time out once the key is off — its normal self-powerdown, reported
    as power_off_by "watchdog", not a stall.)
  - [Superseded, see the correction of 2026-12-16 below.] Mapped further: the learn is a state machine in 0xFFFF48C3 (bit 2 "sampling", bit 4
    "ready to learn"). The sampler 0xF0C74 (gated by bit 2) accumulates throttle readings
    from 0xFFFF29F4 into averaging accumulators in the 0xFFFF3E04 block; 0x314DC turns bit 2
    into bit 4 once enough samples are in; then 0xF0E52 checks the averages stable and in
    range and sets 0xFFFF6454 bit 7. In the sim 0xFFFF48C3 never leaves 0x3 — the entry
    routine 0xF0A3E takes its 0xF0B0C branch (0xFFFF47B4 bit 6 clear) and bails on a chain of
    throttle / voltage precondition flags (0xFFFF47BC bit 7, 0xFFFF47D5 bit 5, 0xFFFF267B
    bit 5, counters at 0xFFFF4AA9), so sampling never starts. Those flags are set during
    normal operation by the ECM watching the throttle open and return to closed over a drive;
    a sim that only idles with a static throttle (pedal 0) never exercises them. Reproducing
    the learn needs the throttle driven through a cycle and the actuator's after-run
    behaviour — a drive-cycle model, substantial, not a flag poke; forcing the flags only
    moves the failure to the next check. The probe's crank= path now does a faithful key-off
    and after-run (SAMPLE, coolant= / intake=) for this.
  - [Superseded, see the correction of 2026-12-16 below.] Tested the drive-cycle idea (probe PEDALSEQ, a throttle schedule): blipping the pedal
    moves some precondition flags (0xFFFF47D5 bit 4, 0xFFFF267B bit 5) but not the learn-
    gating ones, and — the blocker — the electronic throttle plate never actually opens. With
    pedal held at 0.6 the ECM commands zero throttle-open drive (PWM open duty 0xFFFFF510 = 0)
    and the plate stays at its 6.2 % limp-home rest; the throttle-position sensors the ECM
    reads (AN6, AN19) do not move, so rpm rises only because the pedal adds fuel into the
    air-rich unloaded engine, not from airflow. No throttle DTC is set (not a detected-fault
    limp).
  - [Superseded, see the correction of 2026-12-16 below.] Checked whether throttle authority is gated on the immobilizer — it is NOT (link
    disproven). Both accelerator-pedal sensors read correctly (AN5 0xCD→0x287, AN17
    0x66→0x143 at pedal 0.6), so the pedal reaches the ECM and they agree. The throttle
    target routine 0xF05xx (writes 0xFFFF28A2 at 0xF05E6) and the servo PWM routine 0x430xx
    gate on throttle-control-state flags (0xFFFF47B4 bit 6, 0xFFFF47E0 bit 0, 0xFFFF4902
    bit 7, 0xFFFF48F6, the servo-active 0xFFFF491E bit 1), and none of the throttle-control
    code (servo 0x43000+, target 0xF0500+, self-test 0xD6600+) references any immobilizer
    address (0xFFFF47C6 / 47D4 / 5C2C / 4401). The one immobilizer gate we do know, 0xFFFF47D4
    bit 7, is held in its satisfied state yet the throttle open duty stays 0 — so it is not
    gated on it. The throttle stays closed because its own control state machine is not
    enabled in the sim (0xFFFF28A2 target 0 under pedal, servo-active never set), a separate,
    NATS-free modelling gap: reaching closed-loop warm idle does not require crossing the
    immobilizer, it requires modelling the throttle-control enable / self-test state.
  - [Superseded, see the correction of 2026-12-16 below.] Traced the throttle-control enable. The pedal-driven target is written at 0xF05E6 only on
    the 0xF0594 path, taken when 0xFFFF4902 bit 7 is set; otherwise the target is the default
    closed value (~0), so the throttle ignores the pedal. 0xFFFF4902 is mirrored from
    0xFFFF4903 (0x2142C), set at 0xD5B58 by the enable decision 0xD5AF8, which first needs
    0xFFFF47E7 bit 2 OR 0xFFFF47E2 bit 2 (throttle-system-ready) — both only ever get bit 1,
    never bit 2, in the sim. Those come from a wide throttle-validation routine (0x90BC0 and
    siblings 0x224CC / 0xD60F2 / 0x6C3CA) gated on many throttle-state values (0xFFFF48BF
    bit 6, 0xFFFF4B36 byte 0, 0xFFFF491B bit 5, a 0xFFFF5914 block, …), several unset or zero
    on a fresh unit. None of this references an immobilizer address. Forcing 0xFFFF4902 bit 7
    (hold_ram) does open the throttle — plate to ~0.58, rpm ~3200 — proving that bit is the
    authority gate and the block is NATS-free; but the opening then collapses because the
    0xF0594 target path is itself an adaptive/learned map (reads the 0xFFFF3E8C block) that
    returns max while uninitialised ([0xFFFF3E8E]==0) and then 0. So the pedal→throttle
    mapping wants learned data too. Net: throttle authority and a real idle sit behind the
    ECM's adaptive throttle/idle learning built up over drive cycles — a large interlocked
    model (throttle validation + learned throttle maps + closed-position learn + idle learn),
    not a few RAM holds; each forced gate peels one layer and exposes the next's learned data.
  - **Correction (2026-12-16): the throttle does open; the bullets above marked superseded
    saw a fault the emulator made.** Holding 0xFFFF47D4 bit 7 (`pin_byte`) also held it
    against the ECM's RAM self-test (0x9B5B0: interrupts masked, one word at a time, a
    pattern, its complement read back, the word restored; a given word about every 10 s
    here). The word 0xFFFF47D4–7 failed it: P0605 (records 94 and 99, through 0x88960 →
    0x985FC), and that fault stops the electronic throttle: 0x986BA(0x4000) sets 0xFFFF4922
    bit 7, 0xF06F4 sets 0xFFFF4921 bit 0, and 0xF09A2 clears 0xFFFF47E0 bit 0, about 1.2 s
    after start; the drive stops and the plate rests at 6.2 % [O]. With the test's stores
    passing the hold (the software's `ram_test` in the definition), it holds:
    - **Correction (2026-12-17): the RAM self-test has three variants**, each with its own
      stores: 0x9B37A (0xAAAAAAAA, its complement, the word restored: 0x9B3F2, 0x9B3FA,
      0x9B43C), 0x9B5B0 (0x9B5BE, 0x9B5C6, 0x9B5FA, the one listed until now) and 0x9B7FC
      (complement and restore: 0x9B814, 0x9B84A); all three report P0605 records 94 / 99.
      With only the second in `ram_test`, the first reached 0xFFFF47D4 after about 9
      minutes of driving: P0605 and the throttle stopped, which is the bench's "won't rev
      above 1200 rpm" seen earlier. With all eight stores listed, 15 minutes of driving
      raise no P0605 [O, simulator].
    - the pedal drives the plate: 25 % pedal → 23 % plate in the bench (6000 rpm unloaded);
      0.6 → about 12 % with the engine held at 650 rpm. 0xFFFF28A2 follows the pedal, and
      0xFFFF4902 bit 7 stays clear throughout, so it is not the throttle's authority gate.
      0xFFFF46BE is the position controller's target for idle and pedal alike [O];
    - the closed-position learn completes in the first after-run (0xFFFF6454 bit 7 set) [O];
    - still open: warm idle is about 1040 rpm at a 2.8 % plate on the first key cycle, and
      about 1400–1900 rpm at about 6 % from the second (the closed position learned), the
      ECM asking for more idle air; a real one idles near 650. Closed-loop idle (0xFFFF489B
      bit 3) does not engage: its last gate (0x55DDA – 0x55E5E) wants engine speed,
      0xFFFF29C6 and the idle air 0xFFFF1B7C each steady (changes within calibration
      thresholds) for a count (0xFFFF49D0, from 0x84AF), and fails mostly on the idle air,
      whose warm-up term 0xFFFF13D6 = min(coolant table + 0xF5CE over 0xFFFF1217, a ramp
      0xFFFF13D4 = 0xFFFF1296 × 0x927E >> 11; 0x49B3A) climbs for about 16 s with coolant and
      intake air held. 0xFFFF1217 rises from 0x38 to 0x4C meanwhile (copied in a block at
      0x2215C); what it is has not been found [O for the values, I for the reading].
  - **Warm idle (2026-12-16): the model's losses, and the transmission on the bus.** The
    climb above was the ECM chasing an engine that made too much torque for its air: the
    model had friction of 20 + 0.012·rpm N·m (about 28 at 650) and no pumping loss, while a
    5.6 L engine loses about 80 N·m at idle (friction about 48, pumping against a 30–35 kPa
    manifold about 30) and the ECM's idle air is sized for that. With pumping (manifold
    depression × swept volume / 4π) [D], friction from the Barnes-Moss correlation
    (39 + 0.0146·rpm) [I], a 5 L intake manifold that fills through the plate [I] and the
    injector flow fitted to λ ≈ 1 at idle and cruise (4.8 g/s, was 4.0: λ 1.2 at idle, a
    pedal press from idle misfired lean and stalled) [I, fitted], warm idle (88 °C, closed
    position learned, 45 s) is [O]:
    - 628 rpm in Neutral and 653 rpm in Drive (converter load about 25 N·m) with the mock
      transmission (re5r05a + nissan-legacy-tcu) and `nissan-legacy-body` on the bus — a
      VK56DE's 650;
    - about 795 rpm with the ECM alone: no transmission on the bus (U0101) raises its idle.
    0xFFFF13D6 is then steady (it follows engine speed through 0xFFFF1296, not time), and a
    40 % pedal press from idle revs cleanly (λ peaks at 1.27). Closed-loop idle
    (0xFFFF489B bit 3) still does not engage, and the air/fuel feedback reads a substitute
    (the sensors' reference inputs AN11 / AN23 are not driven): the short-term trims sit at
    +12 to +25 %. [Corrected 2026-12-16: it reads the sensors, not a substitute — the trims
    came from both banks' sensors seeing every cylinder; see "Air/fuel feedback" below.] A cold start (20 °C) still floods the model engine, as before.
  - **The TCU's 0x174 torque bytes (2026-12-16).** With the mock TCU sending zeros in 0x174
    B0–B2 (the codec's default) the ECM held its throttle at idle whatever the pedal: at
    1500 rpm and 30 % pedal the throttle demand 0xFFFF28A2 read 0x4F with the TCU on the bus
    against 0x10A without it, and the vehicle crept in Drive on a 3.6 % plate. Zeros read as
    two −400 N·m torque values (0x174 carries two 12-bit torque-format values), so the ECM
    took them as a torque limit. With the logged constant FF E7 1C as the message's `data`
    the demand reads 0x1EA, the pedal opens the plate (30 % pedal: about 30 %) and the VK56DE swap
    in the virtual car pulls away and shifts to 3rd with the converter locked [O, simulator].
    Which value is a limit is not decoded [I]. Warm idle measured again with these bytes
    (45 s, re5r05a + nissan-legacy-body): 641 rpm in Neutral, 653 rpm in Drive (converter
    load about 20 N·m) [O] — the figures above were taken with the zeros.
  - **Vehicle speed (2026-12-16).** The ECM's only road speed is 0x280 (the combination
    meter's message) B4:B5, 0.01 km/h: it divides it by 10 into 0xFFFF1196 (0.1 km/h,
    0xE35C4, only while cal 0x834D bit 3 is set, 0x8351 = 1 and 0x8976 = 0) and reports it
    as PID 0x0D (raw 1000 → 10 km/h, 10000 → 100) [O, simulator]. The TCU's output speed
    (0x176) does not move PID 0x0D, nor does 0x284. The message set's note said B3–B5
    unused; find_can_messages did not follow the conditional read (corrected in the note).
    The bus's replayed meter now sends the simulated vehicle's speed there.
  - **Closed-loop idle (2026-12-16).** 0xFFFF489B bit 3 sets once a countdown 0xFFFF49D0
    (from cal 0x84AF, 25; one count per 100 ms) reaches 0, and it is reloaded whenever one of
    the gate's checks (0x55DDA – 0x55E5E) sees a value move from its previous sample by more
    than: 0xFFFF1044 against 0xFFFF1B50, 0x80 (cal 0x936E); engine speed 0xFFFF121A, 40
    (cal 0x89D1); 0xFFFF29C6 against 0xFFFF3AFA, 2 (cal 0x89D4); idle air 0xFFFF1B7C against
    0xFFFF1B7E, 7 (cal 0x89CB) [O]. 0xFFFF29C6 is a snapshot (block copy 0x220F0) of
    0xFFFF2AD6, the ECM's air estimate from the throttle position: it follows the plate,
    not the air flow meter [O]. It failed on the simulator's throttle model, not on the
    ECM: the first-order plate moved within each of the ECM's 4 ms control periods, its
    position loop ran into a limit cycle (drive −0.3 / +0.04 alternately, the plate ±0.0015
    every 6–8 ms) and 0xFFFF2AD6 moved by 3–4. With the plate given inertia (second order,
    natural frequency 1/25 ms, damping 0.7) [I] the drive holds a steady −0.02 against the
    default spring and closed-loop idle engages about 10 s after a warm start and holds
    [O, simulator]. The same change spreads each burn's work over 180° of crank (it was added
    at once: +60 rpm a firing at idle, a sawtooth the ECM's samples aliased into ±30 rpm
    hunting) [I]. (A 15 ms response time on the air flow meter, tried first, did not help —
    0xFFFF2AD6 follows the plate — and made tip-ins leaner, λ 1.8 at 15 % pedal under 25 N·m,
    stalling; it was dropped.) Natural frequency 1/16 ms brings the limit cycle back. This
    supersedes "does not engage" in the entries above.
  - **Cold start (2026-12-16).** The ECM injected nothing while cranking cold (the entry
    "Fuel at start" below: "with a cold engine (20 °C) it fires none"). The chain [O]:
    - the injection routine 0x2E302 (r4 cylinder mask, r5 pulse widths; it writes DCNT8
      and starts the ATU8 one-shots at 0x2E460 / 0x2E468) runs only while 0xFFFF47BB
      bit 7 is set (injection enabled), and its first call, all eight at once (the priming
      shot, 0x2C3F2), needs 0xFFFF26F9 bit 7 (0x2C3E6);
    - 0xFFFF26F9 is a copy of 0xFFFF2700, whose bit 7 is set (0x59DE4) when a count
      0xFFFF5ADA (+1 about every 12 ms while bit 2 is set) reaches a threshold over coolant
      (table 0xD870 → 0xFFFF15B0: 0 at 88 °C, 20 at 20 °C) — while 0xFFFF47BB bit 6 is still
      set;
    - 0xFFFF47BB is a snapshot of 0xFFFF47BC, whose bit 6 is the start phase: cranking
      (bit 4 of 0xFFFF26E9) and not ended (bit 5). It ends (0x3B540) when 0xFFFF11E1 is
      above cal 0x8AE1 (169) and a 10-count timer 0xFFFF27FB has run out (about 110 ms);
    - 0xFFFF11E1 is the battery voltage taken at the start of cranking (0x3C0D6, 80 mV
      steps: 169 = 13.5 V). Above 13.5 V the alternator is charging, so the engine runs.
    The simulator held the supply at the charging voltage (14 V) while cranking, so the start
    phase ended about 115 ms in: warm (threshold 0) the priming shot had fired, cold the count
    had not got there, and nothing was ever injected. A real battery under a V8's starter
    sits near 10 V. With the starter's draw (200 A) through the battery's resistance
    (12 mΩ) [I] the supply reads about 10 V while cranking and the ECM fuels a cold start.
    Its cranking fuel is then λ ≈ 0.2 at 20 °C, 0.13 at 0 °C and 0.08 at −20 °C, and its
    after-start enrichment λ 0.3 → 0.7 over about 5 s, which flooded a model burning every
    milligram. The engine definition now has the share of the fuel that vaporizes
    (`fuel_vapor`, cranking and running, by coolant) and an X–τ port wall film
    (`fuel_film`), fitted so the ECM's fuel burns near λ 0.9 cranking and 1.0 running
    [I, fitted]. From the closed position learned (state kc), cranking at 221 rpm [O,
    simulator]:
    - 88 °C: runs within 1 s, warm idle 800 rpm;
    - 20 °C: runs in about 3 s, fast idle 1650 rpm at 5 s falling to 1220 at 30 s;
    - 0 °C: about 4 s (a dip to 155 rpm at 2 s), 1780 → 1330 rpm;
    - −20 °C: about 4 s, about 1640 rpm, the ECM still open loop at λ 0.78 at 30 s;
    - −30 °C: about 1 s, about 1640 rpm.
    The ports' wall temperature follows the coolant's with a 20 s lag while the engine
    turns [I] (a stopped engine's sits at the coolant's), so moving the coolant from cold to
    hot on a running engine does not flash its film off and flood it.
  - **Tip-in (2026-12-16).** A pedal press in gear (25 N·m on the crank, 15 % pedal) ran
    λ 1.7 for a few firings and could stall at 15 %. What the ECM does [O, simulator]:
    - each bank's pulse 0xFFFF1AE0 (written at 0x50E26) is the fuel quantity times a gain
      (0xFFFF1A64) plus the injector opening time 0xFFFF264C, in 10 µs;
    - 0xFFFF264C = cal 0x8C15 (47) + (175 − battery 0xFFFF1159, 80 mV steps) × cal 0x84E8
      (92) / 128 (0x59E20): 0.47 ms at 14 V, 0.09 ms more a volt below (0.81 ms cranking
      at 10 V); the "0.47 ms pulse whatever the battery voltage" of the superseded entry
      below is this opening time with no fuel;
    - each cylinder's pulse 0xFFFF25D8 (0x50F2C) is its bank's plus a transient term
      0xFFFF1438 (about +10 % for ~100 ms on a tip-in) less 0xFFFF1536 (what the extra
      injections gave); snapshotted to 0xFFFF2532 (block copy from 0xFFFF25BE to
      0xFFFF2518), and 0xFFFF23F8 = the larger of it and a minimum 0xFFFF258E;
    - on a tip-in 0x53AA8 calls the injection routine 0x2E302 with single cylinders and
      the pulses in 0xFFFF165E — extra injections between the timed ones. 0x2E302 adds a new
      pulse to what is left of a running one (reads DCNT8, adds, writes it back, less the
      opening time 0xFFFF264C counted once): the simulated ATU8 now reloads a running
      one-shot's count on a write, as the hardware's down-counter does [I, from the
      firmware's use].
    The ECM's pulse followed the air flow meter through its own filtering and rose about
    70 % in 200 ms where the model's cylinder air doubled. Three changes to the model:
    - the injector's opening time follows the supply as the ECM's compensation says (it was
      a fixed 0.6 ms: the extra injections, 0.6–0.7 ms long, gave almost nothing), with the
      flow refitted to 4.6 g/s (warm idle λ 1.03; the settled point after the press λ 0.95,
      was 0.90) [O for the times, I that the injectors match];
    - a cylinder's air is what the manifold gave it when its intake valve closed (130°
      before compression TDC [I]), not at its spark;
    - the manifold is 8 L (a plenum about the displacement and eight runners [I]), was 5 L.
    The burnt fuel still trails the ECM's pulse by about 1.2 turns at idle: the ECM injects
    before the intake stroke, as a sequential port injection does. Result, in gear from warm
    idle (25 N·m): 15 %, 30 % and 50 % pedal peak at λ 1.4 with no misfire and pull away;
    at a held 780 rpm a 15 % press peaks at λ 1.37 (1.72 before). Full pedal misfires only at
    the 6000 rpm limit (its fuel cut). Warm idle closed loop still engages (about 15 s).
    Cold starts from −30 to 88 °C all run (20 °C and 0 °C by about 2.5 s).
  - **Tip-out against the converter (2026-12-17).** In D against the brake, full pedal
    (2562 rpm) then released, the engine fell to 0 in 0.5 s [O, simulator: the technician
    checks' stall test]. The ECM injected nothing wrong for itself: through the fall it
    holds its full-load enrichment, about λ 0.65–0.75 of the cylinders' air, for a few
    hundred ms (its pulse follows the model's air: 0xFFFF1A64 fell 4.5× as the air fell
    4.3×; the model's air flow meter reads below the cylinders' air as the manifold
    empties, as a real one does). Its transient term 0xFFFF1438 takes 0.4–0.8 ms off
    (4–12 % of the pulse) for about 0.4 s: the port film it is made for, some 3–4 mg a
    firing. The model's warm film (X 0.15, τ 0.3 s, fitted only for cold starts) held about
    66 mg a cylinder at full load and gave about 13 mg a firing back into a closed-throttle
    charge of 170 mg: λ 0.4, past the model's rich burn limit (λ 0.6), every cylinder
    misfiring while the converter dragged the engine down. The warm film is now X 0.04,
    τ 0.4 s (`engines/vk56de`) [I]: the ECM's correction read as a film. The speed now
    falls to about 400 rpm (a few firings at λ 0.55–0.6 still misfire against the model's
    rich limit, λ 0.6 [I]) and settles at about 660 rpm in D; warm idle in P 662 rpm λ 1.00.
    A rich limit of λ 0.5 (gasoline's, warm) left every firing burning and the speed above
    575 rpm, but the P59's pedal step from idle in D then fell to 343 rpm (426 with 0.6):
    the limit is left at 0.6 until the model's burn near it (a gradual loss rather than a
    step) is worked out. The technician checks pass start, idle, free rev and stall; the
    pull measures 140 km/h in 30 s (fresh unit: P0603 pending, its kept memory empty).
  - **Air/fuel feedback (2026-12-16).** The ECM runs closed loop on its air/fuel sensors
    (OBD fuel system status 2) [O, simulator]:
    - the sensors pair as AN8 (signal) + AN11 (reference), bank 1, and AN20 + AN23, bank 2:
      routine 0x5DCFC reads AN8 into 0xFFFF1008 and AN11 into 0xFFFF1E10, 0x5DC1A AN20 into
      0xFFFF1006 and AN23 into 0xFFFF1E0E, each with a single conversion (0x312D0);
    - the reference is clamped to cal 0x8E64–0x8E62 (440–460 counts, 2.15–2.25 V) and
      averaged over 10 samples (0xFFFF40FC for bank 2); the sensor reads signal − reference
      + cal 0x8EA2 / 2 (440 counts) into 0xFFFF29FA (bank 2): the reference is the sensor's
      floating ground. Undriven (2.5 V) it was clamped to 460 and the ECM read the sensors
      all along — the "substitute" of the entries above was wrong;
    - the closed-loop factor per bank is 0xFFFF156A / 0xFFFF156C (0x2000 = 1.0; written at
      0x63036), multiplying each bank's pulse 0xFFFF1AE0 / 0xFFFF1AE2.
    What did not work was the model: both banks' sensors read the last burn of any cylinder,
    so only the mean of the two trims was controlled and they drifted apart (bank 1 −4 %,
    bank 2 +13 % after three minutes; the two bank pulses 8 % apart). Each sensor now reads
    the mean of its own cylinders' last burns. Bank 1 is the odd cylinders: so assigned the
    two pulses hold together and λ stays 1.00 for 2.5 minutes; crossed, each bank's trim
    chases the other bank's sensor and the pair runs away (λ 0.83–1.44) [O, simulator;
    Nissan numbers the VK's odd cylinders bank 1, W]. The board holds AN11 / AN23 at 2.2 V,
    the middle of the ECM's window [I], and the λ curves are moved down 10 counts to match
    [D]. With the injectors 13 % weak or 13 % strong (flow 4.0 / 5.2 g/s for 4.6) warm idle
    returns to λ 1.00 within about 10 s, the factor at +11 % for the weak ones. The ECM's
    long-term trims (OBD 0x07 / 0x09) stayed at 0 in 3 minutes of idle and 2.5 minutes with
    the weak injectors: what its learning needs is not known yet. [Answered in "Long-term
    fuel trim" below, which also corrects the 0xFFFF156A / 0xFFFF156C item.]
  - **Long-term fuel trim (2026-12-16).** The ECM learns its long-term trims only after it
    has run off idle for about a minute in this drive; the simulator had only idled
    [O, simulator]. The chain [O]:
    - the long-term trim per bank, 0xFFFF24F4 (OBD 0x07, bank 1) and 0xFFFF24F2 (0x09,
      bank 2), 0x6400 = 100 %, is written by 0x5AAE8 (r4 = 0 for 0xFFFF24F2) at 0x5AB76 as
      the learned value 0xFFFF24F6[i] + 0xFFFF5CE8[i] − 0x6400, limited by cal 0x884A
      (110 / 90 %), and forced to 0x6400 while 0x27512(0x10E) is set, 0xFFFF4804 bit 3, or
      0xFFFF4880 bit 0 with 0xFFFF26BA bit 6. Te adds it to the short-term trim
      (0xFFFF24C6 / 0xFFFF24C4, OBD 0x06 / 0x08) [O]. OBD reads them through 0x21E04;
    - 0xFFFF24F6[i] is a cell of an 8 × 8 learned map per bank (0xFFFF5250 / 0xFFFF52D0),
      picked by 0x5A950 from load 0xFFFF1044 on cal 0xDC70 (hysteresis cal 0x87FD) and
      0xFFFF1211 on cal 0xDDA2, used while it lies within cal 0x8A52;
    - 0x5ACB2 (bank i) steps the cell by 1 toward the averaged short-term factor
      0xFFFF13E8[i] (limits cal 0x8A51–0x8A53) and writes the map (0x5AFD2), only while the
      bank's bit (i + 1) is set in both 0xFFFF1523 and 0xFFFF1525. The task 0x5AC20 calls
      it; 0x5B55C sets the bits;
    - 0xFFFF1523's bit is 0xFFFF87F0[i] (0x5C0D4): the task's tick (0xFFFF8830 = 0xFFFF26CB
      bit 0), two samples counted (0xFFFF87FA = 0xFFFF87F8 + last cycle's count, kept in
      0xFFFF91EC by 0x5CF4C) and the bank's enable 0xFFFF87A8 / 0xFFFF87AC (0x5BFCA);
    - the enable needs 0xFFFF8798 (0x5BB76; the sensor readings within cal 0x8EC0 /
      0x8D9E) and then 0xFFFF2701 bit 6 (with more conditions, 0x5BDF4 / 0x5BF5E) or either
      of 0xFFFF2700 bit 6 and 0xFFFF26FF bit 7 (0x5BFB8). 0x5B55C copies these bits into
      0xFFFF8838…0xFFFF883F (0x5B5F6–0x5B640, with 0xFFFF491A bit 3, 0xFFFF269B bit 6 and
      0xFFFF267B bit 3);
    - 0xFFFF26FF bit 7 (0x737D2) is 0xFFFF8D1C (0x7113C): a counter 0xFFFF8968 / 10 ≥ cal
      0x8F9A (600). The counter runs (one count per call, about 95 a second) while
      0xFFFF8976 is set and the engine is off idle (0xFFFF8D62 = 0xFFFF2679 bit 3 clear;
      0xFFFF2679 is the previous 0xFFFF267B, whose bit 3 is 0xFFFF47B9 bit 2, set from
      0xFFFF26E6 bits 6–7: engine speed within a margin of the idle target, 0x749A0). It
      stops at 6000, and the flag holds until the next boot clears the RAM;
    - 0xFFFF2700 bit 6 (0x730CA) is 0xFFFF8D40 (0x71B0E): a long-term trim outside cal
      0x857B–0x857A (80–125 %) or one of two counters past cal 0x83BC, so a long-term
      trim outside that range enables learning without the minute [D];
    - 0xFFFF2701 bit 6 (0x737C2) is 0xFFFF8C1C: an accumulator 0xFFFF4FC0 (once a second,
      0x73214) whose >> 15 reaches cal 0x903A (770). It adds a product of 0xFFFF3606
      (copied from 0xFFFF3608, 0x72F48) only off idle, without the inhibit 0xFFFF8D20 (0x71B64:
      thirteen conditions, among them 60 s after a warm start, 0xFFFF8D2C, cal 0x8569 /
      0x8568) and with 0xFFFF8D1C clear. Its source 0xFFFF8B16 = min(0xFFFF8B14,
      0xFFFF3710) (0x71902), and no write to 0xFFFF8B14 is known (neither the static
      trace, a search for stores through any nearby base, nor a run off idle found one): in
      the simulator 0xFFFF4FC0 stays 0 and this route never opens. Whether it does on the
      real ECM is not known.
    Seen in the simulator (warm start, injectors 13 % weak, flow 4.0 g/s for 4.6): at idle
    the short-term trim holds +23 % for 400 s and the long-term trims stay at 0. With the
    pedal at 4 % from 15 s (1130 rpm, with or without 20 N·m), the counter runs from 62 s
    (the warm-start minute), 0xFFFF26FF bit 7 sets at 125 s, and both banks' long-term
    trims climb from there (+15.9 % at 300 s) while the short-term trim falls to +6 %.
    Back at idle from 160 s they keep learning (+11.1 % → +14.1 % at 300 s) [O,
    simulator]. The 0x7xxxx routines around 0xFFFF8Bxx–0xFFFF8Dxx look like the fuel-system
    and air/fuel sensor monitors [I].
    Correction to "Air/fuel feedback" above: 0xFFFF156A / 0xFFFF156C (written at 0x63036 /
    0x6304A by 0x62E74) are each bank's fuel flow (floating point), not a closed-loop
    factor. The trims the injector pulse uses are 0xFFFF24C4 / 0xFFFF24C6 (short) and
    0xFFFF24F2 / 0xFFFF24F4 (long) [O].
- **AN3 position 3 battery current** (raw at 0xFFFF100A, copied to 0xFFFF10AC and
  0xFFFF10FE; with cal 0x88A1 bit 1 set the position is read as a temperature instead):
  0.245 A per count − 125 A, 2.5 V at 0 A (0xD8BAA: × 0x8335 × 5 / 16 − 0x8333 × 256).
  Its checks (0xD8A08), while 0xFFFF4827 bit 0 and the battery reads above 8 V
  (0xFFFF1159, 80 mV steps):
  - P1551 / P1552 (records 229 / 228): at or below 0x862F × 4 / at or above 0x862E × 4;
  - P1553 (227): charging above a limit over the battery temperature (table 0xD6D4 over
    0xFFFF1216, about 78 A at 24 °C);
  - P1554 (226): at or below 460 counts (discharging more than about 12 A) with the battery
    at 14 V or more (0xFFFF1159 ≥ 175);
  - P1550 (230): stuck. 0xFFFF2DE2 follows the reading only when it moves more than
    0x8332 (4 counts, about 1 A); between 86 and 900 counts, 10 ticks (0xFFFF497F) without
    such a move report it (outside, 900 ticks, 0xFFFF4B78). Unmodelled it read a steady
    2.5 V and was reported after about 12 s. The engine model gives 8 A charging while
    the engine turns (6 A discharge stopped) and a ripple of 2.5 A from loads switching,
    at the firing rate and 1.7 Hz [I]; with the ripple off P1550 comes back.
- **ATU counters on one clock** (channels 1–5, started together by TSTR1) stay equal on
  the chip; the firmware relies on it (the valve timing above). The simulator lost the part
  of a count already run each time a timer was rebased (a compare or status write), so
  ATU4 fell behind ATU1 by about 0.1 % and the measured valve timing drifted until P0011
  was reported (after about 20 s). Fixed (`Timer16::rebase`). In held runs the fuel is cut (no
  combustion), as before.
- **Saved state:** `simulate_image` keeps the ECM's EEPROM and RAM in a state folder
  between runs (by default `.patina/ecus/<image file name>`), so consecutive runs are
  consecutive key cycles without naming files: from a blank unit the codes go as above
  (P0603 and P0461 on the first, P1612 from the second), and `fresh: "battery"` brings
  P0461 back with the EEPROM kept. Starting from a vehicle's own EEPROM dump
  (`eeprom_path`) continues from what that ECM has learned.
- **Intake valve timing position** (P1140 / P1145): the bank 1 / bank 2 sensors are ATU4
  captures TI4D / TI4C (vectors 131 / 130, handlers 0xE0834 / 0xE08CA). Each counts its
  edges (0xFFFF4651 / 4652) only in alternate cylinder windows (0xFFFF123A); the check
  (0xE0B78) wants exactly one a window — none counts towards the code (0xFFFF4664 against
  0x8D0E), more takes another path. One tooth every 90° of cam gives one a window on both
  banks (`defs/engines/vk56de.toml` `[sim]`) [I for the real wheel].
- **P0101** (records 261 and 262) is the air flow plausibility check, a block of byte
  flags and floating-point code (0xB5180–0xB5800):
  - 0xFFFF2C4A is measured over expected air, 256 = equal (0xB4E40, floating point: the
    expected air from a table over engine speed 0xFFFF121A — rpm / 3.125 — and load
    0xFFFF1146, with corrections; the measured from the base fuel value 0xFFFF1046 via
    0xFFFF1070). 0xFFFF2B2C is it filtered (0xB571C, cal 0x91EA);
  - while the check is enabled (0xFFFFA2A2) it is compared with windows over 0xFFFF121A
    (tables 0xFC96 high / 0xFCB6 low: 357 / 154 at idle, 307 / 205 above, i.e. 0.6–1.4 and
    0.8–1.2) and with 0x91E2 / 0x91E4; each comparison is debounced (0x27862, 5 s, cal
    0x94A8) into a latch (0xFFFFA2A3–A6 → 0xFFFFA296–A299, 0xB5534) that only 0xFFFF4918
    bit 1 clears. 0xFFFFA296 / 0xFFFFA298 are 0xFFFF47EE bits 3 / 2; with either set and no
    pass flag (0xFFFF2C4E bits 0 / 1, from 0xFFFFA294 / 5, which nothing sets in a run)
    0x8DBCA reports record 261 (0xB5226 also reports 262);
  - the engine model's throttle flow is now fitted to that expectation: capacity
    0.005 + p (0.45 + 2 p) of the engine's demand at 6000 rpm (p the opening), choked up
    to a manifold pressure ratio of 0.528 and falling off above it. From 650 to 4000 rpm
    and 5 to 35 % open the ratio stays within 0.8–1.1, and no P0101 is reported.
- **Air flow at idle:** with the ECM holding the plate about 5.5 % open at 650 rpm the
  engine reads 9.8 g/s and 42 % load (OBD 0x10 / 0x04) — what the ECM expects at that
  opening, though more than a warm VK56DE is usually logged at (4–6 g/s): presumably a
  real one idles with less opening once its idle air volume is learned (not done on a blank
  EEPROM) [I].
- **Fuel at start** [superseded: see the cold start entry of 2026-12-16 in §2a's warm idle notes — the cut was the start phase ending on a 14 V battery; the 0.47 ms is the injector opening time, tip-in entry of 2026-12-16]: with the inputs above the ECM's fuel quantity (0xFFFF25A6) is 0 and each
  injector gets a 0.47 ms pulse whatever the battery voltage; with a cold engine (20 °C) it
  fires none. A status word the firmware initialises to 0xFFFF and steps through a counted
  check (0xFFFF5C2C) keeps a cut flag set — it behaves like the immobilizer (NATS) check. Not
  investigated further, on purpose; the simulator runs it as the hardware does. (An earlier
  1.72 ms pulse, 0xFFFF25A6 = 172, appeared only with unrealistic inputs: the battery input
  reading 0 V and every multiplexer position at the coolant voltage.)

- **OBD-II mode 01 PIDs and the RAM they answer from** (2026-12-17) [O: `map_obd_pids`, the
  image's own code answering on its rig, key on, engine stopped; scales fitted from the
  standard PID formulas, value = raw × scale + offset]: 04 load 0xFFFF46F6 (byte, the PID's
  own 100/255 %); 05 coolant 0xFFFF4724 (byte, x − 40 °C); 06 / 07 / 08 / 09 short / long trim
  bank 1 / 2 0xFFFF24C6 / 0xFFFF24F4 / 0xFFFF24C4 / 0xFFFF24F2 (words, 0.003896 % a count −
  100.33, about 25670 = 0 %); 0C engine speed 0xFFFF1254 (word, 12.5 rpm a count); 0D vehicle
  speed 0xFFFF11E8 (byte, 2 km/h); 0E advance 0xFFFF1242 (byte, about 58.5 − 0.97x °, within
  1.2°); 0F intake air 0xFFFF2ABE (byte, x − 40 °C); 10 air flow 0xFFFF1082 (word, 161 a g/s);
  11 throttle 0xFFFF2AD4, 47 throttle B 0xFFFF2AD8, 49 / 4A pedal D / E 0xFFFF2A1E /
  0xFFFF2A22 (words, 0.1225 % a count, 816 = 100 %); 4C commanded throttle 0xFFFF46B8 (word,
  0.0306 %); 45 relative throttle 0xFFFF10C0 (byte, 100/255 %); 15 / 19 rear oxygen sensors
  0xFFFF11E5 / 0xFFFF11E4 (bytes, 10 mV); 24 / 28 air/fuel ratio bank 1 / 2 0xFFFF46CC /
  0xFFFF46CA (words, 0.000136 λ a count: 7353 = λ 1), with 0xFFFF1008 / 0xFFFF1006 also moving
  them; 44 commanded λ 0xFFFF4716 (word, same scale); 1F run time 0xFFFF46FA (word, s); 2E
  purge 0xFFFF2548 (byte, 0.5 %); 30 warm-ups 0xFFFF5EC2; 33 barometric 0xFFFF5E5E (word, 512
  a kPa, − 1 kPa); 3C / 3D catalyst temperature both 0xFFFF4718 (byte, 4 °C); 42 module
  voltage 0xFFFF11E1 (byte, 80 mV); 4D time with MIL 0xFFFF5E52 (word, min). Not mapped (no
  RAM variable moved them): 21, 31 and 4E (distance / time counters), 32 evaporative
  pressure; 2F fuel level only as a flag. The units are the PIDs'; the controller's own use
  of each variable is not checked here.

### 2c. VK56DE ECM (9GC4B) reflash path, from its firmware [O unless marked]

Decoded with Patina's own tools (disassembly, `run_routine`, the emulator) and run end to end
on the emulated ECM on 2026-12-17: Patina's flash engine read the stock image (1 MB, same as
the file), wrote the D-N5 image through the ECM's own boot loader, read it back (equal but
for the loader's record spans) and the ECM, reset, drove the 8HP build in 8th. Nothing has
been written to a real ECM. AllDogs' `8hp-d40-ecm-flash` describes the protocol on the
9CJ3A [W]; every step below was found again in the 9GC4B.

- **Reading** (application, engine running or not): `10 C0`, `10 FB`, then `23 a3 a2 a1 a0
  00 n` answers `63` + n bytes (n ≤ 0x3F).
- **Hand-off** (engine stopped): `10 85` → `50 85`; `27 81` → the application sets
  0xFFFFB89F bit 5 (0xE9D60), stops CAN, sets VBR 0 and runs `trapa #62` (0xEAAEC) into the
  boot entry 0x2514. With the engine running `27 81` answers `7F 27 22`.
- **Loader start**: mode byte 0xFFFFDCAA = the request's second byte (0x81); 0x3C5A, 0x395E,
  0x2966, then 0x4198 takes the request still in mailbox 29, and the main loop runs at 0x3A0.
  It copies itself from 0x48DC to RAM at 0xFFFF0800.
- **Loader CAN**: HCAN1 (0xFFFFD800): mailbox 29 receives 0x7E0, 28 sends 0x7E8, 27 0x7DF,
  30 0x7D0. Receive interrupt vector 230 (0x41C0); ISO-TP at 0x2D1C (DLC 8 only); a single
  frame goes to 0x3BB4, which queues the request on a software timer (state 0xFFFF8220,
  countdown 0xFFFF8244).
- **Loader tick**: ATU-II channel 1 counter B (TCNT1B 0xFFFFF442 against 0xFFFFF454 =
  0x4E2, TSR1B 0xFFFFF460, TIER1B 0xFFFFF464 bit 0, vector 96 → 0xCF0, IPRD bits 7–4 = 15).
  Without it requests are taken and never answered.
- **Security access**: `27 81` → `67 81` + 4 seed bytes; `27 82` + 4 bytes → `67 82` with any
  key: the key slots 0x6280 / 0x6300 / 0x6380 are erased (FF) in this image. The loader holds
  RIPEMD-160 constants (unused on this path).
- **Erase**: `31 81 82 F0 5A`, then poll `31 81 01` (01 busy, 02 done); while erasing, the
  RAM copy's interrupt handler answers the polls. Erases 0x8000 onwards (8.5 s for a 9CJ3A's
  0x8000–0xFFFFF [W]).
- **Write**: `34 82 a2 a1 a0 80` + 128 bytes coded by the loader's decode (0x42B0, its key
  word at 0x5FE0 = 0x8A894A07) + the complement of the CRC-16 (0x1490), low byte first;
  answer `74 …` ending 02. Patina's coder agrees with 0x1490 / 0x42B0 run in the emulator on
  random blocks (`patina-nissan/tests/ncs_rom.rs`).
- **Verify**: `31 82 00`, `31 82 01` → 02 (the loader's sums over what it wrote).
- **Finish**: `34 83 00 00 00 30` + a 48-byte record + CRC: the loader writes it after the
  last record (0x6F00 the factory's 9FM0A, 0x7000 the dealer's 9GC4B, the new one 0x7100);
  then `10 81`: interrupts masked, a loop at 0x464 until the board's watchdog resets the
  processor and the new software starts.
- **The flash controller** [W: npkern `pl_flash_705x_180nm.c`, the SH7058 manual's flash
  section]: FCCS 0xFFFFE800 (FWE bit 7, SCO bit 0), FPCS, FECS, FKEY 0xFFFFE804 (A5 to
  download, 5A to program / erase), FMATS, FTDAR (download base 0xFFFF0000 + 0x800 × TDA).
  The loader downloads the program routines to 0xFFFF2000 (FTDAR 4) and the erase routines to
  0xFFFF1000 (FTDAR 2) [O], calls base + 32 to initialise, base + 16 to program a 128-byte
  line from 0xFFFF832C, the erase entry with a block number. Blocks 0–7 4 KB, 8 is
  0x8000–0x1FFFF, 9–15 128 KB. Modelled as `patina-re::flash::FlashCtl` (the routines run
  natively at their entries, taking emulated time while interrupts are served).
- **Watchdogs**: the application uses the chip's WDT only as an interval timer; the board's
  external watchdog (port L bit 5) resets the processor when the loader stops feeding it.
- **Kept by the loader**: 0x7000–0x8000 (records) and 0x8000–0x8200 (written by the loader
  itself; the image's own bytes there are not what reads back). The NHU magic 4E4855F9 at
  0xFFF84 marks a valid application. `defs/controllers/nissan-ecm-vk56de-armada-2011.toml`
  `[flash]` carries these facts.
- **Left in its loader** (a write that stopped after the erase, 2026-12-18, the bench): with
  0x8200 onwards FF the board boots into its loader and stays there. It answers `10 C0` /
  `10 FB` / `10 81` / `10 85` (50 xx), `27 81` with a seed and `27 82` with any key, `31 81`
  (erase), and refuses reads (`23` → `7F 23 11`); `3E 00` → `7F 3E 12`. So the controller
  cannot be read, and cannot be identified by its software, but it can be written again: its
  loader area (0–0x8200, what the method's checks and the record use) is what the backup kept
  before the erase held. Patina's `recover_controller` / `patina flash recover` writes it with
  that backup standing for it. On the emulated ECM in lockstep the recovered image reads back
  (214 bytes differ, all in the loader's spans). The bench's ECM, left in its loader by the
  failed write of the P8 image, was recovered over the bench's wire the same way: its flash
  then held the P8 image (the same 214 bytes apart; the bench window closed during the
  read-back, so the comparison is of its saved state). It started, idled, pulled through 6th
  to 110 km/h at 30% pedal on the level and held 8th (gear number 8) on a 3% downhill at 20%.
- **Consecutive frames must come promptly** [O in the emulator]: the loader's flow control is
  block size 1, STmin 0 (`30 01 00`): a flow control after every consecutive frame. If the
  next consecutive frame comes about 15 ms or more after it (12 and 15 ms passed, 17 and 19 ms
  did not, times of the controller's clock), the loader's state machine (state word
  0xFFFF8230 bits 6–15, set by 0x3C5A) goes to its error state 0x200 and 0x3C7E calls 0x45A:
  interrupts masked, the loop at 0x464, until the external watchdog resets the board. The
  block is lost and the board boots into its loader again. The time scale rests on the loader
  tick and CPU clock modelled (`CPU_HZ` calibrated on the application's 10 ms messages [O]; the
  tick's divisor [I]), so the real limit may differ; a tester should answer each flow control
  within a few ms (a CANable is about 1 ms). This, not the flow-control wait, is what failed
  the bench's write of 2026-12-17: the virtual car ran its controller in 10 ms slices,
  delivering a frame only between them, so an exchange took 10–20 ms of the controller's
  time; it now runs 1 ms slices while a tester talks on its wire. With them the plain write
  of the P8 image over the bench's wire went through (2026-12-18: backup 8d4e02b3… read in
  268 s, erase and write to 870 s, read back equal but for the loader's 214 bytes in about
  19 minutes in all), and the ECM pulled through 6th and held 8th as after the recovery. The
  simulated TCU, unanswered by the ECM for the whole reprogramming, went to limp (U0100,
  held in 6th) and stayed there through a key cycle until the bench was restarted [I: the
  behaviour TCU's, not a real 8HP's].

### 2b. GM P59 PCM (2004 LQ4, OS 12587603) hardware use, from its firmware [O unless marked]

Image: community stock bin "2004 2500 LQ4 Auto 2wd stock OS12587603" (1 MB, kept out of the
repository with the other GM bins). Read from the reset path and the configuration tables it
copies into the registers; register meanings from the Motorola MC68332 and MC68336/376 user's
manuals [M]. Addresses are 24-bit (the CPU32 drives A0–A23; `$FB04.w` sign-extends to 0xFFFB04).

- **Processor: a CPU32 part of the MC68336/376 family, not a plain 68332.** The firmware uses a
  QADC at 0xFFF200 (the 68332 has no A/D), 3.5 KB of TPU RAM (TRAMBAR 0xFFC0 → 0xFFC000; the
  initial stack pointer 0xFFCE00 is its end; the 68332 has 2 KB) and four 4 KB standard-RAM
  modules whose control blocks sit at 0xFFFB40, 0xFFFB80, 0xFFFA80 and 0xFFFAC0 (base registers
  at +4: 0xFF8000, 0xFF9000, 0xFFA000, 0xFFB000; the 68336 has one, at 0xFFFB40). It is a GM
  custom member of the family [I]; forum sources call it "a custom to GM spec 68332" [W].
  No CTM4 or TouCAN access is made.
- **Reset:** SSP 0xFFCE00, PC 0x440. The reset code sets TRAMBAR and the RAM bases, VBR = 0,
  copies the SIM / chip-select / QSM values from a table at 0x1640–0x16CC (routine 0x138E), reads
  the reset status (0xFFFA07: bit 6 power-up, bit 5 software watchdog), runs initialisation
  (0xE52, 0x29320) and jumps through the pointer at 0x18B6 into a small task scheduler (task
  switch through `TRAP #7`, vector 39 → 0x596). The calibration word 0x8022 = 0xB99C selects a
  second chip-select layout (a development or alternate board [I]).
- **Module map** (MM = 1): SIM/SCIM 0xFFFA00 (SIMCR 0x0242: IARB 2), TPU RAM control 0xFFFB00
  (TRAMMCR 0x0100), QSM 0xFFFC00 with QSPI RAM 0xFFFD00–0xFFFD4F (receive / transmit / command;
  heavily used), TPU 0xFFFE00, TPU parameter RAM 0xFFFF00, QADC 0xFFF200, and **the J1850 data
  link controller at 0xFFF600** (PCM Hammer's kernel: configuration 0xFFF600, interrupt
  configuration 0xFFF606, transmit command 0xFFF60C, transmit FIFO 0xFFF60D, status 0xFFF60E,
  receive FIFO 0xFFF60F; the same addresses on P01 and P59 [W]). No chip select covers
  0xFFF600, so the DLC is likely on the chip [I]; its behaviour follows Motorola's J1850 DLC
  (status >> 5 is the receive-FIFO state, status & 3 the transmit-FIFO fill) [W].
- **Chip selects** (table 0x166C): CSBOOT 0x000000 1 MB read (the flash); CS0 the flash's write
  strobe, off at boot; **CS1 0xFFE000 2 KB** (external DSACK), a GM peripheral ASIC with ~80
  word registers in 0xFFE000–0xFFE2FF used from many routines [O] (role not settled; candidate
  for injector / spark / discrete outputs [I]); **CS2 0xFFD000 2 KB** 8-bit (upper byte): 16
  registers 0xFFD000–0xFFD00F, the external watchdog at 0xFFD006 (PCM Hammer toggles bit 7 there
  next to the SIM's 0x55/0xAA at 0xFFFA27 [W]); CS3 0xFFE800 2 KB, unused by this OS; CS4 CPU
  space, autovectors; CS9 0x400000 128 KB read/write (64 KB in the alternate layout), touched by
  a handful of routines at 0x408138–0x40816A [O], development memory [I].
- **TPU:** TPUMCR 0x6033 — EMU (bit 10) clear, so **the TPU runs its mask-ROM functions; no
  microcode is loaded** and TPU RAM is used as ordinary RAM (the stack lives there). TCR1
  prescaler bits 11, IARB 3. TICR 0xFE5F: channel interrupts at level 6, vectors 0x50 + channel.
  Channel function numbers (CFSR, ch0..15): 4, 5, 7, 7, 15, 15, 14, 14, 7, 7, 6, 6, 8, 6, 10, 11
  (ch0 / ch1 become 9 / 0 when byte 0xB37A is set). Interrupts enabled for ch3, ch12, ch14
  (and ch0 / ch15 vectors installed). In Motorola's standard ("A") mask $F is PPWA, $E OC, $B
  PMA/PMM, $A ITC, $9 PWM, $8 DIO, $7 SPWM, $6 QDEC, and $0–$5 are not standard functions [I,
  from Motorola function-library notes; the manuals at hand do not list the numbers]. Read that
  way: ch15 period measurement with missing / additional transition detect — the 24x crank
  decoder [I]; ch14 input capture — the cam [I]; ch4 / ch5 period-pulse accumulators — MAF
  frequency and vehicle speed [I]; ch6 / ch7 output compare; ch12 discrete I/O; ch0 / ch1 and the
  function-6 channels (10, 11, 13: three, so not quadrature decode) are **GM mask functions**
  without public documentation [I]. Sixteen channels cannot drive 8 injectors and 8 coils
  directly: spark and fuel go through either a channel-sequenced scheme or the 0xFFE000 ASIC
  [I], to be settled by running the firmware.
- **QADC:** QACR0 0x806A — externally multiplexed mode; queue 1 software-triggered (QACR1 0x0100
  after setup), QACR2 0x0028. 40-entry conversion table at 0x897B2 (channels in order: 49, 17,
  48, 0, 1, 57, 57, 8, 9, 24, 56, 60, 61, 28, 4, 5, 20, 6, 7, 22, 14, 15, 62, 30, 10, 11, 26, 58,
  59, 2, 3, 18, 50, 51, 0, 1, 16, 17, 48, 49); 60–62 are the internal reference channels
  [M]. Which sensor is on which channel is not settled.
- **Diagnostics:** J1850 VPW through the DLC at 0xFFF600 [O addresses, W behaviour]; no CAN
  controller is touched. PCM Hammer talks to P01 and P59 with header `6C 10 F0` [W].

**From running the image** (`patina-re::emu32` + `mc68336`, board file
`crates/patina-re/tests/data/gm-p59-board.toml`), 2026-12-16 [O unless marked]:

- **Boot:** after the SIM / RAM / QSM setup the firmware sets the TPU up (one host service
  request per channel), times its start-up delays with channel 3 (function 7: host service 1
  puts TCR1 in parameter word 0, routine 0x1BD4), initialises the ASIC on CS1 (~320 register
  writes) and waits on its free-running counter **0xFFE1E4** (also widened to a 32-bit time by
  routine 0x136A; its rate is not known, 1 MHz assumed [I]). It then requires **0xFFE0E0 to
  read 0x00A3** (an identification) or halts through **routine 0x54C**, the fatal stop (writes
  0xFFFF to 0x8FF0 and the caller to 0x8FF2, then `stop #$2700`, leaving the external watchdog
  to reset the CPU).
- **ASIC channel words** 0xFFE200–0xFFE238 carry a channel index in the high byte (eight with
  low byte 0x1C at 0x200–0x20E, four at 0x210–0x21A, a third group at 0x21C–0x238); reading
  them, bits 0 and 2 act as busy flags the firmware waits on before copying a channel's
  registers at 0xFFE042 + 2n and 0xFFE082 + 2n (routine 0x79668) [I: read as clear lets it
  continue]. 0xFFE280–0xFFE29C hold an index table 0–14. The level-3 autovector (vector 27,
  CS4 autovectors) is the ASIC's interrupt; 0xFFE2F4 its status / acknowledge (bit 1, written
  0x0200 / 0x1000 by handler 0x2B656).
- **Correction to the TPU reading above:** channel 14 (function 10) is **not** input
  capture. On host service 2 it sends an 8-byte buffer the host puts in parameter words 4–7,
  with a count in word 0; the host waits for bit 0 of word 1 before the next (routine
  0x22322). A TPU-driven serial output [I: destination not known]. Function numbers on this
  mask do not follow Motorola's "A" mask.
- **Clock:** SYNCR is written 0x400C, which gives no sensible PLL frequency; the SCI's divisor
  (SCCR0 = 92) gives GM's 8192 baud at fsys = 24.117 MHz, taken as the system clock [I]. TPU
  TCR1 = fsys ÷ 32 ÷ 8 (TPUMCR 0x6033). The periodic interrupt timer is the scheduler's tick
  (vector 0x42, handler 0x2B718 via the dispatcher at 0x644).
- **Interrupts:** a common dispatcher (0x644) saves the registers and calls the handler whose
  address the vector stub put in a0: TPU channels 0x50 + n, PIT 0x42, ASIC 27, DLC 0x70–0x75
  (handler 0x2B7D2 → 0x85D6E), `TRAP #7` the task switch. Division by zero (vector 5) is
  handled on purpose: handler 0x6C2 sets V in the saved SR, keeps the address (from the
  format-2 frame) and returns — it happens hundreds of times with zero inputs.
- **DLC:** configuration 0xFFF600 = 0x0081, interrupt configuration 0xFFF606 = 0x01 (level 1
  [I]) and **vector 0xFFF607 = 0x70**. At start-up the firmware writes the level before the
  vector: just after reset the level is set and the vector still 0; by 0.05 s the vector is
  0x70 [O: the 2004 LQ4 on its emulated board]. Frames go out as words to 0xFFF60C (command
  byte, data byte): command 0x14 with the first byte, then data bytes alone, 0x0C with the last.
  Reception is interrupt-driven: the handler reads status and FIFO together as a word at
  0xFFF60E; receive state 2 is a data byte, 5–7 a completion code ending the frame (bit 7 of
  the code set: an error) [I: state meanings from this handler and PCM Hammer]. The firmware
  expects to hear its own frames back (as on the bus): without that echo it sends each reply
  twice.
- **J1850 traffic:** at start-up the PCM (node 0x10) sends `68 EA 10 0A 01`, `49 92 10 01`,
  `88 53 10 04` and `E8 FF 10 03` (repeated). It answers functional OBD-II requests
  (`68 6A F1 …`) with `48 6B 10 …`: mode 01 PID 00 → `41 00 BF BF B9 94`; PID 0C → 0 rpm;
  PID 05 → 140 °C with all analog inputs at 0 V (a shorted thermistor); PID 01 → MIL on, one
  stored code; mode 09 PID 02 → the VIN in five frames (a 2004 C2500-series truck with the
  LQ4, engine code U). Mode 01 addressed physically (`6C 10 F1 01 00`) is refused:
  `6C F1 10 7F 01 00 11`.
- **Without an engine:** a seven-state machine (state byte 0xFFAD23, routine around 0x28560)
  watches engine speed (0xFFB4A2, compared with 0x500) and timers and, with the engine stopped
  and no other modules on the bus, ends in a controlled reset through 0x286FA → 0x54C some
  seconds after start. Engine and key inputs are the next work.

**With the crank turning** (board in `defs/controllers/gm-pcm-p59.toml` `[sim]`, crank model
`patina-re::crank32`), 2026-12-16 [O unless marked]:

- **Correction to "Without an engine" above:** 0xFFB4A2 is **not engine speed but the
  ignition voltage**, in 1/256 V: QADC channel 6, scaled by the calibration word 0xF7EE
  (0x1980, 25.5 V full scale) in routine 0x80770, which the reference task runs. The state
  machine's thresholds (0x300, 0x500, 0x880) are 3, 5 and 8.5 V. The controlled reset after
  start is the PCM finding the ignition off; with 14 V on channel 6 it runs on (70 s tried).
- **Clock, revised:** the engine-speed constants need TPU TCR1 at exactly 12 MHz, which
  TPUMCR 0x6033 gives if bit 4 is the TPU2's DIV2 (TCR1 = fsys ÷ 2) and fsys is 24.000 MHz
  [I]; the SCI divisor 92 is then the nearest to 8192 baud. This replaces the 24.117 MHz
  reading above.
- **OBD mode 01 table** at 0x22B4: eight-byte entries (PID word, flags, handler address).
  PID 0C → 0x49D62: rpm × 4 = 0xFFA562 × 25 / 32, so **0xFFA562 is engine speed in
  rpm × 5.12**.
- **Engine speed** (routine 0x7DE52, run by the reference task when the cam count 0xFFAC34
  equals 0xFFA58E and the sync bit is set): below about 500 rpm from the ASIC's tooth period
  0xFFE1CC (≥ 0x773: speed = 0xFFA58A × 0xCA0C2 ÷ 0xFFE1CC), above it from TPU channel 1's
  parameter word 3 (speed = 0xFFA58A × 0x186A000 ÷ (word 3 × 0xFF82E6 ÷ 0x8000)).
  0xFFA58A = 48 ÷ cylinders (calibration byte 0x8109 = 8) = 6 teeth per reference (0x21C0).
  With TCR1 at 12 MHz the TPU form is rpm = 30,000,000 ÷ the tooth period: a 15° tooth, the
  24x wheel [D]. The ASIC's period counts at TCR1 × 15 ÷ 464 (≈ 388 kHz) by routine
  0x82766's comparison of the two (×0x1D0 ÷ 15) [D].
- **Cylinder reference:** the ASIC's level-3 interrupt (vector 27, handler 0x2B656: 0x1000
  written to 0xFFE2F4 acknowledges it) posts the reference task 0x29A74 through the event
  queue at 0xFFB97C (idle loop 0x2B7EC). The task advances the cylinder counter 0xFFAC47
  (modulo the cylinder count; 8 means not known), and runs engine speed, ignition voltage
  and the fuel / spark routines. Sync (0xFFAA92 bit 5) is set when two references come
  closer than calibration byte 0x9A9C in periodic-timer ticks (0x82766).
- **Clock correction 0xFF82E6** (×0x8000 = 1.0; 0x8000 at start, 0x21AC) is computed every
  scheduler pass from TPU channel 3's words 3 and 4 (routine 0x2B248: word 3 × 64 ÷ 3 ×
  32768 ÷ word 4; word 3 is set to 0xB5B at start). Word 4 at 62016 gives 1.0; what it
  measures is not known [I]. Channel 14's serial bit time is word 4 ÷ 256 (0x22388).
- **Cam:** TPU channel 3 (function 7) is the cam input: its interrupt (0x7C7E8) tests word 1
  bit 15. A high edge with no cam seen this cycle (0xFFAC49) runs 0x7C71C: the cam count
  0xFFAC34 is incremented, the ASIC's tooth position (0xFFE1DE, read until it agrees with
  0xFFE0C4) and a **QSPI peripheral's reply** (routine 0x782A6 through 0x78DDE / 0x78946 /
  0x7885E; the cylinder is (reply byte ≫ 1) & 0x1F) place the cylinder, and the ASIC is set
  for sequential operation (0xFFE1D8 / 0xFFE1DA, 0xFFE0CC, 0xFFE2F4 = 8, 0xFFE2D4 = 8,
  0xFFE09C |= 0x20). Any other cam interrupt sets the cylinder to 8 (not known).
- **Measured on the emulated board at 800 rpm** (crank only, no cam): references at 53 per
  second, sync set, state 3, 0xFFA562 = 4096 (800 × 5.12), and mode 01 PID 0C answers
  `0C 80` (800 rpm). The ASIC is written about once per reference (0xFFE034 = 0x29A,
  0xFFE0B8 / 0xFFE0BA = 0x37C, 0xFFE1B4 = 0x3F2, 0xFFE0D6 = 0xC000…) with the same values
  each time: with the cylinder not known, no per-cylinder fuel or spark is scheduled.
  Where injectors and coils are driven (the ASIC's eight channels at 0xFFE200–0xFFE20E,
  or drivers on the QSPI) is not settled.

**Cylinder, fuel and spark** (same board; cam, position chip, sensors, MAF and outputs in
`gm-pcm-p59.toml`), 2026-12-16 [O unless marked]:

- **Crank position chip on the QSPI:** chip select pattern 0xF. Asked with one 8-bit command
  0x00 (routine 0x782A6 through 0x78946: the background queue halted, one transfer, the
  queue restarted), it answers the crank's tooth within the turn: the firmware takes
  (answer ≫ 1) & 0x1F, 0–23. Configured at start with 0x300E, 0x00A7, 0x0080, 0x0020.
  The background QSPI queue (wraparound) polls four other chips all the time: pattern 0xE
  (command 0x0A00 + 4 words), 0xD and 0xB (0x2800 + 3 words each), 0x7 (0x27 + 1 word);
  what they are is not known. (Since found: 0xE, 0xD and 0xB are output drivers whose first word is
  their fault status, and pattern 0xF is shared by three more drivers and the position chip,
  told apart by port C pins: "What the pending codes at idle tested" below.)
- **Placing the cylinder** (0x7C59E, on the cam's first rising edge): tooth (0–23) and the
  cam level read in ASIC 0xFFE040 (bit 5 for teeth 3–7, bit 0 otherwise) select the
  cylinder index from tables 0x895EE / 0x89606: teeth 0–4 index 0, 5–10 index 1, 11–16
  index 2, 17–22 index 3, 23 index 4 in the turn the cam reads high below tooth 8; 4–7, 0
  in the other. The angle into the cylinder is calibration word 0x810A (2958 = 65° in
  4096-per-90° units) less table 0x8961E (683 per tooth). So references come at teeth 0,
  6, 12, 18, **65° before each cylinder's top dead centre** [D]. The cam (TPU channel 3)
  then raises no more interrupts: any later one is taken as lost sync (0x7C79A), so the
  TPU function checks later edges itself [I]. With the cam modelled the cylinder counter
  0xFFAC47 runs 0–7 with the references.
- **Where the cam's edges lie** (correction, 2026-12-17): the cylinder tables alone allowed
  edges at tooth 8 (the phase first modelled, rising at crank 480°), but the cam test
  (0x609F0) counts the cam's edges on the ASIC's capture channel 1 (0xFFE0E4 / 0xFFE084,
  kept as 0xFFAC3A / 0xFFAC3C by 0x7C358) and wants exactly one new edge at cylinder index 1
  (0xFFAC3E) and one at index 5 (0xFFAC40): none is P0342 (counters 0xFFAFF6 / 0xFFAFF8
  against calibration 0x16684–0x16686, 15 / 50), more P0341 [O]. With edges at tooth 8 the
  counts came at indexes 2 and 6 and the car set P0342 and P0343. The edges lie among teeth
  3–7: the teeth where the sync reads bit 5 of 0xFFE040 (a level latched before the edge,
  4 teeth in the model [I]) instead of bit 0, and the sync comes on the rising edge itself
  [D]. Modelled rising at crank 420° (tooth 4 of the second turn); which counter register
  counts which direction is [I].
- **Fault checks that cut fuel** (0xFF803D bits, then 0xFFBEF1 and 0xFFA59C bit 3):
  bit 4 from 0x216EE: the SIM's SYPCR, SYNCR, PICR and PITR read back against the reset
  table (SYPCR takes one write after reset [M]) and TPU channel 3's word 2 against the
  periodic timer (0x2180E: one 8.9 ms tick 0x2CC2–0x3492 counts, two 0x5984–0x6924; a
  ~1.4 MHz count, not TCR1, so probably TCR2 from the T2CLK pin [I]); bit 1 from the
  background RAM test (0x27258 → 0x27642 / 0x2767E: 0xA5 / 0x5A patterns, each word
  restored).
- **Theft deterrent (Passlock):** state machine 0x84DD0–0x85316 (state 0xFF8D17); its fuel
  disable 0xFF8D1A applies when calibration byte 0x1F784 is 0 (it is) and clears base fuel
  0xFFA126 (0x30DA8 through 0xFFA93B, 0x3089E). With no body module answering on J1850 it
  stays set. The board's run holds it clear (the state a valid answer leaves), the RAM
  test's stores passing the hold; the exchange itself is not decoded.
- **Sensors on the QADC** (found by moving one channel at a time and reading the OBD PIDs):
  channel 20 coolant (2.5 V reads 77 °C), 22 intake air (2.5 V reads 27 °C), 57 manifold
  pressure (2.5 V reads 57 kPa); channel 6 ignition voltage (above). PID variables: 05
  0xFFADB8, 0B 0xFFB296 (kPa × 51), 0D 0xFFAEC0, 0E 0xFF9840 (spark, 4096 per 90°), 0F
  0xFFB3EA, 10 0xFFAC82 (g/s × 128), 11 0xFFA598 / 0xFFAB64. Throttle did not move with
  any single channel tried (0–3, 7–11, 16, 18, 24–30, 48–59).
- **Mass air flow:** a frequency counted by **ASIC channel 2**: edge count 0xFFE0E6, time of
  the last edge 0xFFE066, latched behind busy bits 0 and 2 of 0xFFE226 (0x79668 copies
  channel n's 0xFFE042 / 0xFFE082 / 0xFFE062 / 0xFFE0E2 + 2n). Frequency 0xFFAC84 = edges
  × 0x2053D ÷ time (0x823CE), clamped 0xC00–0x6000, to g/s by the table at 0xF85A (1.6 g/s
  at 0xC00 to 454 g/s at 0x6000). Taking 0xFFAC84 as twice the frequency (GM MAFs run about
  1.5–12 kHz) puts the time clock at 66.2 kHz [I].
- **Fuel:** base fuel 0xFFA126 → 0xFFA13C (transient correction) → 0xFFA13E (× short-term
  trim 0xFFA8A6) → pulse width 0xFFB0E8 (0x347DC: × 0xFC9 ÷ 2 ÷ injector flow 0xFFB0EC,
  plus 0x34550) → **0xFFE000 + 2n, one word per cylinder index** (0x32A0C: × the
  cylinder's trim 0xFFE732 + 2n ÷ 0x800 when its enable table byte is set; all cleared on a
  fuel cut). At 800 rpm with 2800 Hz on the MAF the eight words read 0xA7: 2.5 ms if they
  count at the MAF clock [I].
- **Spark:** 0x3BAB2 writes (65° − advance), in 1/256 of a tooth, less 32, to **0xFFE0B8
  and 0xFFE0BA**; 0x37C ≈ 11° advance. PID 0E agrees with it (16° read while the board
  logged 16.5°). Dwell and the coils' own sequencing are inside the ASIC, not decoded.
- **On the emulated board** (crank held at 800 rpm, sensors and MAF at a warm idle): every
  reference fires the next cylinder in the LS order 1-8-7-2-6-5-4-3 (index 0 taken as
  cylinder 1 [I]) with 2.52 ms of fuel and 11–16.5° of spark, the advance moving as idle
  control works against the held speed; OBD answers coolant 91 °C, MAP 38 kPa, airflow
  6.35 g/s, spark 16°, 800 rpm. A request arriving while the PCM sends a burst of its own
  frames is lost (the model delivers it at once; a bus would make it wait).

**Cranking, starting, idling** (same board, the LQ4 engine of `engines/lq4` turning it),
2026-12-17 [O unless marked]:

- **The A/D queues run by themselves.** QACR1 = 0x0600 (queue 1, CCW 0–5: channels 49, 17,
  48, 0, 1, 57) is externally triggered, continuous; QACR2 = 0x1A86 (queue 2 from CCW 6:
  57, 8, 9, 24, 56, … 20, 6, 22 …) runs on the interval timer, continuous [M for the
  encodings]. Only two software scans happen, at start: an emulator that converts only
  then leaves the firmware reading start-up values for ever (MAP stuck at the 100 kPa of a
  stopped engine, ignition voltage at the battery's 12.5 V).
- **Sensor transfer curves, read back:** each input set on the emulated board and read
  over mode 01. Coolant (channel 20, PID 05): 1.0 V 125 °C, 1.5 V 105, 2.0 V 90, 2.5 V 77,
  3.0 V 66, 3.5 V 53, 3.9 V 42; above about 3.95 V another curve (4.0 V −9 °C, 4.25 V
  −15 °C) — a dual-range sensor whose pull-up the PCM switches [I]; the switching output is
  not found. Intake air (channel 22, PID 0F): 0.5 V 88 °C … 2.5 V 27 … 4.5 V −16. MAP
  (channel 57, PID 0B): about 19 kPa a volt, 0.5 V 19 kPa, 4.75 V 100. MAF (ASIC channel 2,
  PID 10): 1500 Hz 1.58 g/s, 2800 Hz 6.36, 4500 Hz 22.4, 8000 Hz 121, 12000 Hz 417. The
  curves are in the P59's `[sim.wiring]`.
- **Engine state** 0xFFAD23 (routine 0x282C4 … 0x286CA, transitions 0x28730 by table
  0x88D92): 2 stopped with the key on, 1 cranking, 3 running, 4 a stall timed out, 5 power
  down. Cranking (1) becomes running (3) when the speed 0xFFA562 passes a coolant table
  (0x9AC4: 0x0800 = 400 rpm cold down to 0x0200 = 100 rpm hot) and enough references have
  come (table 0x9AA4); below it, it drops back to 2 unless a crank event came within 60
  periodic-timer ticks (calibration byte 0x9A9C: 0.54 s). Each drop clears the sync bits
  (0xFFAA92 bits 7 and 5), so with nothing else the PCM bounces 2 ↔ 1 at cranking speed
  and never syncs.
- **TPU channel 0** (GM function 4, interrupt vector 80 = TPU base 0x50 + channel 0; CIER
  0x4009 enables channels 0, 3 and 14): its handler (0x2B6F8 → 0x299AC → 0x82706) stamps
  the crank event time (0xFFAA80, which keeps cranking alive), sets 0xFFAA92 bit 6, counts
  0xFFB24A and, while cranking, computes the cranking spark (0x3B82A → 0xFFE0A6 / A4 /
  9E). Raised at every reference on the emulated board [I: what the channel's pin really
  carries is not known]; with it the PCM syncs at 150 and 220 rpm.
- **On the emulated board, from the key:** plate at 0.04 [I: the PCM's idle air is not
  modelled, so the plate stands for it], warm engine (85 °C), starter 150 N·m to 220 rpm
  [I]. The PCM syncs, places the cylinder and fuels while cranking (about 40 mg a cylinder,
  λ about 0.9); the first burn comes about 1.1 s after the starter engages, the engine flares
  to about 1500 rpm, dips to 570 as the manifold pulls down (fuel lags the meter: λ to 1.4 for
  a few firings), and settles at 780–820 rpm, 20 kPa, λ 0.97–1.03, spark 13–17°. OBD then
  reads coolant 85 °C, MAP 20 kPa, spark 16°, airflow 8.12 g/s (the engine's 8.33), 796 rpm
  (the engine's 796). With the plate at 0.03–0.035 the flare runs lean past misfire and it
  stalls; at 0.05 it idles near 1000 rpm. The injector flow (4.2 g/s, 0.5 ms opening) is
  fitted to this idle [I]. About 35 million instructions a second: some 9× real time.

**In the virtual car** (2026-12-17) [O, emulated]: run in real time (`patina-bench`, about
7.5× headroom), the plate held at the 0.04 idle bypass (`idle_bypass` in `engines/lq4`: the
PCM's idle air control is not found [I]), the PCM cranks and idles at 780–810 rpm. Over its
data link on a `vpw:` wire, Patina's `connect_vehicle` finds node 0x10 (`J1850-10`) and reads
PID 0C 781.75 rpm and PID 05 88 °C (the engine at 88 °C). J1979's reads go functional
(`68 6A F1`), the node picked by the answer's source byte, since the PCM refuses them
physically (above); Patina sends a clear (mode 04) physically all the same, so it is never
heard by every node — whether the P59 takes a physical clear is not yet seen.

**Idle air: a throttle command to the TAC module** (2026-12-17) [O unless marked]. This
calibration is **drive-by-wire**: it has the IAC stepper's tables (`IAC Motor Steps Vs.
Effective Area` at 0xF4CC, read by 0x37CE2…) but their codes are off (P1508 / P1509 enable
bytes 0x18BE9 / 0x18BEA = 0) and the TAC module's are on (P1516 0x18BEB, P2108 0x18C11,
P0068 0x18B2C = 1) [addresses from the community XDF, W; values O]. There is no stepper
output: idle air is throttle opening, sent to the separate Throttle Actuator Control module.
This replaces the "idle air control is not found" above and in `engines/lq4`.

- **The link is TPU channel 14** (the serial output under "Correction to the TPU reading").
  Routine 0x2321E sends the 4 bytes at 0xFFA5B0 through 0x22322 (count in d0, buffer in a0;
  it waits for word 1 bit 0, copies the bytes to parameter words 4–5, sets the count in word
  0 and asks host service 2); it first clears bit 7 of channel 15's word 0 [I: channel 15
  may be the receive side].
- **The frame** (built by 0x22A90–0x22CAA): bits 0–9 of the word at 0xFFA5B0 are the
  **throttle command**, `0xFF9050 × 0xB4C2 ÷ 0x1400 + 10`, held to 0x3F2 (0xB4C2 = 0x2B2
  here; 0x3F2 is also sent when the PCM forces it, 0x22C4A); bits 3–6 of byte 0 a message
  number, bit 2 a check (0x276D4), bit 7 cleared; byte 2 status bits (from 0xFFA59C,
  0xFFA592 bit 5, the gear state 0xFF9061 / 0xFF9062); byte 3 a checksum, 0x100 less the
  sum of the bytes before it. Seen in the virtual car: `04 6C 00 90`, `0C 6C 00 88` (command
  108 during the start), then `00 4F A0 11`, `08 4F A0 09`, `00 4E A0 12` (79, 78 at idle).
- **Where the command comes from:** idle airflow request 0xFFA6EC (g/s × 1024 [I]: 8553 at a
  warm idle, the engine taking 8.33 g/s) → routine 0x35D1C → idle effective area 0xFF94CC
  (capped by `Max Desired Idle Effective Area` 0xED7A in some modes) → × `Idle Throttle Area
  Scalar` 0xED44 ÷ 0x5000 → idle throttle area 0xFF94CE (to 0x2800) → copied with the pedal
  requests (0xFF9074–0xFF9078), engine speed (0xFF907E) and others into the electronic
  throttle routine's inputs (0xFF907A, at 0x2365E) → the chosen area 0xFF9058 /
  0xFF9052–4 (to 0x2800) → `ETC Throttle Rotation Vs. Throttle Area` (0xB5DC) → wanted
  rotation 0xFF908A → slewed (0xFF908C, steps 0xFF908E up / 0xFF9090 down) → limits →
  0xFF9068 → **0xFF9050**, the rotation commanded (0x1400 the most, so % × 51.2 [I]).
- **No TAC module answers in the model**, and the PCM knows: it stores **U0107** (lost
  communication with the TAC module); also pending P0230, P0342, P0343, P0443, P0449, P0452,
  P0641, P0651. Its idle control does not close the loop: with 30 N·m of load the engine
  sags to 640 rpm and the airflow request only decays with the start-up airflow (8553 →
  7221 over 40 s); with 80 N·m it stalls and the request rises to 13917 (start-up again).
  The engine's plate does not follow the command (the fixed `idle_bypass`). What the TAC
  module sends back (pedal and throttle positions), and on which channel, is not found.

**The TAC module's answer, and the module modelled** (2026-12-17) [O unless marked]. This
answers the open question just above.

- **Channel 15 receives it.** Channel 14's interrupt (vector 0x5E → 0x22EB8, when the
  command is out) sets channel 15's byte count to 7 (bits 8–11 of word 0, as on channel 14:
  the count of 0x0483 is 4), clears its interrupt flag and enables it (CIER bit 15); channel
  15's interrupt (vector 0x5F → 0x223EA) copies the bytes from parameter words 4–7 to
  0xFFA5A8 and checks word 1 bits 1–2 (errors).
- **The answer**, 7 bytes, accepted only if all hold: byte 6 is 0x100 less the sum of bytes
  0–5; byte 0 bit 7 set; bits 3–6 of byte 0 equal the message number of the command just sent
  (0xFFA5CE, 0x22D84) and at most 4 (the PCM alternates 0 and 1; 2–3 and 4 are diagnostic
  requests); bits 0–9 of the words at bytes 0 and 4 within 10…0x3F2. Failures count in
  0xFFA5C4–0xFFA5C8. Bytes 2–3 and bits 2–7 of byte 4 are the module's fault flags, each
  debounced (0x229C4) into 0xFFA592–4 and raising a code through 0x5F110.
- **Byte 0's field is the accelerator pedal**: less 10 into 0xFFA590 → 0xFF9000 (0x21930);
  0x21A06 keeps a learned rest (0xFF82CA) and makes the pedal 0xFF900C = (field − 10 − rest)
  × 1021/204 × 0xA882 (7762) / 2048, 0x1400 = 100 %, then a 4 % deadband (0xA884 = 205) gives
  the pedal request 0xFF900A, the electronic throttle routine's 0xFF907C.
- **Byte 4's field is the plate's actual rotation**: less 10 into 0xFFA594, scaled by
  0xB592 (0xBDC) into **0xFFA598** — the same 7.42 units a count as the command, so 0x1400 is
  100 % — read by PID 11 (0x44420) and compared with the command 0xFF9050 (0x22CAE; P1516).
- **Modelled** (`gm-pcm-p59` `[sim.board.serial_throttle]`, `patina-re::actuator`): the
  module takes each command, moves its plate towards the rotation with a 30 ms lag [I] and
  answers 1.5 ms after the command is out [I], with the message number echoed, the pedal (10
  at rest, 290 fully down [I]) and its rotation. The engine model's plate opening comes from
  the rotation through the PCM's own `ETC Throttle Rotation Vs. Throttle Area` (0xB5DC) [D],
  the model's flow capacity taken as 3.5 × the PCM's area fraction [I, fitted at idle].
- **With it answering:** U0107 is no longer set (pending codes P0230, P0342, P0343, P0443,
  P0449, P0452, P0641, P0651: answered since, "What the pending codes at idle tested"
  below), and with nothing stored the PCM sends **no answer at all to
  mode 03** (it answered `43 C1 07 …` with U0107 stored). PID 11 reads the plate's rotation
  (10.2 % at idle). The PCM starts and idles the engine on its own throttle: start-up
  airflow 13.6 g/s (rotation 14 %, the plate 0.055) for the flare, then an idle near 700 rpm
  with the rotation near 10.6 %. With the model's 0.25 kg·m² the flare to 1775 rpm falls
  through idle and stalls; with 0.45 (the converter's impeller turning with the crank [I]) it
  catches. **The idle hunts**: about ±50 rpm with a period near 1 s, the plate 0.034–0.043,
  spark 15–30° and the mixture leaning to λ 1.2–1.5 in the slow half (mean λ 1.18 over a
  second), while each burn's fuel matches what its pulse delivered. Under the fixed bypass
  (U0107 set) the same engine idled at λ 1.03. The PCM's fuel (0xFFA126 = (0xFFA0E6 +
  0xFFA942) × 0xFFA1F2 ÷ 0x1000, 0xFFA1F2 = 279: 1/14.68) aims at stoichiometric on its air
  estimate 0xFFA0E6; why that estimate runs low in the swing (a speed-density blend against
  the model's manifold, 7 L [I]) is not found. A 4.5 or 3.5 L manifold stalls it.

**Correction to "the idle hunts" above: the model breathed too well** (2026-12-17) [O, emulated].

- **The PCM's air per cylinder** (routine 0x7A040–0x7A346, run mode: 0xFFA0E6 = 0xFFA0C6 ÷ 2)
  is GM's dynamic airflow model: 0xFFA0C6 is a weighted sum (coefficients from a table at a2)
  of the MAF's air per cylinder 0xFFA0C2 (and its last value 0xFFA100), a speed-density air
  0xFFA0D0 (and its last two, 0xFFA110 / 0xFFA112), 0xFFA0D8 (with 0xFFA10C / 0xFFA10E) and
  0xFFA0C8 — about 8 units a mg (1254 at 157 mg). With U0107 set it followed the MAF alone
  (0xFFA0C6 = 0xFFA0C2); with the TAC module answering it leans on speed-density.
- **Its speed-density read a steady 0.82 of the model's air** with the model's volumetric
  efficiency at 0.9: speed held at 800, 1600 and 2400 rpm, the plate stepped from 20 to 100
  kPa, 0xFFA0D0 / the model's air was 0.81–0.86 throughout (below about 15 kPa 0xFFA0D0 holds
  a floor of 94 mg), while the MAF estimate agreed with the model within 3 %. So the model
  filled each cylinder 18 % better than this calibration expects; the blend fuelled for the
  speed-density air, the engine ran lean, and the lean burns fed the hunting.
- **`volumetric_efficiency = 0.74`** in `engines/lq4` (0.9 × 0.82, [D]): the PCM's estimates
  agree; the flare peaks near 1000–1150 rpm and the engine settles to a steady idle near 715
  rpm, MAP 24 kPa, λ 1.01–1.02, spark 14–16°, the plate 0.035 (rotation 0.099). The inertia
  is back at 0.25 kg·m² (0.45 is not needed). A few rich misfires (λ 0.58) come as the
  start's flare pulls the manifold down from 87 kPa, then none. Under 30 N·m of load the
  speed dips to 600 rpm and the PCM opens the plate (0.036 → 0.046) and adds spark, holding
  676 rpm; a sudden 80 N·m stalls it.

**How the P59 knows a J1850 frame went out** (2026-12-17) [O from the firmware, emulated;
register meanings [I]]. Several PIDs read back to back often went unanswered, then nothing
at all for about 14 s; the data link model (frames on the bus in no time, its own frames
echoed with completion code 0x00) caused it.

- **Sending:** the send routine writes the frame (0x420be) and sets 0xFF9AA4 to the
  message's slot. A task (0x45ae8) starts no other message while 0xFF9AA4 is set; it clears
  it once the status register's bits 1–0 read 0, the transmitter idle (0x41df6).
- **Sent or lost:** the data link's interrupt handler (0x85d6e) takes a frame whose completion
  code has bits 5–4 set (0x30 in the model) as the node's own frame heard back: sent (0x85e66,
  the slot freed). Finding the transmitter idle with 0xFF9AA4 still set and no such frame,
  it counts the frame lost (0x85f90 → 0x41daa: the message queued again, 0xFF9AA2 counted);
  after three it sets 0xFFAB1E to 0x640 and keeps quiet (1600 — about 16 s if its unit is
  10 ms, as the silence suggests [I]).
- **The bus model now** (`mc68336::Dlc`): each frame takes its VPW time on the bus [W: SAE
  J1850 1X timing — 200 µs start of frame, 64 / 128 µs bits, the CRC, 200 µs end of data;
  the next frame 300 µs after the last bit], one frame at a time, a frame from another node
  waiting for the bus; the transmitter reads busy (bits 1–0 = 1 [I]) from the first byte
  until its frame has left the bus; its own frame comes back with completion code 0x30. 400
  requests back to back, at every phase of the PCM's frames, are all answered.
- **Its answers can be late:** it sends one frame each ~18 ms task, its broadcasts before an
  answer; behind a round of them (about 20 normal-mode frames, `88 …`, `8a ea 10 20 xx …`)
  an answer came 0.7 s after the request. J1850 reads wait 1.5 s
  (the OBD client's default on J1850, `patina_obd`; CAN 0.6 s).
- **Multi-frame answers:** it puts its broadcasts between an answer's frames too. Over 120
  mode 09 requests at random times: frames of one answer at most 53 ms apart, the bus never
  quiet more than 28 ms between them; the calibration IDs (8, in 32 frames) take 0.62–0.68 s;
  no answer to PID 06 (CVNs). patina-obd now waits the timeout for an answer's first frame
  only, then takes frames while they keep coming (ending at 150 ms of quiet bus or 1 s with
  none of the answer), and stops at once when the content says it is complete.
- **CVNs only after a key-off** (2026-12-17) [O, emulated]. 09 00 answers `FC 00 00 00`
  (01–06; no 0A, the ECU name); 09 05 says 8 CVN frames, but 09 06 is answered only once
  0xFF80DF is set (0x3F8D8): until then nothing (a physical 09 is refused, `7F 09 06 11`).
  The CVNs are a CRC-16 (table at 0x88612) over the whole image and the eight calibration
  segments (0x8000–0x1FFDF, regions at 0xFF9280), 0xFA00 bytes a pass (0x2B4F8), run only in
  power state 5: the ignition below 5 V for 0x3C0 ticks (~8.5 s) with the engine stopped.
  They take ~16 s, land at 0xFF80E0 (8 words), then the PCM powers down through 0x54C
  (`stop #$2700`) ~25 s after the key went off. So a P59 gives CVNs from the second key
  cycle on, out of RAM it keeps on its standby supply — taken to be the 4 KB block at
  0xFF8000 [I: its power-down note at 0xFF8FF0, a checksum over the block's start checked at
  boot (0x7792C), the CVNs kept there]. The virtual car now runs that after-run and keeps
  the block; patina-obd's vehicle info asks only for what 09 00 lists.
- **No codes, no answer:** with nothing stored the PCM does not answer mode 03 (above), which
  J1979 allows on its older links [W]; patina-obd takes the silence as no codes when the node
  answers mode 01 PID 00.
- **What the pending codes at idle tested** (2026-12-17) [O, emulated, unless marked]. A
  failed test reports its index in the code table (0x87F70: a count, then 4-byte entries,
  code word first) through 0x5F110, a passed one through 0x5F0BE; stopping there on the
  idling board names each test and its caller. The nine pending codes, and what answers
  them now in `gm-pcm-p59` `[sim.board]`:
  - **P0641 / P0651, the 5 V references A / B:** read back on QADC channels 16 (0xFFF2F8)
    and 18 (0xFFF2EE) and kept in 8 bits; outside 0xE0C5–0xF0E5 (4.41–4.72 V, calibration
    0x195E8–0x195EE) a flag (0xFFB42A / 0xFFB42B, set at 0x75CF2 / 0x75D6C) times out into
    the code (0x751B4 / 0x751F8, 320 counts at 0x17494 / 0x17496). Held at 4.56 V [I].
  - **P0230, the fuel pump relay's circuit** (0x73E22): bit 2 of 0xFFBF10, the word an
    output driver on the QSPI answers (0x78742–0x78772; bit 3 is index 0x89, P0654, the
    engine speed output). Three such drivers sit on pattern 0xF, each selected by a port C
    pin driven low through 0xFC0 (d0 0x41 / 0x43 / 0x45: bits 0 / 1 / 2 of 0xFFFA41; their
    words in 0xFFBF0C / 0xFFBF10 / 0xFFB54E); the crank position chip is the fourth, on bit
    5 (d0 0x4B). The model had no port C selects, so the position chip answered for all
    of them, its tooth number reading as faults.
  - **P0443 / P0449, the EVAP purge and vent solenoids** (0x740E0): a bit set in the low 7
    bits of either byte of an output driver's status word, the first of five each that the
    background queue (0x79266) reads from patterns 0xE, 0xD and 0xB (0xFFA764 / 0xFFA766 /
    0xFFA768). Nothing answered them (0xFFFF): every tested output failed.
  - **P0452, the tank pressure sensor** (0x64FA8): QADC channel 11 (0xFFF2E2 → 0xFF9B2C) in
    0.02 V against 0.1 V (P0452) and 4.9 V (P0453, calibration 0x1EC72 / 0x1EC73); read 0 V.
    Held at 1.5 V [I].
  - **P0342 / P0343, the cam:** see "Where the cam's edges lie" above.
  - **P0351 (and P0352–P0358 later), the coils** (0x6CF1E): two 16-bit words of coil driver
    status read on the position chip's select after its tooth (0x787DA → 0xFFBF24 /
    0xFFBF26; bits 3–5 of 0xFFBF25 coil 1, bits 6–7 and 0xFFBF24 bit 0 coil 2, …), counted
    against calibration 0x16AE0. The position chip answered its tooth to those too.
  The drivers' and coils' words are answered 0, no fault [I: the bits are faults when set,
  as the tests read them; what the others mean is not known]. With that the idling board
  fails none of these tests in 45 s and the car reports no pending code for about 100 s.
  Then the PCM sets **P1810** (index 0xD7, the 4L60E's pressure switch assembly, a staged
  test at 0x53182): the car has no transmission behind the PCM. Still failing at idle but
  not set as pending in that time: P0462 (fuel level), P0522 (oil pressure), P0622 / P1637
  (generator), P0712 (transmission fluid temperature), P0748 (pressure control solenoid),
  P0856 (traction control input), P1626 (theft deterrent fuel enable), U1000.

**The transmission: a 4L80E the PCM shifts** (2026-12-17) [O from the firmware, emulated,
unless marked]. The calibration is an automatic's (0x1961E = 1, the 4L80E; 0 would be the
4L60E's tables). The board now has it behind the engine (`[sim.board.transmission]` in
`controllers/gm-pcm-p59.toml`, `transmissions/4l80e`, `vehicles/gm-2500-2004-lq4`;
`patina-re::drivetrain`):
  - **Gear and solenoids.** The gear byte 0xFF95DC (0 = 1st; 0xFFA3B8 a copy with 8 = P/N,
    9 = R) picks the solenoid states from a table by transmission type: 0x216C for type 1
    ([A, B] = [1,0] [0,0] [0,1] [1,1] for 1st–4th), 0x2164 for type 0 (the 4L60E's on/on,
    off/on, off/off, on/off) (0x541C8–0x54222). A = output 0x24 (port E bit 2, 0xFFFA11),
    B = output 0x26 (port E bit 3), through the output API 0x1122. The forward ratios are the
    calibration's (0x1B23C… in 1/4096: 2.482, 1.482, 1.000, 0.750), reverse the word beside
    them (2.077) [meaning I]. The solenoids also switch in P (2nd's at boot), to no effect.
  - **Range switch.** Four inputs on the CS2 chip's 0xFFD000, bits 7–4, active low, copied to
    0xFFBF30 (0x81C82) and decoded at 0x83A8A–0x83BDE through table 0x8A730 into 0xFFA3FF,
    debounced into the range 0xFFA3AF (6 P, 4 R, 5 N, 3 D, 2 third, 1 second, 0 first, from
    the PRNDL bits at 0x43926). Levels for P R N D 3 2 1: 0x60, 0xC0, 0x50, 0x90, 0x00,
    0xA0, 0x30. Beside it the pressure switches on the manual valve: three inputs on
    0xFFD002 bits 2–0 (0xFFBF31), decoded at 0x839D6 through 0x8A728 into a second range
    (0xFFA3B1) the PCM checks against (P 0x05, R 0x04, N 0x05 — the table has no N, the
    hydraulics read N as P [I] — D 0x01, 3 0x03, 2 0x07, 1 0x06; a bit low = switch closed).
    **The chip's inputs read as all low unless its 0xFFD006 bit 6 is set**: that bit is a
    status the PCM checks (0x21546: clear sets 0xFF803D bit 3 and test 0x80) and 0x81C82
    takes no input pins while it is clear; set, the switch decodes. Before that fix the PCM
    held P whatever the selector, and gave no in-gear idle air.
  - **Output speed:** TPU channel 4, its parameter word 0's low byte the edge count and word
    1 the last edge's time, read through 0x82046 (inputs 8 / 9) by 0x83DD0 and 0x848A8
    (vehicle speed 0xFFAEC0; PID 0D = that × 2 / 159 km/h). 40 pulses a turn (0x19632 =
    40 × 256). The reader scales the time by 20 / 29 into the ASIC's units (0x82376), so the
    channel's time base is the ASIC clock × 29 / 20: 96 kHz [D, from the ASIC clock, itself
    I]. TPU channel 5 (inputs 10 / 11) is the same kind of input on a 2.048 MHz base
    (×15 / 464), unused by this calibration.
  - **Input speed:** ASIC channel 5, frequency input 108 (channel = (input − 100) / 2 + 1;
    routine 0x79668 returns its four registers, 0xFFE042 / 0xFFE062 / 0xFFE082 / 0xFFE0E2 +
    2 × channel). 0x4B192 takes the edge count at 0xFFE08C and the last edge's time at
    0xFFE04C; 0x4ABB2 makes 0xFF95A6 = edges × 0x400000 / 0x196C8 × 0x24FF / 10 / time,
    0x196C8 = 7936 = 31 × 256 pulses a turn. 0xFF95B0 / 0xFF95B2 (input / output, filtered)
    give the PCM's measured ratio 0xFF95D4 (× 4096): it reads 2.50, 1.48, 1.00 in 1st–3rd.
    Unfed, **P0717** failed once the truck moved (0x52BE8: 0xFF95A6 below a limit while the
    output speed is above one).
  - **Converter clutch:** output 0x30, the ASIC's PWM channel 0 (period 0xFFE1B0, on time
    0xFFE030; called from 0x5C728 with the frequency from 0x196BA). The duty is taken as the
    clutch's apply [I]; the PCM ramps it from about 33 % to 99 % over 15 s once applied.
  - **Fluid temperature:** QADC channel 24 (8 bits into 0xFF9599, 0x54FDC), table 0x1B282
    taken as °C + 40 [I]; P0712 at 7 or less. Held at 1.97 V (about 80 °C) [I].
  - **Line pressure:** the force motor is output 0x8C (a driver PWM, period 0x50D); its effect
    is not modelled.
  The **oxygen sensors** had to be wired for any drive longer than 40 s: QADC channels 0, 1,
  2, 3 (B1S1, B2S1, B1S2, B2S2; result slots 34, 35, 29, 30), scaled by 0x819C2 into
  0xFF9F00 / 9F06 / 9F02 / 9F08 (PIDs 14 / 18 / 15 / 19 report that / 147 as V × 200, so
  the PCM takes the pin as 4.5 × the sensor: an amplifier on the board [I]; calibration
  0xFCA6 = 1 would copy B1S1 into B2S1). Unwired they read 0 V; when closed loop engaged
  (PID 03 = 2, about 41 s after start while driving) the PCM richened to λ 0.5 and the engine
  misfired out. Wired, closed loop holds.
  **A drive in D** (`tests/p59.rs`, pedal to 30 % over 3 s; the PCM reads 29.8 % throttle,
  PID 11): 1-2 at 16.3 mph, 2-3 at 27.0, 3-4 at 40.5 by the PCM's own speed, the converter
  clutch applying at 51.2 mph in 4th. The image's tables at that throttle — upshifts at
  0x1A15E (mph × 256, rows of 17 for 1-2 / 2-3 / 3-4), clutch apply at 0x1A944 (4th's row the
  third), the 17 columns read as 0–100 % throttle [I] — say 15.0, 25.4, 38.4 and 49.6: each
  shift a little later, as the shift delay and a speed scale 5 % apart allow. The PCM's
  speed reads 5 % under the model's (the model's 30.5 in tire vs what 0x1D450 = 47616 /
  0x1FEF0 = 2974 encode; not resolved). Fails no transmission test in 60 s (P0705/6, P0711/2,
  P0716/7, P0741/2, P0748, P0751–7, P1810); still failing then, none of them the
  transmission's: P0462, P0522, P0622, P1637, P0856, P1626, and the code-table entry 0xD000.
  Not modelled: hydraulics (line pressure, the pressure switches closing on it rather than
  on the selector), a manual low limiting the gear (the PCM's choice is taken), shift
  quality. The model engine stalls on a **step** of the pedal (a tip-in reads lean, then
  very rich) — a ramp over a few seconds drives; the cause is in the engine model's
  transient fuel, not the gearbox [I].

**Correction to "stalls on a step" above: four faults in the model, none in the PCM**
(2026-12-17) [O, emulated, unless marked]. Pedal 0 → 0.3 at once after a warm idle, in N: the
plate opens in ~0.1 s and the manifold fills from 24 to 97 kPa in ~0.3 s; the burns ran lean
(λ 1.7–3.3, misfires) for ~175 ms, then rich (λ 0.40–0.45, misfires) and the engine stalled or
limped. In D a 50 % or full step stalled. The PCM's own figures (its RAM read through the step)
showed where the model differed from what it assumes:

- **Injection timing.** The board read each reference's injector word and put the fuel into
  the port at once, for the cylinder's next cycle: a pulse computed before the step fed the
  first burns after it, a cycle late. The outputs now take an `injection_btdc` (the end of
  injection, 370° before the cylinder's next top dead centre [I]: the P59's injection timing
  is not found) and read the word then.
- **The port film's vapour.** `Engine::inject` brought the film up to date and dropped what
  had come off since the last burn; with injection half a cycle after the burn, ~7 mg a burn
  vanished at 1800 rpm full load. It now goes in with the next charge (generic engine model).
- **The film by load** [D]. The PCM's wall-film model (transient fuel 0x31060: the share of an
  injection that wets the wall 0xFFA14A and the share of the film that leaves each cycle
  0xFFA148, both in 1/2048) read X 0.08 and τ about 0.09 s at idle (24 kPa), X 0.17 / τ 0.15 s
  at 56 kPa, 0.23 / 0.18 s at 78 kPa, 0.24 / 0.2–0.3 s from 87 kPa up; the model's warm film
  was X 0.15 / τ 0.3 s at any load. `engines/lq4` now has the warm film at full load (X 0.24,
  τ 0.25 s) and `fuel_film_map` (by manifold pressure) for the rest. The PCM adds a kick on a
  rise of its fuel (0xFFA17A from 0xFFA146, the rise per event, × 0xFFA178 / 2048) on top of
  the film's share.
- **Volumetric efficiency by load** [D]. The PCM's speed-density air (0x79BA2) is 0xFFA0CC =
  VE × 0xFFA0D0 / 0xFFA0F6, VE from the table at 0x8442 (rows by 0xFFA0D0 − 0x300, high byte:
  15–105 kPa by 5, 0xFFA0D0 about 51.4 a kPa; columns by engine speed 0xFFA562, (x − 0x800) /
  2048: 400–8000 rpm by 400; routine 0x16D6), then × 0xFFA0CE into 0xFFA0D2, the
  air the blend leans on. 0xFFA0CE is a correction learned from the MAF (0x7A568: the ratio
  0xFFA0CA / 0xFFA0CC × 2048, filtered by cal 0x8916 = 10/256, held within cal 0x8918–0x891A =
  0.5–1.5, while 0xFFA0D0 ≥ cal 0x88FA). The table puts idle (650 rpm, 32 kPa) at 0.72 of full
  load at the same speed; the model's one figure (0.74) did not, so the PCM learned 1.32 at
  idle and then took a full manifold for a third more air than came in: 0xFFA0E6 read 3417
  against the model's 651 mg (4.0 a mg). The correction "0.82 of the model's air" above
  compared 0xFFA0D0, which is before the table, and still holds for it. `engines/lq4` has
  `volumetric_map` = that table × 0.74 / 10600 (0xFFA0F6 read 10600 with the intake at 25 °C)
  up to 6400 rpm; 0xFFA0CE then learns 2073 (1.01) at idle and stays near it at full load.
  Idle in N rises to about 30 kPa (was 24), in D to 41 kPa.
- **The injector** [D]. The pulse words (0xFFB0E8 → 0xFFE000 + 2n) are the PCM's fuel alone:
  0x347DC = fuel × 0xFC9 / 2 / 0xFFB0EC (395), through 0x34550 (a small-pulse adder,
  table 0xE9C8 below cal 0xE9C6 = 258 ticks; a minimum, 0xEA4E; a maximum 0xFFB270). The
  opening time for the supply is a word of its own: 0xF1C looks up table 0xE2E0 (34-byte rows by
  ignition volts 0xFFB4A2, (2 × x − 0x900) high byte: 4.5 V + 0.5 V a row; columns by 0xFFAEF2)
  less table 0xE2BE (zeros here) into 0xFFB26E and writes it to the ASIC at 0xFFE0B2 [O]; the
  ASIC adds it to each pulse [I]. At 13.95 V it is 4 ticks (0.06 ms); at 10 V 29, at 6 V 133.
  The PCM's pulse ran 4.2 ms for 14.35 mg at idle and 14.0 ms for 47.1 mg at full load (its
  fuel at its commanded mixture): 3.4 mg a ms through zero. The model's 4.2 g/s with 0.5 ms
  opening (fitted to idle) burned 7.6 % richer than commanded at idle and 18 % at full load.
  The board now adds 0xFFE0B2 (`injector_offset`), and `engines/lq4` has the flow 3.4 g/s and
  the PCM's offset table as its opening time.

With these, from a warm idle (pedal at once, 3 s): in N, 15 % and 30 % never drop below the
idle speed and do not misfire; 50 % and full rev to the PCM's neutral speed limit, where its
throttle and fuel cuts misfire (the limiter, not the step). In D, 15 % and 30 % do not misfire;
50 % and full dip to about 530 rpm with two lean burns (the manifold filling faster than the
fuel follows) and pull away at 25 mph in 4 s. The drive test now steps to 30 %, with up to
three misfires in its first second and none after; the shifts read 15.6, 26.8 and 40.5 mph
(the tables say 15.0, 25.4 and 38.4). Still: spark at full load below 600 rpm reads −3 to
−10° (not checked against the PCM's tables).

**The spark at full load below 600 rpm is the PCM's own calibration** (2026-12-17) [O,
emulated; the image's tables [O]]. The note above left the −3 to −10° of a full step in D
unchecked. The PCM's advance, in 4096 per 90° (45.5 a degree):

- **The sum** (0x3A96C): 0xFF98BE = 0xFF983A + 0xFF983E + 0xFF9842 + 0xFF9890 + 0xFF988A −
  max(0xFF983C, 0xFF989E) + 0xFF9888 + 0xFF98BC + 0xFF9846 + 0xFF9400 − 0xFF9D30 + 0xFF9D34; a
  selection after it (0x3A9B6–0x3AC4C, ramps toward or away from an alternate value 0xFF9880)
  gives 0xFF987C, and 0x3AD24–0x3AEF8 limits its rate (table 0x130D6 by engine speed) into
  **0xFF9848**, the advance the output routine 0x3BAB2 is called with (0x29C14).
- **Base spark 0xFF983A** (0x39F12): running, the high-octane table **0x10890**, blended toward
  the low-octane table 0x10E3A by (0x1000 − 0x82DA) × 0xFF989A (0 here: no knock). Both are
  29 × 25 words (routine 0x26994): rows by air per cylinder (0xFFAEDC; 0.08 g + 0.04 g a
  row), columns by engine speed (0xFFAEDA; 400 rpm + 200 a column). At 0.64 g the high-octane
  table reads −8.1° at 400 rpm, −3.0° at 600, 1.5° at 800 and 5.6° at 1000; from 0.80 g up,
  2.7° flat from 1000 to 1800 rpm. The tables 0x1244C and 0x1215A (13 columns of 400 rpm)
  serve the other branches (by range and mode flags, not traced).
- **Correction (2026-12-17), the spark tables' columns** [O: the image's own code, run by
  `decode_lookup`]: "400 rpm + 200 a column" above holds to column 10 only. 0xFFAEDA is
  written at 0x7DF46 (routine 0x7DE52) from engine speed 0xFFA562: (x − 0x800) / 4 up to
  0x3000, then (x − 0x3000) / 8 + 0xA00, held at 0x1800. At 5.12 a rpm: 400 rpm + 200 a column
  to 2400 rpm (column 10), then 400 rpm a column to 8000 rpm (column 24). The rows agree with
  the entry above: 0xFFAEDC (0x7A436) from air per cylinder 0xFFA0CA, about 327.6 a row from
  657, held at 0x1C00 (row 28).
- **Through a full step in D** (idle 665 rpm → the converter's stall near 1780): idle 16°
  base + 12.4° idle term (0xFF9846, gone off idle) = 29°; then the base −1.3° at 690 rpm and
  0.65 g, −4.9° at 540 rpm (the table gives −4.6°), back to 0° by 800 rpm and 16° by 1700.
  **0xFF9D34** (writers 0x3C060–0x3C15A) adds −2.5° for about 0.35 s after the step, then
  fades out over 0.2 s: a tip-in retard [I: its trigger not traced].
- So the model engine fires what the PCM commands, a burn late; the PCM's air estimate (the
  tables' row) agrees with the model's air since the volumetric-efficiency correction above.
  The model's torque at that advance is the generic `mbt_advance` (28°) curve [I], so it
  may overstate how much torque a lugging engine loses at −5°: the real MBT at 500 rpm and
  full load is unknown here.

**The P59's injection timing** (2026-12-17) [O from the firmware unless marked]. The pedal-step
entry above took the end of injection as 370° before top dead centre [I], the P59's own not
found. It is set by routine 0x32678 (called from 0x2ADDA) and written by 0x7989E:

- **The angle** (d0): cranking (0xFFAD23 ≠ 3), table **0xE27C** by coolant (0xFFADB0, index
  (x + 0x400) × 5 / 6): 653 up to about 20 °C, 909, 1165, then 1421 from about 68 °C; running
  cold, table **0xE712** (896 at −40 °C rising to 1421 from about 80 °C; cal byte 0xE70F
  selects it); once warm and running a while, the constant **0xE710 = 1421** (a switch with
  counts 0xFFB27A / 0xFFB27B against cal 0xE70E, on 0xFFB292 against 0xE708 / 0xE70A and the
  coolant against 0xE704 / 0xE706; flag 0xFFB27C). A second angle (d1) is cal 0xE27A or table
  0xE29C (1421 throughout).
- **To the ASIC**, inside a latch (0xFFE0D6 bit 13 set, then cleared): d0's whole part to
  **0xFFE01E** and its low byte (1/256) to **0xFFE03E**; d1's to 0xFFE01C / 0xFFE03C. On the
  emulated board they read 0x05 / 0x8D from key-on (1421), unchanged at a warm idle.
- **The boundary** (0x327CA): cal 0xE276 = 0x0680; 0xFFE1E6 = (cylinders − 6 + 0xFFAC47) mod
  cylinders (7 here, 0xFFAC47 = 5) and 0xFFE0C2 = 0x0080: the reference count the ASIC's
  injection schedule is phased by, and half a period [I].
- **Units** [W]: the community XDF for this OS names 0xE27C "End of Injection Timing Vs.
  Coolant Temp." and 0xE29C its "Trim Pulse" version, in "Lo Res Periods" (x / 256), and
  0xE276 "Fuel Injection Boundary (Lo Res Periods)". A low-resolution period is a cylinder's
  share of the cycle, 90° on the V8 [I]. Read as degrees before top dead centre [I: the ASIC
  is not modelled, so where it counts from is not observed]: warm 1421 → 500° (closed-valve
  injection, ending well before the intake valve opens), cold running 896 → 315° and cold
  cranking 653 → 230° (into the open intake valve), a usual arrangement.
- **In the model**: `gm-pcm-p59`'s outputs read the angle from 0xFFE01E / 0xFFE03E
  (`injection_end`, 90° a unit), 500° until the PCM first writes it. With 500° instead of
  370° a full step in D dips to about 430 rpm with three lean misfires (was 530 and two:
  each pulse is fixed further ahead) and still pulls away at 26 mph in 4 s.

### 2d. VK56VD ECM (11LS2E) and RE7R01B TCM, on a 2011 QX56 [O unless marked]

Added 2026-12-18. One bench session on a stock 2011 Infiniti QX56 (VK56VD, RE7R01B 7AT): a
CANable 2.0 on its stock firmware (`slcan:…?mode=normal`), HS-CAN 500 kbit/s, key on, engine
stopped; nothing erased or written. Raw logs, transcripts and the image are in
`projects/vk56vd-re7r01b/` (`captures/`, `images/`); its `FINDINGS.md` has the detail.

The bus, key on:
- 48 CAN ids, all 11-bit. 0x160 / 0x174 / 0x176 / 0x177 / 0x180 / 0x182 / 0x1F9 at ~10 ms and
  0x560 at 100 ms, with rolling counters, the pedal and its complement, equal demand torque in
  0x160 and 0x180: the 5AT's message set (`nissan-legacy-pt`), as far as a standing vehicle
  shows. 0x177 is 8 bytes (6 on the AllDogs Frontier, §2), 0x160 is 7.
- 0x174 B3 = `AA` with the selector in park: target and engaged gear nibbles both 0xA. Neutral
  and reverse codes not yet seen.
- 0x560 is 3 bytes: B0 = `2B` (−7 °C as °C + 50 [I]; not checked against a thermometer), then
  a page and its byte. Pages 0x10–0x15 spell the TCM's calibration id `GH0572`, 0x16–0x17 its
  CVN `02DB`, 0x70–0x73 are 00.
- With the engine stopped, 0x160 / 0x180 decode through `nissan-legacy-pt` as 234 N·m demanded
  and 201.5 N·m actual [I: the scaling or its offset is not right for this ECM].
- Not yet seen: shaft speeds, forward gear codes, the torque-cut exchange (engine off).

Modules, OBD mode 09:
- ECM `7E0` / `7E8`: calibration ids `11LS2E`, `GH0572`, `V1LA1A`; CVNs `1014680A`,
  `000002DB`; name `ECM-EngineControl`. `11LS2E` is the ECM's own software [I]; `V1LA1A` is
  probably the VVEL valve-lift module [I].
- TCM `7E1` / `7E9`: answers, but refuses mode 09 (`7F 09 11`).

The ECM:
- Reads with the Armada ECM's boot-loader read unchanged: sessions `10 C0` then `10 FB`, then
  `23` with a 4-byte address and 2-byte length on `7E0` / `7E8`. No security access. Read in
  full, 4 KB at a time, each piece's end re-read and matched (`patina flash memory --out`).
- Image 0x180000 bytes, SHA-256
  `40fc34f72bbc1cfd6c4d790a5931500747fe38fcb0c202f1fd4a217d61673ad3`. Reset vectors at 0x0:
  start 0x00002614, stack 0xFFFF7FFC, stored twice (the 9GC4B's start is 0x00002470).
- `SH705927N` at 0x50D2 and 0x27786 (the 9GC4B: `SH705828`), `LOADER80` at 0x50B4, `11LS2E` at
  0x8204. A Renesas SH7059, 1.5 MB flash at 0x0–0x17FFFF [I].
- Checksums, all four holding, the same kinds and places as the 9GC4B's: sum32 + xor32 over
  0x2040C–0x22B98 stored at 0x20404 / 0x20408; sum32 + xor32 over 0x8204–0x180000 leaving out
  the word at 0x20000 and the stored pair, at 0x993C (sum) / 0x992C (xor); sum16 over
  0x8202–0x1FFFF stored at 0x8200; sum16 over 0x20002–0x17FFFF stored at 0x20000. The boot area
  0x0–0x81FF is covered by none.
- Program to ~0x15CB00, blank FF after, but for the boot start magic `4E4855F9` at 0x17FF84 (as
  on the 9GC4B).

The 11LS2E in Patina's emulator (2026-12-18, projects/vk56vd-re7r01b/BRING-UP.md) [O, simulator
unless marked]:
- It runs on the SH7058's model with the 9GC4B's board (`check_board`): no reset in a minute,
  the board watchdog fed every 2.05 ms (median), the application waiting for the key on port L
  bit 4 (0xFFFFF75E) as the 9GC4B does.
- It sends 0x160, 0x180, 0x182, 0x1F9 every 10.24 ms and 0x551, 0x580, 0x6E2 every 102.4 ms on
  HCAN1, with the lengths the truck's bus shows; the truck: 10.24 / 102.43 ms [O, capture].
  Bytes held constant in both but different: 0x1F9 byte 1 (0x20 emulated, 0x00 on the truck)
  and 0x580 byte 4 (0x36, 0x37); 0x160 bytes 4 and 6 differ by a bit each. It also sends
  0x22B on HCAN0 and 0x512 a few times, neither on the truck's diagnostic bus.
- Through the 9GC4B's wiring it reads the crank: `01 0C` while cranking gives 212 rpm against
  the model's 220, so its crank wheel (36-1-1) and input (ATU0 capture A) are the 9GC4B's [O].
  Nothing fires with the VK56DE's other wheels and outputs.
- On that board it reports P0605 (×3), P2128, P2138, P0643, P1606 stored, P0075, P0081, P0603
  pending, and U0101 without the TCU's messages: each a lead to where its board differs from
  the 9GC4B's [I].
- Fault records [O]: 392 of 3 bytes at 0xFFFEF924 (walked at 0x46C3E); record n's code is
  bytes 2–3 of entry n of the 12-byte table at 0x1E1E0 (record 0 P0500, as the 9GC4B's). Every
  code mode 03 / 07 reports is a record so set, in record order. Report routines: 0xDB724 (the
  counterpart of the 9GC4B's 0x88960: record in r4, −1 skipped, a few redirected) calling
  0xF0CFA, which sets byte 1 bit 4. Report sites: P0075 (54) 0xF547A, P0081 (55) 0xF549E,
  P0603 (137) 0xF3232, P0605 (94) 0xF7188, (144) 0xF6966, (154) 0xF5C46 / 0xF5C6C, P2128
  (242) 0x1168A0 / 0x116B0A, U1001 (93) 0xF7946, U1003 (106) 0xF7A3C, P1564 (150) 0xF5AC4;
  by tail call (`jmp`): P2138 (244) 0x116A22, P0643 (247) 0x12C2B6, P1606 (311) 0x108A86, P1610
  (42) 0x139B7C / 0x139C16; P1612 (44) 0x139B4A / 0x139BE4, P0605 (142) 0x12E110 / 0x12E318,
  P0461 (72) 0x11DC78. 102 of the 496 calls into 0xDB724 are tail calls.
- Its sensor inputs differ from the 9GC4B's: on the 9GC4B's wiring, key on, pedal released, it
  reads pedal D about 0 V, pedal E full scale, both throttle sensors 0xE3 at rest and coolant
  −20 °C (the model at 88 °C); only the supply (12.24 V) reads right [O, simulator].
- RAM test (one variant seen): 0xAAAAAAAA stored at 0xF2768, 0x55555555 at 0xF2770, restored
  at 0xF27A8 [O].
- Its board's analog multiplexers (2026-12-19) [O, simulator]: the same select as the 9GC4B's
  (0xFFFFF74E bits 15–13, stepped through all eight), stepped by 0x33A40 every 1 ms and left at
  0 between calls, but in front of AN0, AN1, AN12, AN13 and AN23 (the 9GC4B's: AN3, AN15). Before
  each step it reads AN12 and AN1 at every position, AN0 at 1–7, AN13 at 0 and 2–4, AN23 at 1,
  4 and 7 (`sim_probe` reads of the A/D results with writes of the select). Nothing reads AN3,
  AN7, AN8, AN18 or AN24–31. So the 9GC4B's AN0 and AN13 loop-backs are not this board's.
- Its sensor inputs, by `map_analog_inputs` on that board, key on (PIDs answering) [O,
  simulator]: coolant (05) AN0 at position 4 and intake air (0F) AN1 at position 5, both 89 °C
  at 1 V, 56 at 2, 32 at 3 (the 9GC4B's conversion); rear O2 bank 1 / 2 (15 / 19) AN0 at
  positions 5 / 6, the input's volts; pedal D / E (49 / 4A) AN5 / AN21, 0 % to 0.98 / 0.49 V,
  25 / 49.6 % a volt; throttle A (11) AN19 rising, 0 % to 0.6 V, and B (47, with 45) AN6
  falling, 0 % from 4.45 V; air/fuel bank 1 / 2 (24 / 28) AN10 / AN22, lambda 0.885 / 0.854 at
  1 V with the 9GC4B's reference presets; supply (42) AN12 at position 2, 8.16 V a volt in a
  byte of 0.08 V (wrapping at 20.4 V); manifold pressure (0B) AN13 at position 2, 22.35 kPa a
  volt from 1.8 (the VK56DE's ECM has none); air flow (10) AN15: 5.31 g/s at 1 V, 15.3 at 1.5,
  116.07 at 3, 279.77 at 4 (the 9GC4B: 11.2 g/s at 1.5 V). Read but followed by no PID: AN2,
  AN4, AN9, AN11, AN14, AN16, AN17, AN20, AN23 and the other positions. Wired so
  (nissan-ecm-vk56vd-qx56-2011), it reads coolant, intake, manifold, throttle, pedal, supply and
  baro as the engine model has them; P2128 / P2138 no longer set, P2103 (record 256, throttle
  motor relay) does: its read-back is not on AN13 here.

The 11LS2E starting and idling in the virtual car (2026-12-19, nissan-qx56-2011) [O, simulator
unless marked]:
- Its fuel rail's pressure is read on AN11 (copied to 0xFFFEBCA0 at 0x342C2, scaled at 0x551FA:
  (counts − 102) × 103, zero at 0.5 V). At idle 0xFFFE8034 held 18746: 4.69 MPa at 0.25 kPa a
  unit [I: the unit], the rail model's 4.6. It meters its injector pulse with the rail's pressure (1.8 times
  as long at 2.6 MPa as at 9 MPa). Idle pulse about 460 counts, 0.74 ms.
- Its start signal is port F72C bit 4, high while the starter turns [I: from its use]. 0x4DC48
  copies it, inverted, into 0xFFFED2CB bit 7. The start check at 0x4DEA6 sets 0xFFFE9FAE bit 3
  while it is high, or while 0xFFFE81E8 is 100 or less (only in the first few hundred ms after a
  reset). From that bit, 0x4E494 sets 0xFFFED2D6 bit 4 (start seen; cal 0x8B95 bit 7 clear).
- Its air model: 0xFFFEA320 integrates the air flow meter's inflow (0xFFFEC2D8, from the meter
  at 0xFFFEC2C0, written at 0x50F30) less the cylinders' outflow (0xFFFEA330, written at
  0x51E46) about every 2 ms (0x51852). 0xFFFEA31C, the cylinder-air estimate, is A320 × D16A
  scaled (0x51B2C); D16A is a speed factor from float code at 0x72A2A (286 cranking, 82 at
  idle). Base fuel 0xFFFEC660 (written at 0x53516) follows A31C. At key-on the model fills to
  about 66200 (a full manifold) within 0.5 s, then settles near 46700 by 1.5 s.
- 0xFFFED2CB bit 4 makes the model ignore the meter: 0x50E8A zeroes the inflow while it is set.
  It is set at initialisation (0x3FB12) and by 0x51266 while the engine stands (A608 = 0 and
  timer D728, cal 0x8A42, run out) or when timer D624 (cal 0x8CBD) runs out. 0x5130E clears it
  only while D2D6 bit 4 is set. Without the start signal a crank after key-on was never taken
  for a start: the meter stayed ignored, the engine fired, ran lean on the model's decaying
  estimate and stalled.
- Cranked 1 s after key-on it stalled lean; cranked at 1.5 s or later it started. The
  electronic throttle finishes a key-on check about 1.3–1.5 s after key-on (its plate moves
  from 0.062 to 0.045). Why the earlier crank fails is not traced. `sim_open` now waits 2 s
  of key-on before it starts the engine.
- Its private CAN to the VVEL module (HCAN0): it sends 0x22B and receives 0x22A, 0x22C, 0x22D,
  0x230, 0x231 and 0x232. On HCAN1 it receives 0x245, 0x176, 0x560, 0x177, 0x174, 0x355, 0x342,
  0x54C, 0x5C5, 0x280, 0x625, 0x351, 0x35D, 0x215, 0x354, 0x1A5, 0x292 and 0x620, besides
  0x7DF / 0x7E0 (`sim_read` mailboxes). The receive routine near 0x142218 copies each message
  into a record at 0xFFFEC94A + 10 × mailbox (two status bytes, then the data). Replaying the
  seven the Armada's sets lack (0x355, 0x54C, 0x5C5, 0x351, 0x215, 0x292, 0x620) as zeros, U1001
  no longer sets. Their senders and contents are not decoded.
- With the start signal wired, `sim_open`'s start (key on 2 s, then crank): it catches within
  about 2 s and idles at about 710 rpm, λ 1.01, in closed loop (01 03 = 02 02), with no misfire
  over 90 s. Short-term trims are −3 % and +4 %, long-term 0. The plant's injector flow was
  refitted to 15.5 g/s at the rated rail pressure to get there [I]. Before, at 28 g/s, the
  over-delivering injectors had masked the ignored meter, and idle ran at λ 0.8 with −25 % trim.
- Still reported after 90 s: P1606 stored; P0075, P0081, P062B and P0603 pending (devices not
  yet modelled).

The 11LS2E's partners and valve timing (2026-12-19, nissan-qx56-2011) [O, simulator unless
marked]; with these, a minute of idle stores no code and leaves only P0603 pending:
- P0075 / P0081: its intake valve timing solenoids are read back on port J bits 6 / 7 (low
  while on; 0x4DD6E copies them to 0xFFFEA5C9 bits 0 / 1), not bits 9 / 8 as the 9GC4B's board
  had it (correction). The check (0xF4DCC, per bank) counts while a solenoid is commanded off
  (0xFFFEBB95) but reads on, or fully on (0xFFFEBB94) but reads off; 100 counts (cal 0x8B4E)
  set P0075 / P0081 (records 54 / 55).
- P062B: its two direct-injector driver chips sit on SCI3, selected by 0xFFFFF74E bits 2 / 3.
  The table at 0x286EC sends each 0x3F and 0x2F; 0x5DB9C checks even parity and keeps each
  reply, which answers the command before (0x2F's lands in 0xFFFECFBC / BE, 0x3F's in
  0xFFFECFC0 / C2). 0xFF (nothing answering) sets P062B (records 86, 361); low-bit fault codes
  set P062B (85, 87) or an injector's circuit code (0x03 in 0xFFFECFC0 gave P0201 and P0208).
  Replies 0x03 to 0x2F and 0x00 to 0x3F pass every check [I: what the real chips answer].
- P1606: the ECM checks its VVEL module by challenge and response. It sends a challenge in
  0x22B byte 6 (0xFFFED027, 0x55 first); 0x22A's byte 6 lands in 0xFFFECFD4 (receive
  0x147374), compared at 0x108AC8 with 0xFFFECFEF (the challenge's complement, 0xAA first); on a
  match both flip, and 50 checks without one (0xFFFED7CA) set P1606 (record 311). The module
  answering the complement clears it; holding the answer at 0 mid-idle stopped the engine
  within 2 s.
- VVEL lift: 0x22B bytes 0-1 carry twice the float at 0xFFFF1A3C (rate limiters 0x6E5EE /
  0x6E66E, stored at 0x6DCE6), at most 0x1387: 0x025D stopped, 0x20A9 then 0 cranking, about
  0x0510 at a warm idle, 0x1387 at once with the pedal. 0x22A bytes 0-1 / 2-3 go to 0xFFFECE84
  / 86 and on to 0xFFFEA62A / 2C (0x146B2C), the module's lift reached [I: which bank]. The
  target is picked by a mode, 0xFFFEA6F2 (1-15, written at 0x68A88; 0x6F6D0 switches among
  candidates at 0xFFFF19BC-19F4): 2 cranking, 5 running, 6 / 1 stopped. Mode 7 asks for 0, and
  the output then ramps to its clamp (0x1387). That 0x1387 is full lift is [I].
- Valve timing: at each crank gap (every 180° of crank, 0x37934) it clears its cam edge counts
  (0xFFFE851F TI4B, 0xFFFE8520 TI4A). On the first cam edge after it (0x38086) it measures the
  crank angle from its reference tooth (cal 0x83D2) in 1/512° into 0xFFFE9D3A (TI4B) /
  0xFFFE9D3C (TI4A), each shifted into a history. P0011 / P0021 (records 228 / 229, 0x10025E)
  compare the high byte with cal 0x8326 (200: 100° of crank) and fail beyond cal 0x8934 /
  0x8706 (26). With the simulated cam wheels at 45° / 135° of cam it read 0x31 (25°): P0011 /
  P0021 were stored at 14 s, the VVEL mode went from 5 to 7, the lift target ran to its clamp,
  manifold pressure fell to 17-22 kPa, the ECM's air model (0xFFFEA31C) swung against the
  meter about every 0.5 s and the idle stalled near 28 s. Moving one edge moved only its
  window's reading, so every window's first edge must sit 100° after the reference: the wheels
  at 82.5° / 172.5° (37.5° of cam later) read 0xC8 everywhere, the mode stays 5, the lift
  target about 0x050D, and the engine idles at 710 rpm, λ 1.01, through a pedal blip and back.
  Where the real wheels' teeth are is not known [I].
- With the timing read right the ECM fuels its start for more air: after the first fires the
  plant's air per cylinder fell 60 % in 0.2 s while the ECM's model fell 35 %, λ reached 0.4
  and the engine died. The plant's manifold, 4 L [I], was refitted to 8 L [I]; it stumbles once
  (about 400 rpm) and runs.
- Driven in its virtual car (2026-12-19), [O, simulator] unless marked:
  - Its fuel quantity is 0xFFFE803C (base fuel 0xFFFEC660 = its air model × 0.7625, times
    0xFFFED1FC, 10000 = 1.0, plus transient terms 0xFFFE80A0, 0xFFFE9880, 0xFFFE9E80; routine
    0x5320C, every 2 ms). Its injector pulse, per cylinder, is 0xFFFE8D88 + 4 × cylinder
    (bank copies 0xFFFE8DA8, 0xFFFE8DCC, 0xFFFE8DEC), written at 0x96740 every 10 ms in counts
    of the ATU's channel 8 one-shots (1.587 µs each). Routine 0x3C03C loads it into the one-shot
    counter DCNT8A-H (0xFFFFF640 + 2 × cylinder; cylinder 1's store at 0x3C21E). The pulse is
    about 2.83e-4 × the quantity / √(rail MPa) ms, offset about 0 [D: a fit over idle and coast].
  - A computed pulse below a minimum is raised to it, and 0xFFFED3AD bit 4 set (0x964D0-0x964E8).
    The minimum is a value in the routine's frame (@(48,r15)), 396 counts here; where it comes
    from is not traced. The one-shot then gets 370 counts (0.587 ms): 0x3C0DE adds the signed
    0xFFFE8FE0. Cal 0x9944 (388) is a limit of another check of the pulses (routine 0x1353CC),
    not this one. Coasting closed-throttle in 7th at 1300 rpm its computed pulse is about
    270 counts, so it runs on the minimum at λ 0.93 and does not cut fuel [O]; why not is not
    traced [I: a condition not met, perhaps one the TCU sends].
  - A stop after that coast: the converter unlocks, rpm falls to about 800 and its idle control
    opens the throttle. The minimum holds until the computed pulse passes it. With the plant's
    manifold at 8 L [I] its air rose 50 % while the ECM's model (0xFFFEA31C) rose 30 %: λ passed
    1.6 and the engine stalled. Lifting off full pedal at 3000 rpm its model fell with a time
    constant of about 160 ms against the plant's 85 ms: λ 0.54, misfires for 0.25 s. The plant's
    manifold refitted to 16 L [I] follows its model through both, and it drives: away from rest
    through seven gears, full pedal to 110 km/h, a coast and a hard stop (brake 0.5), no misfire,
    no stored code. A full stop (brake 1.0) dips to about 310 rpm (2 misfires) with the gearbox
    model still in 6th at 33 km/h, its downshifts [I] slower than the deceleration.
  - P0088 (rail pressure high) is pending by 50 s of gentle driving, and P0087 (low) after the
    full-pedal run: the plant's rail follows a table by rpm [I], not the ECM's pump command.
- Its high-pressure fuel pump (2026-12-19) [O, simulator unless marked]:
  - The pump's solenoid is port A bit 12 (0xFFFFF726, with 0xFFFFF778 bit 15). A timer compare's
    interrupt (0xD71CE; at once from 0xD717A when 0xFFFE8308 is 1) makes the pin a port output
    (PACRH 0xFFFFF722 bit 8 cleared, PAIOR 0xFFFFF720 bit 12 set) and drives it high, unless
    0xFFFE9FEF bit 0 is set. It sets the next compare (0xFFFFF506) 2 × 0xFFFE8F96 less
    (0xFFFE9F04 × 0xFFFFF4E8) >> 15 counts later; that compare's handler (0xD7328) drives it low.
    Twice a crank turn, so the pump's cam has four lobes [D].
  - 0xFFFE8F96 is a table by battery voltage (0xFFFE8158, axis 0x16FB2, routine 0xD7D28): 312
    in every run. 0xFFFE9F04 is a table (0xFBA4) by 0xFFFE822A and battery voltage, the duty of
    a PWM whose period is 0xFFFFF4E8 (78) and whose duty register is 0xFFFFF4E2.
  - The energize angle is 0xFFFE8BF8 (0.1°, copied from 0xFFFE8BFA at 0xD7084), split into crank
    teeth (÷ 100) and a remainder timed by the tooth period (0xD767A). 0xFFFE8BFA is table
    0x104A4 by 0xFFFE822A and battery voltage (0xD7CB4), less 10 × cal 0x83EC when 0xFFFEA05C
    bit 7 is set: 850 at 128, 470 from 1280.
  - 0xFFFE822A is 0xFFFE8226 / 64, and 0xFFFE8226 is engine speed × about 20.4 (copied with
    0xFFFE8200-827F by a block copy, 0x22800): 233 at 730 rpm, 820 at 2550, 982 at 3070, the
    same at full load and in a coast. So the energize angle is set by engine speed and battery
    voltage only [O]. Read as a rail pressure target (0.25 kPa units) it was mistaken for one
    (correction: it is engine speed).
  - The ECM meters the delivery all the same: with the plant's stroke halved it let go of the
    solenoid about 10° earlier at idle (57° into the plunger's rise instead of 67°) and held the
    rail at the same 3.1 MPa, the delivery per stroke about 30 mm³ both ways. Where it decides
    the release is not found: the compare's delay was 562 counts in both runs.
  - Its sense: unpowered, the pump delivers. With the opposite sense (energized = delivering)
    the ECM never drove the pin with the rail at the feed pressure, and set P0087 and P0090.
  - It reads the rail on AN11 into 0xFFFE8038 (0.25 kPa a count, saturating at 0xFFFF:
    16.38 MPa; 0x55226), filtered into 0xFFFE8034 (0x5535E). Its codes: P0088 record 363, P0087
    364, P0193 365, P0090 63.
  - With the plant's pump placed so the pulse begins on a plunger's way down and lets go in its
    rise (`bdc` 66 [I]), the ECM holds the rail at about 3 MPa at idle, 3.2 at light load, 8-10
    in a cruise and 12 at full pedal, and low in a coast. The 78 s drive leaves only P0603
    pending: no P0087, P0088, P0090 or P0193. The coast's λ 0.5-0.6 with the rail at its relief
    valve (20 MPa) is gone too: the injectors flow by the rail's pressure.
- P0603 (record 137, 0xF3230) still pending: the session's keep-alive memory starts blank
  [I: not traced further].

The TCM (RE7R01B; Jatco JR711E [W]):
- Hardware Hitachi `ETC94-110N` [W: a parts seller, maktrans.net].
- Enters diagnostic sessions 81, 85, 86 (86 only from 85) and C0 (only as the first request
  after reset), mapped with `patina flash probe --module 7E9`.
- Refuses service `23` in every one: C0 code 12, 81 code 7F, 85 code 11, 86 code 7F. Tried
  4 / 3 / 2-byte addresses with 1 / 2-byte lengths, plain and with a UDS addressAndLengthFormat
  byte.
- So its image comes out another way: security access (27), an upload (34–37) or boot-loader
  entry [I]. None is found safely by probing the vehicle without a reference.
- Security access (service 27), probed read-only 2026-12-19 (seed requested, no key sent):
  offered in **session 85 alone** — `27 81` → `67 81` + a 4-byte seed (`8A C9 99 AE`, one
  sample); `27 01` there is code 12, and both are code 11 in sessions 81 / 86 / C0. No `33`,
  no delay. Transcript `projects/vk56vd-re7r01b/captures/tcm-security-1.txt`.
  [I] The `27 81` / session-85 / 4-byte-seed shape matches the NCS loader `ncs.rs` drives for the
  VK56DE ECM, so the TCM most likely speaks that loader. That loader takes any `27 82` key while
  its key slots are factory-erased and only punishes a wrong key once a slot is programmed;
  whether this TCM's are erased cannot be known without reading it, so a blind key is unsafe. Next
  is off-vehicle: prove an erased-slot unlock + the SH705x read kernel (`patina_re::sh::read_kernel`)
  in the emulator, or capture a commercial-tool trace.
- A 60 s power-on capture (`projects/vk56vd-re7r01b/captures/power-on-1.mf4`, 2026-12-19) shows
  no `27` at key-on, only a `10 81` → `50 81` session-enter burst on 71D–71F / 72D–72F.
- The NCS CAN loader's command surface and wrong-key behaviour, from running the VK56DE ECM's own
  loader (software 9GC4B) in the emulator, 2026-12-19 [O emulator] (examples
  `patina-virtual/examples/loader_sids.rs`, `loader_key.rs`):
  - **Unlocked**, the loader answers `34` / `34 80` (requestDownload) with `74 0A`, but rejects
    `36` (transferData), `37`, `BF` (RAM-jump check) and `23` (read memory) with `7F .. 11`
    service-not-supported. So it can only write flash its own way (`34 82`, §2c): it has **no
    transferData, no RAM-jump and no read over CAN**, so the npkern `34 80`→`36`→`37`→`BF`-jump
    kernel-upload chain is **not present**. That chain is the older K-line Nissan generation; this
    CAN-era loader is a different animal, and the CAN-era read is the ECM application's open `23`
    (§2d) — which the TCM omits.
  - **Wrong key**: with the key slots erased (FF, this image) the loader accepts *any* `27 82`
    key → `67 82`. With a slot poked to a non-FF value (programmed), the first wrong key returns
    `7F 27 35` (invalidKey); every further `27 81` / `27 82` then returns `7F 27 22`
    (conditionsNotCorrect) — security access latches off — while `10 85` still returns `50 85`. So
    a wrong key is a **volatile security-access lockout, not a brick**: the module stays live,
    nothing is written or erased, and (standard UDS) a key/power cycle clears it. The one unverified
    tail for the TCM is whether its Jatco firmware keeps a *non-volatile* attempt counter; the ECM
    loader shows none. This bounds the risk of a single `27 82` test, and is why the probe below
    caps at one key.
- One-shot unlock probe `patina flash unlock-probe <URI> --module <ID>` (added 2026-12-19):
  read-only by default (`10 85` → `27 81` seed, no key); with `--confirm one-key` it sends exactly
  one `27 82 00 00 00 00` and stops — if the slot is erased it unlocks and probes the loader's read
  services (`23` / `BD` / `34 80` / `BF`), if programmed it reports `35` and stops, never a second
  key, never a write. Verified end-to-end against the emulated 9GC4B over the bench wire. At-truck
  runbook: `projects/vk56vd-re7r01b/TCM-UNLOCK-PROBE-RUNBOOK.md`.
- [O] **The real TCM's key slots are PROGRAMMED.** One-shot run on the truck 2026-12-19
  (`flash unlock-probe --module 7E9 --confirm one-key`, COM3, key on / engine off / parked): `10 85`
  entered, `27 81` gave a 4-byte seed, and the single `27 82 00 00 00 00` key returned `7F 27 35`
  (invalidKey). The probe stopped after the one key. So the CAN unlock is not an erased-slot
  freebie: unlocking this loader needs the controller's real key, which cannot be computed without
  the ROM (the thing we are after) — the CAN-over-security-access read path is **closed** for this
  unit. The module is unharmed (per the emulator, `27` latches to `7F 27 22` until an ignition
  cycle). Transcript `captures/tcm-unlock-1.txt`. Remaining read avenues: a reference/commercial
  trace, an off-car read, or K-line if this TCM has it (likely not, being CAN-era).

## 3. Transmissions

| | RE5R05A 5AT | RE7R01A/B 7AT | Nissan 9AT | ZF 8HP45/70 |
|---|---|---|---|---|
| 1st | 3.827 [O] | ~4.887 (B) / 4.783 (A) [I] | 5.42 [W] | 4.714 [I] |
| Top | ~0.834 [O] | ~0.775 [I] | 0.60 [W] | 0.667 [I] |
| Spread | 4.6 | 6.3 | ~9.0 | 7.1 |
| Notes | stock Armada | TCU integrated in valve body [I]; cable shifter [I] | see §4 | AllDogs open-firmware project; see §3a (ratios corrected there) |

9AT full ratios [W]: 5.42 / 3.26 / 2.25 / 1.65 / 1.22 / 1.00 / 0.86 / 0.71 / 0.60.

## 3a. ZF 8HP Gen 1 TCU (Bosch, software 1034420267, Renesas SH7254R)

Source: AllDogs Offroad's `8hp-tcu-open` (github.com/alldogsoffroad, GPL-3.0; read-only here):
`docs/spec/NN-*.md` cited as "spec NN §x", `docs/reference/*.md` by name, the root
`1034420267_*.csv` by name. The unit is a Chrysler/Ram 8HP70 Gen 1 mechatronic. **Every fact in
this section is graded [W]**: Patina has no 8HP image and has verified none of it. The specs'
own grade follows in parentheses — (M) manual, (O) observed in the stock firmware or on their
bench, (I) inferred, (D) derived — and tells how solid the source itself is. Where a spec
corrected itself, the corrected claim is given. Calibration values quoted in the specs are
Bosch / ZF work product, quoted for structure only. Gen 2 (8HP50/75/95, 2019 on) is the same
SH-2A family with swapped B/D solenoids and changed ratios (spec 11 §1b, M); Gen 3 is
Infineon TriCore and out of scope.

**Correction to §3's table:** the 8HP45/70 ratios there are graded [I]; the ZF 8HP70 repair
manual gives 4.70 / 3.13 / 2.10 / 1.67 / 1.29 / 1.00 / 0.84 / 0.67, R −3.30 [W: spec 11 §1a,
(M)]; the Land Rover L320 manual 4.714 / 3.143 / 2.106 / 1.667 / 1.285 / 1.000 / 0.839 / 0.667,
R 3.317 [W: `8hp70-landrover-l320-overview.md`, (M)]. `defs/transmissions/zf-8hp70.toml` uses
the Land Rover figures.

### MCU and memory map
- **SH7254R, SH-2A big-endian with FPU**, the 2.5 MB flash variant [W: spec 01 §1, (M)].
  EXTAL = Pφ = 20 MHz, Iφ = 120 MHz (×6) [W: spec 05 §1.1–1.2, (D)/(O bench)].
- Code flash `0x0000_0000–0x0027_FFFF` (2.5 MB); user boot MAT 32 KB, a separate array that a
  code-flash read does not contain; data flash `0x8010_0000–0x8011_FFFF` (128 KB, 8 KB blocks:
  EEPROM records, chip id, variant bytes); RAM `0xFFF8_0000–0xFFF9_FFFF` (128 KB); peripheral
  I/O `0xFFFC_0000` up [W: spec 01 §1, (M)].
- Flash blocks [W: spec 06 §1–2, (O)]: `0x0–0xFFFF` boot data; `0x10000` bootloader (ID
  `bhjd0701`, entry `0x10644`); `0x20000` boot manager (`bjix2201`); **`0x40000–0x17FFFF`
  application** (`bhjc2222`); **`0x180000–0x1FFFFF` calibration**; `0x200000–0x27FFFF` unused.
  Block header: +0 `0x876543xx` (`C1` application, `83` calibration, `30` boot, `31`
  protection), +0x08 next header, +0x0C end pointer whose word must be `0x12345678`
  (application `0x17FBFC`, calibration `0x1FFDEC`), +0x18 `0x0B00` + `"TYPTEILENR"` + block ID,
  +0x38/+0x3C CRC range, +0x44 a zlib CRC-32 (application `0x40080–0x17FB6F`, calibration
  `0x190000–0x1FFD5F`), +0x7C application entry **`0x00066CA8`**, vectors from +0x80, **VBR
  `0x40070`**; the application does not set the stack pointer (the boot side hands one over).
- Identification [W: spec 06 §2, §7; `spec/catalog/unit_08.md`, (O)]: project code `0JIXC224`
  at `0x17FB70`; part number `"68345917AC"` at `0x76434`; the software number 1034420267 has not
  been located in the image (it names the dump files). A boot side refuses an image without the
  stock ident fields (tail record, +0x74 table at `0x17FA70`) [W: spec 06 §7 4a, (O bench)].
  Signature for `defs/`: `87 65 43 C1` at `0x40000`, `TYPTEILENRbhjc2222` at `0x40018`,
  `87 65 43 83` at `0x180200`.
- **No RTOS**: a superloop with a 1 ms tick ISR (ATU-D1 CMID10, vector 228), a 2.5 ms OS tick
  (CMT0, vector 140) running task rows of 2.5–100 ms in 6 OS modes, flat tables and rings
  [W: spec 02 §7, spec 24 §1.4, (O, corrected 2026-11-09 from timer H)].
- SH-2A features the firmware uses [W: spec 02 §7b, 03 §4.3, 22 §2.3, 24 §2.1, (O)]: banked
  interrupts (the boot sets IBNR.BE; handlers end with `resbank`; 15 banks, the overflow
  vector a counter stub), `movi20` for RAM addresses, `movmu.l` (7317 sites) / `movml.l` (9),
  `bclr` / `bset` / `bst.b` / `nott`, `rtv/n`, the FPU (single precision); no `trapa`. 37 real
  interrupt handlers in 42 vector slots (the spec README's 2026-11-18 correction of spec 24's
  "38 ISRs"), the rest GBR-relative counter stubs [W: spec 24 §2.1].

### Peripherals [W unless marked; spec grade (O) unless marked]
- **ATU-III** (spec 02): timer A `0xFFFFF220` 1 MHz timestamp; D1 the 1 ms tick (OCRD10
  `0xFFFFF5D0`); D0 down-counter `0xFFFFF5B0` 1 µs/tick, underflow vector 224 = the supervisor
  walk ISR; **timer E** 2 MHz PWM: group A 1 kHz switch outputs (TOE31 PL6 = park hold), group B
  1 kHz sync pulses to the driver chips; **timer F** 4 MHz captures: rotation-speed mode on
  TIF12 PF6 (output speed) and TIF13 PF7 (turbine speed), PWM-measure on TIF0–5/10/11/18/19 =
  the drivers' per-channel current feedback; **timer G** triggers the ADCs and steps the AN0
  multiplexer; timer C TIOC10 PD4 / TIOC20 PD8 a PWM clock the supervisor watches.
- **RSPI** 16-bit frames, mode 1, Pφ/12 = 1.667 MHz, select negated per frame (spec 03 §2,
  (O)(M)): RSPI-A `0xFFFFB000` (SSLA3/2/1/0 = solenoid driver chips 0–3, SSLA5 unpopulated),
  RSPI-B `0xFFFFB800` (SSLB1 supervisor, SSLB0 system chip, SSLB2 board temperature sensor),
  RSPI-C `0xFFFFC000` unused. Cyclic bus-A traffic by A-DMAC; receive ISRs vectors 445 / 449.
- **RCAN-TL1** × 3, 32 mailboxes each, all 500 kbit/s: `0xFFFFD000` (A) and `0xFFFFD800` (B,
  receive-only) on one physical bus = **bus 1, the vehicle's CAN-C** (connector pins 5/6);
  `0xFFFFE000` (C) = **bus 2, the dedicated shifter bus** (pins 3/4) that also answers
  diagnostics; no internal termination (spec 01 §2.5, §2.8, corrected; (M)(O)(B)). ISRs vectors
  456–477.
- **ADC**: ADC0 `0xFFFFE800` (AN0–27), ADC1 `0xFFFFEC00` (AN40–48), timer-G-triggered scans
  moved by DMA, self-test result checked; **AN0 = an external 16-way multiplexer** addressed
  from PG12–15 by A-DMAC (spec 04 §1, §4.2).
- **WDT** `0xFFFE0000` (WTCR 0xA567, Pφ/16384, service about every 30 ms); the running stock
  reads WTCR 0x27 = interval mode (spec 03 §6.2s corrects §6.2a). **CMT** `0xFFFEC000`.
  **INTC** IPRs `0xFFFE0C00–0C34`. Undocumented `0xFFFF1000` reads 0x0021 (clock strap) and
  `0xFFFF1001` bit 6 must be clear for the output-enable one-shot (spec 05 §1.2, 24 §5.3).

### The Bosch SPI chips (spec 03, 12, 22, 23, 26)
- Part numbers **unresolved**: a probable Bosch in-house family sharing one 16-bit `[cmd][data]`
  grammar (cmd bit 7 = write); twelve catalogue parts were ruled out (Infineon TLE724x, ST
  L9305, NXP MC3390x …); bare unmarked dies on the hybrid [W: spec 26, (L)(O)].
- **Solenoid drivers** (RSPI-A): four 2-channel current regulators; registers 0x88 mode per
  channel (disabled / off / current / full-on), 0x8E PWM frequency (1 kHz), 0xA0/0xA6 dither,
  0xE8/0xF0 11-bit current setpoint (about 0.6 mA/bit, max 0x2FFA ≈ 1.23 A); cyclic job every
  10 ms; the current is measured from each channel's 1 kHz PWM feedback on timer F, not over
  SPI [W: spec 12 §2b/§2d, 22 §2.2, (O)(B)].
- **Supervisor** SSLB1 (RSPI-B): a driver-family chip with three switch outputs (output 0 the
  shared 12 V solenoid rail), a watchdog with reset authority over the MCU, and a
  certification ladder: 10 bus-B jobs, a 5 ms control word `0x8E|ctrl` with a life-sign bit
  toggled every 5 ms; the firmware's self-test ladder must reach 0xAA within 200 ms before the
  chip latches the rail; a 5 ms stream stall of about 11–20 ms resets the MCU. Replies are
  checked by header class ((rx & 0xF900) == 0xA800) [W: spec 22, 23, (O)]. SSLB0 mirrors the
  park Hall inputs; SSLB2 reads board temperature (1/128 °C) [W: spec 22 §4.7, corrected
  2026-11-19].

### Solenoids and outputs (spec 12, 11 §1a, 13 §2c)
| Ch | Chip / reg | Solenoid | Element | De-energised | DTCs |
|---|---|---|---|---|---|
| 0 | 0 (SSLA3) E8 | EDS A | brake A | closed | P0972–74 |
| 1 | 0 F0 | EDS D | clutch D | open | P0981–83 |
| 2 | 1 (SSLA2) E8 | EDS B | brake B | closed | P0975–77 |
| 3 | 1 F0 | EDS E | clutch E | open | P0984–86 |
| 4 | 2 (SSLA1) E8 | EDS C | clutch C | open | P0978–80 |
| 5 | 2 F0 | EDS WK | converter clutch | closed | P2761–64 |
| 6 | 3 (SSLA0) E8 | EDS Sys | line pressure (5.66–20 bar) | open (high) | P0960–63 |
| 7 | 3 F0 | MV Pos | park release (on/off) | — | P1D77–79 |
| 11 | TOE31 PL6 | park hold magnet | holds the piston out of P | — | — |

[W: spec 12 §1–1.2, (O)(M)]. Low-side switched on a shared 12 V rail; currents 50–850 mA in
0.1 mA units; pressure → current through a 12-point curve per solenoid plus a fluid-temperature
correction (−20…110 °C); no output is driven until the supervisor's output 0 is certified and
the rail node (multiplexer input 8) reads ≥ 7400 mV [W: spec 12 §2a, (O)]. Every request has an
inverted copy; a mismatch is a fatal reset.

### Sensors and analog inputs (spec 04, 02 §4.1)
- Fluid temperature: an NTC between AN8 and AN1, 1/16 °C, 16-point curve (−40…170 °C),
  substitute 120 °C [W: spec 04 §4.1, (O)(D)].
- **Output speed TIF12 (parking-gear teeth, 40 pulses/rev), turbine speed TIF13 (magnetic ring,
  30 pulses/rev)**, two-wire Hall [W: spec 02 §4.1, (O cal bytes; teeth not counted)].
- Park position: two Hall elements on AN5 / AN6 judged against the multiplexed sensor supply
  (≈ 8.98 V) [W: spec 04 §4.4, (O)(B)]. Supply AN21 (÷5); multiplexer inputs 8 (rail node),
  11/13 (supply), 14 (terminal 15), 15 (sensor supply). Board temperature = SSLB2; supervisor
  die temperature from its 0x28/0x2E replies. No range switch: the range comes over CAN.

### The gearbox (spec 11, references)
- Four simple planetary sets, output through set 4's carrier; five shift elements: **brakes A,
  B; clutches C, D, E**; every single-step shift releases one element and applies one
  (clutch-to-clutch) [W: spec 11 §1a, `8hp70-landrover-l320-overview.md`, (M)].
- Applied per gear [W: spec 11 §1 table `0x505A4`, (O), agreeing with ZF / FCA (M)]:
  R = A B D · 1 = A B C · 2 = A B E · 3 = B C E · 4 = B D E · 5 = B C D · 6 = C D E · 7 = A C D ·
  8 = A D E; N none (the workbook: P = A + B, N = A with B at contact pressure). Loss of power
  leaves C, D, E (normally open) applied = **6th** [W: spec 11 §5, (D)].
- Shift maps: 105 maps of output rpm over 14 shift columns (1→2 … 8→7) × 12 pedal points,
  blended across up to four programs by a driver-type level 0–4.00; full-pedal upshifts at
  about 5,000–5,600 engine rpm; direct downshifts such as 8→6, 8→4, 7→5, 6→4 [W: spec 09 §2,
  (O)(D)(M)].
- Converter lockup: request levels 0–3, allowed in every gear including 1st; level 1 engages
  at about 1,000–1,250 engine rpm; engagement needs engine > 500 and turbine > 750 rpm; slip
  targets 10–80 rpm [W: spec 09 §3, (O)(D)]. Converter torque ratio and size: not in any source.
- Garage shift (P/N → D/R) completes in about 0.95 s on their bench; release to N/P ≤ 1.2 s;
  line pressure 5.5–19 bar by map, 20 bar forced [W: spec 11 §3, §3a, (O)].

### CAN (FCA vehicle) — `defs/messages/fca-8hp-pt.toml`
- 102 mailbox entries in the table at `0x43794` (`1034420267_can_messages.csv`); 59 received
  application messages, all on bus 1 (`1034420267_can_rx_messages.csv`, 241 signal layouts in
  `…_rx_signals.csv`); signal meanings mostly open [W: spec 07, (O)].
- **Protection**: 16 received messages (`0x037 0x108 0x10C 0x10D 0x11C 0x120 0x140 0x14B 0x161
  0x170 0x29D 0x2A4 0x2EA 0x2F8 0x2F9 0x2FA`, and the shifter's `0x210` on bus 2) carry a
  **CRC-8 SAE J1850** (poly 0x1D, init 0xFF, final xor 0xFF) over bytes 0…DLC−2 in byte DLC−1
  and a rolling counter in the high nibble of byte DLC−2, steps of 1–3 accepted [W: spec 07 §2,
  corrected 2026-11-17, (O)(D)]. Receive periods count 10 ms; most timeouts 50 ms (`0x180`
  200 ms, `0x334` 2 s).
- Received signals traced [W: spec 07 §7.1, corrected]: engine speed `0x108` B0–1 (1 rpm/bit,
  I); engine torques, 13-bit, N·m = raw × 0.25 − 500, `0x1FFF` invalid: actual `0x108` B2–3,
  two more in `0x2F8` B0–1 / B2–3; engine state `0x2F8` B6; pedal `0x120` B2 (0.4 %/bit);
  brake `0x140` B0 bits 3–2; vehicle speed `0x14B` (11 bits, unit open); ignition `0x112`
  (4/5 = on, corrected from "park request"); coolant `0x180` B1 − 40; engine-off time `0x334`;
  lever `0x2EA` (bus 1) / `0x210` (bus 2) B0 bits 2–0: 1 P, 2 R, 3 N, 4 D. Senders: ECM
  (`0x101 0x108 0x2F8 0x118 0x120 0x122 0x134 0x180 0x2A0 0x3E0`), ABS (`0x11C 0x140 0x14C
  0x158 0x10C 0x14B 0x2E0`), shifter (`0x2EA`), BCM (`0x112 0x200 0x334 …`) [W: spec 13 §2c].
  **U11E4** when all 14 key messages time out → substitute gear code, maximum line pressure.
- Transmitted, bus 1, period unit **15.625 ms** (1/64 s): `0x037`, `0x2F9` (three 13-bit
  values each, probably torque requests to the ECM [I]; CRC + counter) every 15.6 ms; `0x144`,
  `0x170`, `0x1A0`, `0x2A8` every 31.3 ms; `0x178` 156 ms; `0x3D1` 781 ms; bus 2 `0x300`
  every 20 ms keeps the shifter awake [W: spec 08 §2, (O bench)]. Field meanings open.
- Diagnostics: requests `0x7E1` (and the functional `0x7DF`) → answers `0x7E9`, bus 1 at
  500 kbit/s; bus 2 has `0x7E1` / `0x7E9` too [W: spec 15 §1, (O)]. Measurement protocol on
  `0x361` → `0x368 / 0x378 / 0x388 / 0x398` (spec 10).

### Reflash and boot path
- The application is entered from the boot side (user boot MAT → bootloader → boot manager),
  which services the supervisor every 5 ms from T+0 without a gap; application entry at about
  T+0.2 s, output enable at about +105 ms, the solenoid rail at full current by T+0.25 s
  [W: spec 21 §1–3, (O)(B)].
- Their own CAN reflash of the application (spec 16) does not work on this unit (flash write
  enable is low at the hand-over). The code flash is read and written through the **user-boot
  plant path** (spec 17) by their Teensy 4.1 tool `8hp-teensy-flasher`; the data flash holds
  their RAM-loaded application (spec 18) [W: README, spec 16 §10, 17, 18]. Patina does not
  model, use or reproduce that path; it reads an image the flasher has already saved.

### Park and range (spec 14, 12 §1.2)
- Range codes 5 D, 6 N, 7 R, 8 P [W: spec 14 §4.1, (O)]. Lever over CAN (`0x2EA` preferred,
  `0x210` fallback; this unit is shifter type 1).
- Leaving P needs the brake (or, brake invalid, speed > 10); a new range is taken only with the
  engine running (on above 430 rpm, off at 380 after 250 ms); P → R/N/D refused above 4000 rpm
  at standstill; **key-off forces P** (ignition off by `0x112`); loss of the shifter forces P
  [W: spec 14 §4.5, (O)(I)].
- Park actuation: a spring engages the pawl, line pressure on the piston releases it; MV Pos
  (ch 7) is energised out of P, the park hold magnet (ch 11) holds the piston while the
  lock decision is false; engagement refused above speed 10 (`0x14B`, about km/h [I]); in N
  with the engine off the hold stays powered (car wash); at low voltage P engages
  [W: spec 12 §1.2, (O); Land Rover / FCA workbook, (M)].

### What a Patina rig for the SH7254R would need (once an image is read)
The decoder and interpreter now run the SH-2A's instructions and register banks
(`patina-re` `sh2::Cpu::Sh2a`, `emu::Machine::cpu`, `emu::Banks`; tests in
`crates/patina-re/tests/sh2a.rs`); none of the chip's peripherals is modelled. A rig
(`[sim] cpu = "sh7254r"`, refused today) would need [W: spec 24, 21, 22, 12 §2, 04]:
1. Memory: 2.5 MB flash, 128 KB RAM at `0xFFF80000`, the **data flash at `0x80100000`** with
   valid chip id, variant bytes and EEPROM records; a start at `0x66CA8` with SP set and
   SR.I = 0xF (no boot side), or the boot blocks run.
2. Registers read at boot: `0xFFFF1000` = 0x0021, `0xFFFF1001` bit 6 clear, the `0xFFFC0D00`
   mailbox; read-back checks of ATU prescalers, port F/G control, WDT, ADC self-test.
3. INTC with IPRs and the register banks' level selection (IBCR / IBNR) → `emu::Banks::levels`;
   CMT0; WDT; ATU-III timers A, C, D0, D1, E, F, G with their interrupts; A-DMAC and DMAC
   channels for the ADC scans, the AN0 multiplexer sequence and RSPI.
4. The SPI chips as `SpiDevice`s: four drivers answering their 0xA2/0xA0 reply classes and
   echoing same-cycle writes, plus 1 kHz per-channel current feedback onto timer F; the
   **supervisor** with its 5 ms conversation, grant/echo law and the certification ladder
   (spec 22 gives the grammar); SSLB0; SSLB2.
5. The analog side: AN0's 16-way multiplexer (rail node ≥ 7400 mV, supplies ≈ 13.4 V, sensor
   supply ≈ 8.98 V), fluid temperature, park Halls, supply.
6. RCAN-TL1 × 3 with the vehicle's frames (CRC-8 / counters generated): at least `0x108` for the
   OS mode to advance, the lever, ignition and brake for the range chain.
7. Speed inputs on TIF12 / TIF13 from a gearbox model (the 8HP70 definition here).

## 3b. The Nissan ECM ↔ 8HP interface

**AllDogs' side** [W unless marked]:
- The open firmware's Nissan profile (`TCU_VEHICLE=NISSAN`, same codebase as the FCA build,
  not flashable yet) sends **0x174 / 0x176 / 0x177 every 10 ms and 0x560 every 100 ms**, driven
  by the **true 8HP gears** and the 8HP's torque-intervention amounts; 0x560 reports its own ID
  **"8HP001"** and a CVN. The bench VQ40DE ECM (DH1, 9CJ3A) accepts the set with no
  transmission fault. It reads engine torque, the checked pedal, timeouts and counters from the
  ECM's 0x180 / 0x160 / 0x1F9 [W: 8hp-tcu-open README, status row 4].
- **D-N5** (2026-11-23, repo `8hp-d40-ecm-flash`; its spec and builder were read from GitHub
  for the 9GC4B port below): the bench 9CJ3A runs an 8-gear patch flashed over CAN, verified
  by read-back; it decodes gears 1–8 from 0x174 and carries the cut on upshifts into 6th–8th (engine stopped). Open: the cut with a running
  engine, the lever, an assembled transmission, a car [W: README]. Its scope per
  `nissan-ecm-tcm-interface.md` (56 edits): the `cmp/ge #8` limits → #9 (9CJ3A 0xE26E8 /
  0xE2826); code 8 into both classification chains; the four users of the 5-entry ratio table
  0x1247E repointed to an 8-entry one with clamp 7; the byte tables 0xF700…, the upshift tables,
  the 0xF0ED8 chain and the 0xF7B0 axis extended; calibration-only: real 8HP ratios into the
  8-entry tables, the gear window cal 0x86B8, maps 0xB314 / 0xE48C, limits 0x11772 / 0x112D2;
  checksums fixed [W].
- The ECM applies 0x177 B4 as a spark-retard torque cut (B4 / 256 = fraction of net torque,
  upshifts only, gate timers 100 / 60) — §2 [W/O as there].

**Against Patina's `nissan-legacy-pt`**: the set is built from the same decode, so the Nissan
profile's frames are its frames: 0x174 gear nibbles (B3 high = target, low = engaged), B4
counter, the logged FF E7 1C in B0–B2; 0x176 output / turbine speeds; 0x177 B4 cut, B5[6:3]
shift type; 0x560 ATF temperature and identification pages. Patina sends 0x177 with the
truck's 6 bytes; the 9CJ3A's table copies 8 (mailboxes take any length) [O §2]. Nothing on the
Nissan side carries a CRC; the FCA side protects 16 messages with CRC-8 J1850 + counters and
codes torque as 13 bits × 0.25 N·m − 500 against Nissan's 12 bits × 0.5 N·m − 400
(`defs/messages/fca-8hp-pt.toml` against `nissan-legacy-pt.toml`): the profile is a protocol
translation, not a relabelling.

**The VK56DE ECM, 9GC4B (2026-12-17)** [O: Patina's disassembly of the image, and runs of it in
the virtual car]:
- 0x174 is **entry 11** of its receive table (0x976C, entries {config, id << 5}), the same slot
  as the 9CJ3A's; its record is at 0xFFFF4123 + 10 × 11 = **0xFFFF4191** (flags, age, B0…B7).
  The handler **0xE37CE** reads B3 (0xFFFF4196): the target nibble, when below 8 (`cmp/ge` at
  **0xE38AE**), minus one into **0xFFFF10D9**, otherwise 0; the engaged nibble likewise
  (`cmp/ge` at **0xE39B8**) into **0xFFFF10D8**; both nibbles classified by if-chains (0xE38D6,
  0xE3922) that know 1–7, 9, 10, 0, 11 and 15 — **8 is in neither** — and a "shifting" flag
  (0xFFFF26E1 + 7 bit 5) set while the two cells differ. **The same decode as the 9CJ3A**: code
  8 reads as 1st, so D-N5's limit and chain edits have direct counterparts here.
- Run alone on the image for each B3 (`crates/patina-virtual/tests/eight_hp.rs`): gears 1–7 →
  (gear − 1, gear − 1); **0x88 → (0, 0)**; **0x87 (the 7→8 upshift) → engaged 7th, target 1st**,
  a downshift to 1st as the ECM sees it; the capped 0x55 → (4, 4).
- In the virtual car (9GC4B on its rig, `vk56de-8hp70`: the 8HP70 behind the
  Nissan-profile behaviour TCU, launched at half pedal then lifted): with **true gears** the
  8HP reaches 8th at about 107 km/h and the ECM holds **1st (0 / 0) for as long as 8th is
  engaged**; with **virtual gears capped at 5** it holds 5th (4 / 4). The fault records
  (0xFFFF6098) changed identically in both runs: the gear decode itself sets no code, and
  nothing else differed in what the run shows (rpm, plate, λ) — the ECM's uses of the gear
  (the ratio-based speed logic, the gear window, the top-gear test, the torque cut's gate) were
  not followed [O, simulator].
- The behaviour-level simulator (`patina-nissan` scenarios, the ECM's definition decoding 1–7
  as the 9CJ3A does) agrees: true gears drop the 7→8 cut and send a code the ECM does not know;
  virtual gears capped at 5 are clean; an ECM definition raised to 8 gears (what a D-N5 port
  would give) is clean with true gears [O, simulator; the ECM model itself [I]].

**What comes next, once an 8HP image is read** (with `8hp-teensy-flasher`, kept outside the
repository like the GM and Nissan bins):
1. Check `defs/controllers/zf-8hp70-tcu-1034420267.toml` against it — size, signature, the two
   CRC-32s, the project code — and upgrade what holds from [W] to [O].
2. Disassemble it (`disassemble` with `cpu = "sh2a"`); extend the analysis tools (`code`,
   `flow`, `maps`) to step by `Insn::size` under `Cpu::Sh2a` (they assume 2-byte SH-2 today).
3. An **SH7254R rig** (§3a, last list): the chip's peripherals as `Device`s, the Bosch SPI
   chips and the supervisor's 5 ms conversation, the AN0 multiplexer, RCAN × 3 with the FCA
   frames (CRC-8 / counters from `fca-8hp-pt`), speed inputs from the 8HP70 gearbox — then boot
   the stock image and drive its outputs against the gearbox model.
4. ~~Port D-N5 to 9GC4B~~: done, below.

**D-N5 ported to the 9GC4B (2026-12-17)** — `defs/patches/nissan-9gc4b-8gear.toml`, applied by
`patina patch nissan-9gc4b-8gear --file 9GC4B.bin --out …` [O: sites from Patina's disassembly of the
image, each 9CJ3A edit (AllDogs' `8hp-d40-ecm-flash` 8gear_patch_spec.md / build_8gear_patch.py,
GPL-3.0 [W]) found again by its code and data; the patched image run in the emulator]:
- **Same code, new addresses** (9CJ3A → 9GC4B): S1 0xE26E8 → **0xE38A4**, S2 0xE2826 →
  **0xE39B4**, S3 / S4 chains 0xE271A / 0xE2760 → **0xE38DC / 0xE3928** (byte-identical edits);
  the 5-entry ratio table 0x1247E → **0x10202** (3.827 2.368 1.520 1.000 0.834, the VK56DE's
  RE5R05A) followed by the 8-entry **0x1020C** (and **0x121B0**, the 9CJ3A's 0x141A6); its
  users R1 / R2 / R4 → literals **0x4953C / 0x51464 / 0xF2EA0**, clamps 0x4935E / 0x4936A,
  0x5125A / 0x51262, 0xF2C42 / 0xF2C48; the torque-cut function 0x68E62 → **0x6AD80** (0x177
  B4 in 0xFFFF39B0; upshift tables 0xE1C6 (4 × 0x9A) and 0xD714 (4 × 0x57), the third path's
  0xD70F, downshift 4 × 4 map 0xA35C); the inverse-ratio chain 0xF0ED8 / table 0x912C →
  **0xF23B2 / 0x9108** (× ratio = 39 044; enabled, cal 0x8AF2 bit 0); the gear class 0x52998 →
  **0x54F66** (→ 0xFFFF24CB); the gear number 0xFFFF1505 → **0xFFFF15F9** (0x75F68), its window
  cal 0x86B8 / 0x86B9 → **0x8715 / 0x8716**; the top-gear test 0x7BABC → **0x7C8EC**, its
  hard-coded ratio[5] literals 0x7BA0C / 0x7BC70 → **0x7C838 / 0x7CACC**; per-gear tables
  0x112C2 / 0x112D2 → **0xEF50 / 0xEF60** (× ratio = 9 966), the 8 × 8 maps 0xB314 / 0xE48C →
  **0xA2DC / 0xC8F4** (indexed **[target][engaged]** here: 0x27BA0 / 0x27BC4 take the row
  first, the target), the 4 × 4 maps' gear axis 0xF7B0 → **0xD54F** (maps 0xA31C / 0xA32C /
  0xA33C, 0x7FE6E), the gear list 0xFF80 → **0xDD3F** with per-gear bytes 0xFF8F → **0xDD4E**.
- **Where the 9GC4B differs**: no R3 (its counterpart 0x43938 already reads 0x1020C, clamp 7);
  no B (no byte tables read with a clamp of 4 by gear); one literal serves all of 0x9108, so 8th
  reads 7th's cell (decision B's value) instead of a cell of its own, and the 9GC4B steps that
  value down as well as up (0x9118 = 0xA4: it follows the gear, where the 9CJ3A latches the
  highest); the per-gear limit 0xF41E is 0x7FFF in every gear (P3: nothing to do); the gear-list
  search also reads 0xDD38 (remapped too); a 5-entry upshift offset 0xF270 by target (0x7DD4C,
  clamp 4) is zero in every gear (left). K3 keeps the stock top ratio 0.834 in a copy, since the
  9GC4B's top ratio is not the 8HP's 7th.
- 43 edits at 20 sites, 203 bytes with the checksums (59 at 21 and 321 with P8, below); new tables at 0x19900–0x1991F (erased
  0x133C0–0x1FFFF). Checksums [O: each reproduces the stock value]: alt (0x2040C–0x2258B → 0x20404
  / 0x20408), the 16-bit sums at 0x20000 (0x20002–end) and 0x8200 (0x8202–0x1FFFF), alt2 (from
  0x8204, the word at 0x20000 left out → 0x9690 sum / 0x9688 xor).
- **Checked** (`crates/patina-virtual/tests/eight_hp.rs`, on the 9GC4B image): the handler alone
  gives gear − 1 for 1–8 and classes 8 with 1–7 (stock: both class cells left stale);
  0x87 → engaged 7th, target 8th; R, P/N and the unknown codes decode as stock. In the virtual car
  with true gears the patched ECM holds **8th (0x0707), gear number 8**, its inverse ratio
  settled on 0xB6DF (7th's) — the stock image in the same drive holds 1st; the fault records
  change exactly as in the stock image's capped-gear drive (nothing new set, the boot's checksum
  tests pass) [O, emulator]. Not checked: the torque cut on an upshift into 6th–8th with the
  engine running (the behaviour TCU sends no cut amounts yet), the per-gear values' effect on a
  drive (a nearest-ratio starting point [I]), anything on a real ECM.
- **Driven in the bench (2026-12-18)** [O, simulator]: the D-N5 image written into the bench's
  running ECM over its wire (`patina flash write tcp:…`, paced in real time, about 20 minutes),
  the bench restarted from its state folder with `--gear-report true`, the engine started, D:
  the ECM's 0xFFFF10D8 / 10D9 / 15F9 follow the 8HP through every gear 1–8 and back down, and
  hold 8 / 8 / 8 in 8th (about 100 km/h, a 6 % downhill grade at 12 % pedal, converter locked);
  the only code P0603 (the bench stopped without a key-off). **But** from the upshift into 6th
  the ECM pulls its throttle demand (0xFFFF28A2) from about 200 to under 25 and the throttle
  target (0xFFFF46BE) from about 1800 to 200, whatever the pedal: the car cannot accelerate in
  6th–8th on the level. It stays cut after downshifts, until the pedal is lifted and pressed again
  or the car is down to about 10 km/h in 1st. The same happened with the TCU reporting virtual
  gears capped at 5 (the ECM reading 5th while the box was in 6th–8th), so the reported gear is
  not the trigger. The cause is open: a check of engine speed against road speed (the 8HP's
  6th–8th are 1.00 / 0.84 / 0.67, the 5AT's 4th–5th 1.00 / 0.83), something the behaviour TCU
  sends above 5th, or the simulator.
- **The cause (2026-12-18)** [O, emulator; corrects the entry above]: the ECM's own per-gear
  tables. The target torque 0xFFFF1B90 (the torque coordinator 0x80F38) is capped by
  0xFFFF264E = 0xFFFF1B8A = max torque 0xFFFF1B8E × a factor 0xFFFF1A30 >> 16; the factor is
  0xFFFF1A34 >> 7, ramped by 0x7632A with parameters that 0x76106 loads from per-gear tables
  indexed by the gear number 0xFFFF15F9 − 1 (gears 1–9): words 0xAA9A / 0xA98C / 0xA9E6 /
  0xAA40 (five 9-entry tables each → 0xFFFF1670 / 1672 / 1674 / 1642 / 1644) and bytes 0x9723 /
  0x96C9 / 0x96F6 / 0x969C (→ 0xFFFF17A0 / 17A1 / 17A2 / 179E / 179F), the set picked by
  0xFFFF2683 bit 3 and 0xFFFF264E against 0xFFFF2650. Two sets hold one neutral value in all nine
  slots; **0xAA9A + 0x9723 and 0xA9E6 + 0x96F6 only gears 1–5 (the RE5's), slots 6–9 zero**. In
  6th the controller was loaded with zeros: the factor fell to 0 (0xBE1B → 0), the target torque
  to 0, the requested air 0xFFFF19E4 from 0x162E to 0xC7, the throttle target 0xFFFF46BE from
  0x388 to 0xD4. Found by following the throttle target back with `trace_variable`,
  `disassemble` and the emulator's write records (`drive.rs` `writes=` / `watch=`).
  Corrections to the entry above: with virtual gears (the ECM at 5th) there is **no** cut — the
  factor stays about 0.75 through the 8HP's 6th–8th; that drive had dropped the pedal to 8 %;
  and the cut did not lift by itself in the bench at low speed but when the gear number came
  back to 1–5 and the ramp refilled. D-N5 on the 9CJ3A does not touch these tables [W: not in
  its spec]; whether the 9CJ3A has them is not checked.
- **P8** (`defs/patches/nissan-9gc4b-8gear.toml`, 16 edits): both sets filled for gears 1–8 by
  the patch's nearest-ratio rule (8HP 1st–8th → RE5 1 1 2 3 3 4 5 5), so 4th and 5th now take
  RE5 3rd's values and 6th–8th RE5 4th / 5th / 5th's [D, effect I]. With it, in the emulator:
  30 % pedal on the level pulls through 6th to 109 km/h (factor about 0.75, plate 27 %); 20 %
  holds 7th at 88 km/h; holding 110 km/h on a 3 % downhill, 8th, the gear cells 7 / 7, gear
  number 8, the plate following the pedal (14 % at 17 %); no code but P0603 (a fresh EEPROM)
  [O, emulator]. `eight_hp.rs` `the_patched_9gc4b_pulls_in_sixth`. On the level at 110 km/h the
  simulated TCU holds 7th: its invented shift schedule (`zf-8hp70` `upshift_rpm`), not the ECM.

## 3b. Subaru 5EAT TCU (Denso, SH7058S)

Added 2026-12-19. Patina's first separate transmission controller run in the emulator
(`defs/controllers/subaru-tcu-5eat-denso.toml`, `projects/tribeca-5eat/BRING-UP.md`).

**The gearbox.** The 5EAT (TG5C) is Jatco's design on its RE5R05A, made all-wheel drive for
Subaru; many parts interchange, the valve body and solenoids do not [W: Gears Magazine "Ring,
Ring, RE5R05A Calling" (2016), go4trans.com]. Wikipedia's list of Subaru transmissions names the
JR505 as its base instead, uncited [W]. Fitted 2003–2014; the 2014 Tribeca and Legacy /
Outback 3.6R were the last [W].

**Images.** `github.com/TomFLV/5eat-tcu-reverse-engineering` (cloned 2026-12-19, commit
44b5e8b) collects 25 community reads: 16 of an earlier Hitachi M32R unit, 9 of the Denso unit
[W]. Its README says RomRaider forum members dumped and shared them; they are Subaru's firmware,
not Patina's to publish (the project keeps them out of git).
- The nine Denso images are 1 MB each and match the repository's SHA-256 manifest. Each has a
  reset vector of 0xBF8, a stack of 0xFFFFBFA0 (just under the top of the SH7058's 48 KB RAM)
  and its calibration ID in 8 characters at 0x2000 [O]. They are SH-2 code; the chip is an
  SH7058S by the community's board photos and file names [W].
- The 2010 Legacy GT EDM image (EZAE2WB1) and the 2014 Tribeca USDM image (08FB2WA0, ROM ID
  8EFB206000) have identical boot vector tables, down to handlers 0x9DA46 and 0xB6EF6 [O]: one
  program build, likely, with calibrations apart [I].
- 08FB2WA0: SHA-256 `2511711aa897d4eab99a9179bc81869a87f0ed40ae5fa951a3df4cf80a7deb3e`.

**The boot of 08FB2WA0** [O, emulated unless marked; register names M: SH7058S / SH7059
hardware manual REJ09B0177]:
- 0xC0C sets the bus controller (BCR1 0x000F, BCR2 0, WCR 0x7777, RAMER 0), writes 0x3C04 to
  SYSCR2 (0xFFFFF70A), writes ICR 0 and waits at 0xC2E for ICR bit 15 (NMIL, the NMI pin's
  level) to read 1. `main` is 0x650.
- 0x81B4 clears RAM by DMA. Channel 0 is set to source 0xFFFF6000 (holding 0, fixed),
  destination 0xFFFF6004 (incrementing) and 0x7FF longwords. CHCR0 is written 0x001F0128, then
  0x001F0129: an auto-request, burst-mode transfer, enabled. The boot waits at 0x81D8 for TE
  (CHCR0 bit 1) and then writes 0x001F0128 to clear it. 0x81F0 starts the same from
  0xFFFF3000.
- The reprogramming check. 0x67C compares the word at 0xFFFFBFFC with 0x5AA5A55A, and 0x746
  writes that value there [O]; a request to reprogram that survives a reset, likely [I].
  0xEC8 returns 2 or not, and the boot reads its application words at 0x17FFF8 / 0x17FFFC or
  at 0xFFFF8 / 0xFFFFC accordingly: the SH7059's 1.5 MB or the SH7058's 1 MB [I]. A word
  of 0xFFFFFFFF there means no application [I].
- The listening window, 0x7D4 called with 7 [O]. Each pass tests a byte at 0xFFFFBFEC for 0x55
  (0x880), polls HCAN0 mailbox 0 for a frame (0x4CC → 0x344: RXPR, 0xFFFFD042 bit 0) and reads
  WTCSR. The watchdog runs as an interval timer, and each overflow (OVF, WTCSR bit 7) counts
  one; after seven the window closes (0x820–0x832). Without a frame it then goes on to the
  application.
- The application: the ROM checksum loop at 0x8D28 (the repository's §76a [W], seen running
  [O]). A second vector table follows, with handlers of its own at 0x3CAC–0x75DC. The
  compare-match timer 0 interrupt (vector 188) comes about once a millisecond: 1,853 in two
  seconds. Every pass of the main loop writes the peripheral configuration again (DMA
  channels, interrupt priorities, port registers, about 80,000 times a second emulated); a
  guard against corrupted registers, likely [I].
- On a bare board it requests no CAN transmission (HCAN TXPR never written) in two seconds;
  why is not known yet.

**Correction to the repository's reading** (its FINDINGS.md §76, which infers from the
spacing that they are serial channels): 0xFFFFF818 / 0xFFFFF838 / 0xFFFFF858 are the A/D
units' ADCSR0–2, and bit 7 is ADF, conversion end [M]. Its own [I] grade was right to doubt
them.

## 4. Nissan 9AT

- Jatco **JR913E**, built under licence from Daimler (Mercedes 9G-Tronic, 725.0) since 2019;
  input torque capped at 700 Nm (516 lb-ft) [W: Wikipedia]. Nissan bulletin code **GE9R01A**
  [W: NHTSA TSB].
- Vehicles [W]: 2020–21 Frontier (D40 platform, VQ38DD), 2022+ Frontier (D41), 2020–24 Titan /
  XD (VK56VD, up to 413 lb-ft); reportedly also Z, later Armada, QX80.
- Known issues [W]: shift-quality TSBs and reprogramming; gear-ratio DTC TSB; reported
  park-by-wire rollaway recalls (weakly sourced).
- Unknown: TCU maker / CPU; integrated in valve body (likely [I]); shift-by-wire (possible [I]);
  authenticated CAN; valve-body data programming (diag.net reports unsolved blank-TCM
  programming on Titans [W]).
- Mercedes 9G TCU is a **Bosch VGS-NAG3** in the valve body; Autotuner added OBD read/write in
  Sept 2025 [W]. If Nissan's TCU is a VGS-NAG3 derivative, Option 1 becomes much more realistic.

## 5. Tools and ecosystem

- **nisprog / npkern** (fenugrec): open Nissan reflash, **K-line only**, SH7051 / SH7054 /
  SH7055 / SH7058; not J2534 [W: GitHub READMEs]. Useful as reference code for SH7058 flash
  routines even on a CAN-only ECM.
- **RomRaider NissanDefinitions** (Pytrex): SH7055 / SH7058 ROMs, ~2001–2010, ~221 tables; no
  VK56DE / VK56VD named [W].
- **EcuTek**: commercial VK56VD support (Patrol, 2017–24 Titan, 2017+ Armada) [W].
- **VK56VD open documentation**: none found; one Patrol-forum thread about a dumped Y62 ROM
  (page not readable) [W].
- **HP Tuners MPVI**: closed, tied to VCM Suite; J2534 not confirmed [W].
- **CANable 2.0 (STM32G431)**: SLCAN stock firmware; CAN FD hardware-capable, FD via a
  third-party SLCAN fork (unverified); mainline candleLight does not support it [W].
- **CANable 2.0 stock firmware**, on one adapter (USB 16D0:117E, `V` answers
  `16e7497-dirty github.com/normaldotcom/canable2.git`), 2026-12-18:
  - `C`, `S6`, `M1` and `O` get no answer, neither CR nor BEL; `V` and `E` do, and `E`'s answer
    has no terminator [O]. Its README says it gives no ACK / NACK [M].
  - An empty line repeats the last command: after `V`, the version again [O]. After a
    transmit command that is the frame again [W: its source].
  - It cannot listen only: `M1` sets silent mode, but `O` (`can_enable`) then sets normal
    mode, so it acknowledges frames whenever it is open; it has no `L` [W: its source at
    that commit, not measured on a bus].
  - `S7` is 750 kbit/s, not 800 [M: its README].
  - The original CANable's firmware (`normaldotcom/canable-fw`) does the same in all four
    [W: its README and source].
- **Macchina M2**: classic CAN only (SAM3X), 2× K-line; availability unclear [W]. Not chosen.

## 7. Sources

- AllDogs: `8hp-tcu-open` (README, CLAUDE.md, docs/reference/*, docs/spec/01–26, the
  `1034420267_*.csv` tables), `8hp-teensy-flasher` (read-only);
  github.com/alldogsoffroad; `8hp-d40-ecm-flash` (8gear_patch_spec.md,
  build_8gear_patch.py: D-N5 for the 9CJ3A, GPL-3.0), github.com/alldogsoffroad/8hp-d40-ecm-flash
- SH-2A instruction encodings: GNU binutils `opcodes/sh-opc.h` (its `arch_sh2a*` entries)
- https://github.com/fenugrec/nisprog · https://github.com/fenugrec/npkern ·
  https://github.com/Pytrex/NissanDefinitions
- https://en.wikipedia.org/wiki/Mercedes-Benz_9G-Tronic_transmission
- https://www.cars.com/articles/an-up-close-look-at-the-2020-nissan-frontiers-new-9-speed-automatic-transmission-454737
- https://static.nhtsa.gov/odi/tsbs/2022/MC-10226062-0001.pdf ·
  https://static.nhtsa.gov/odi/tsbs/2020/MC-10184028-0001.pdf ·
  https://static.nhtsa.gov/odi/tsbs/2022/MC-10222870-0001.pdf
- https://www.autotuner.com/blogs/news/bosch-vgs-nag3
- https://ecutek.atlassian.net/wiki/x/BAD0d
- https://canable.io/index.html · https://www.tindie.com/products/macchina/m2-under-the-dash-4
- GM P01 / P59: github.com/BoredTruckOwner/LS_Based_Engine_Repository (stock bins and XDFs,
  kept outside the repository) · github.com/LegacyNsfw/PcmHacks (PCM Hammer; `Kernels/common.h`
  for the DLC and watchdog addresses) · pcmhacking.net "12587603 OS disassembly" thread ·
  Motorola MC68332 User's Manual (MC68332UM) and MC68336/376 User's Manual (MC68336376UM,
  appendix D register summary, sections 8 QADC and 12 TPURAM)

## Nissan enhanced (Consult) DID mechanism

The enhanced data behind the `10 C0` session (mode 22 ReadDataByIdentifier) answers across a
dense block (0x1100–0x13FF, ~196 DIDs on the 9GC4B). Naming each parameter is per-DID RE:

- There is **no single DID→RAM table** to lift. The diagnostic dispatcher routes each DID to
  its own small handler, which reads a RAM source and applies a floating-point scale/offset
  before replying. Traced example: DID 1105's handler at 0x41D90 reads 0xFFFF9040-relative RAM
  and scales it (observed with a DID-mapping script's trace mode, which dumps the handler PC
  path, driving the emulated ECM). The generic-looking handler at 0x41D90 is reached only for its own DID group, not all.
- **Byte-search correlation** (didmap default mode) only finds raw-copy DIDs — DID 1209 = MAF
  (matches PID 10, source 0xFFFF3F3C) and 1218 located cleanly; scaled ones don't match.
- **Dynamic read capture** (didmap `reads` mode) is defeated by noise: the ECU main control loop
  runs concurrently during each OBD exchange, so the watched-reads set per DID is hundreds of
  addresses, not the one source.
- **To name a DID**: disassemble its specific handler (find it via `didmap trace`), read the RAM
  source literal and the scale constant from its literal pool, then map the source address with
  the RAM names in this file. Add the result to `patina-nissan`'s `consult::NAMED`.

Confirmed so far: DID 1209 = Mass air flow (0.01 g/s). The rest are shown raw in the scan tool.

## 8. Deciphering and emulation results (from ARCHITECTURE.md, 2026-12-18)

Moved word for word from `docs/ARCHITECTURE.md` §6 "Deciphering an image no definition
describes" when that file was retired, because several findings below are recorded nowhere
else: the VQ37 7AT and VK56DE 5AT ECMs' CAN comparisons, the 0x182 analog value, the second
CAN controller's messages, the 9GC4B's boot sequence and message periods, and the Titan ZJ05B
and 9GC4B definition results. The text was written as design narrative and carries no evidence
grades of its own: the results on real images were found by running Patina's tools on them,
and the descriptions of the models are the code as it stood then (the crate map,
`site/src/contributing/crate-map.md`, describes it now). Grade an entry before relying on it;
corrections go in as new entries.

Most controllers have no complete public definition, so working one out is part of Patina's
job, done by the AI (or a person) with Patina's discovery tools (`patina-re`): the controller's
code is decoded (Renesas SH-2 first; each CPU family is a module), and the calls to lookup
routines show every table the code uses, its axes and the RAM values it is looked up with.
Checksums are found from the stored values alone (the kinds known from definition formats,
over any range). A definition made for a related image is carried over (`port_definition`):
each table and stored axis is found again by identical bytes, by the same lookup (a table of
the same shape looked up with matching axes, nearest its expected place, each used once, order
kept when values cannot tell two apart), or by its position between tables already found;
checksums come from the new image, and the result is checked as a project checks its stock
image, tables that fail left out with the reason. `compare_images` lists the tables one image's code looks up that have no
counterpart in a sibling image (what a newer calibration adds). `find_can_messages` finds the
controller's CAN message table from the identifiers Patina's message sets know (plain or in
HCAN register layout), learns the entries' direction and length fields from those known
messages and applies them to the rest, and compares two images' messages: what an ECM built
for one transmission sends and receives against one built for another. On real images it shows
a VK56DE 5AT ECM and two VQ37 7AT ECMs exchange the same messages with the transmission
(0x174, 0x176, 0x177, 0x560 in; 0x160, 0x180, 0x182, 0x1F9 out), 0x560 a byte shorter with the
7AT. `find_can_messages` then follows each received message into the code: its receive buffer
(learned from the code's own reads — record base + offset + size × message box, the layout under
which each message's bytes are read by a few routines of their own), the routines unpacking it,
and for every byte the RAM variables it is stored in and the constants it is compared with,
tracked through shifts, masks, arithmetic and stack slots; with a second image, the differences
byte by byte. Between those ECMs the TCU messages unpack alike, except that the 5AT ECM checks
0x174's gear code case by case (1–0xB, 0xF) where the 7AT ECM only checks 8 and 0xF.

Sent messages are followed the other way: every store into a message's transmit buffer (the
same per-box records, the fill routine picked by identifier where the code dispatches so) is
recorded with what the value is made of — RAM variables, calibration values, routine results,
and the arithmetic, simplified by tracking which bits a value can hold (so the compiler's
byte-extraction idioms collapse to `x >> 8`). The stores become signals: the bits each takes and
what fills them, a high byte beside a low byte joined into one value, flag bits set in
different places as `one_of(…)` — a message database read from the code. Two images are
compared signal by signal on shape (addresses left out, alternatives ordered) and flag bit by
flag bit. What an ECM must send a transmission controller is read off the ECM built for it: the
7AT ECM's messages to its TCU (0x160, 0x180, 0x182, 0x1F9) match the 5AT ECM's in every value
signal but one — 0x182 bytes 1–2 carry a 10-bit value the 5AT ECM never writes (confirmed by
running both fill routines) — and differ in three flag bits only the 7AT ECM writes (0x160 byte 4
bit 2, 0x182 byte 6 bits 6 and 2). Flag bits a routine sets on one path and clears on another
are compared field by field, so a set on one path and a clear on another read as either value.

`trace_variable` asks the same of any RAM variable: every store to it (GBR-relative ones
included) with what the value is made of, the routines reading it, and with depth the variables
it is computed from in turn. The 7AT ECM's 0x182 value traces to `mem16[0xFFFFF820] >> 6`: an
A/D converter result register, sampled by a routine stepping an external analog multiplexer
(a port register written between samples) and read by nothing but the 0x182 fill — a raw
analog input the ECM only forwards. Run at that step, the routine stores exactly that reading.
Which sensor it is comes from the wiring or live data, not the code.

Three things the code does that the tracing follows: a message box shared by several
messages, each with its own handler or fill routine picked by comparing the identifier (only
the one picked for the message counts — the VK56DE ECM's mailbox 9 carries 0x560 and 0x253);
a handler inline in the dispatcher reaching the message through a pointer its caller left on
the stack (each stack slot read unwritten is tried as that pointer); and a table holding the
boxes of two CAN controllers, indexed from two bases, each channel with its own records and
layout. With those, both ECMs' 0x560 handlers store bytes 0–2 alike; the 5AT ECM also tests
bit 6 of a byte 3 the 7AT's three-byte 0x560 does not have. The VQ37 ECM's 0x22B goes out on
its second CAN controller, with 0x22A, 0x22C, 0x22D and 0x230–0x232 coming in there: not part
of the exchange with the transmission, which is all on the first.

What a flag does is read the same way. `trace_variable` lists, for each routine reading a
variable, its tests and the values it stores from it; with `bit`, only those that bit can
affect, worked out from the expressions (`flow::influence`: a mask that clears a bit, or a
shift that moves it out, cuts it off). Flag bytes tested or changed in memory through GBR
(`tst.b`, `and.b`, `or.b`, `xor.b #imm,@(r0,gbr)`) are followed too. The VK56DE ECM copies bit 6
of 0x560's byte 3 into two flag bits, and no code at a known address tests either; running the
handler with the bit set and clear changes nothing else. So a 7AT's three-byte 0x560, which
never sets it, loses nothing that ECM acts on (a read through a pointer, such as a diagnostic
data list, would not show).

The index starts from more than call targets. Top-level tasks are reached only through tables
of code pointers (the scheduler's lists, interrupt vectors), which no call names: runs of
pointers to code, mostly to instructions routines start with, are taken as routines too
(`flow::pointer_table_targets`). A routine handed a RAM address in an argument register
(r4–r7) is run again with it, and what it then reaches through the pointer is indexed, with the
call that passed it (`Index::via`, `VarWrite::via`). An entry point inside another routine
(code branching or calling into its middle) is not taken as a message's fill routine apart
from it, and a layout's rank weighs how well routines line up with the bytes, not only how many
messages they explain. Both ECMs fill 0x1F9 byte 0 and 0x180 byte 7 from the same logic; the
0x180 byte 7 bit 0 is an OR of two digital inputs on port register 0xFFFFF72C in both (one
inverted in the 5AT ECM), which the 7AT ECM also sends alone in 0x182 byte 6 bit 6. `check_definition` runs those
checks on any definition text, `create_project` starts a tune project from an image and a definition, and
`update_definition` corrects the definition a project keeps (names, scalings, added tables),
saved as a version and refused unless it still describes stock and reads every saved version. Results are leads with their evidence ("axes from the call at 0x7f3ae"); they
become a definition in the tune project, graded unverified, and pass the same round-trip checks
as any other before anything is built from them. What a table *means* is confirmed with live
data. On a real Nissan Titan image (ZJ05B), with no definition given, these tools find the
checksums and the tables community definitions list with the same axes, plus the main intake cam
map they lack. Carried from that Titan to a newer VK56DE calibration no definition covers
(9GC4B), 35 of the definition's 54 tables are placed (the rest are single constants and tables
the matching cannot place yet), both checksums hold, and a project made from it rebuilds the
stock image byte for byte. Deep decompilation can still come from general RE servers (REA,
Ghidra-based ones); the calibration-specific work stays in Patina, next to the definitions.

**Running the code.** Reading code says what it probably does; running it says what it does.
`patina-re::emu` is an SH-2 / SH-2E interpreter (the whole instruction set, delay slots, MACL,
the division step, the FPU rounding toward zero and flushing denormals as the SH-2E does) over a
copy of the image. `run_routine` runs one routine from given registers and memory and reports
where it stopped, the memory it wrote, the memory it read that nothing set (its inputs), its
calls (run in full, or stubbed) and an optional trace. Run on the 0x174 handlers of the 5AT
VK56DE ECM (9GC4B) and a 7AT VQ37 ECM, both decode gear codes 1–7 alike (the gear, and gear − 1
as an index) and treat 8 as no gear: the 5AT ECM already reads a 7-speed's gears in that
message.

Emulation grows in levels, each useful alone:

1. **One routine** (built): the above.
2. **The whole image against simulated hardware.** The chip's peripherals plug into the address
   space as `emu::Device`s driven by the emulated clock, built only as far as the firmware
   touches them: the CAN controller first (for transmission swaps), then the timer unit and
   A/D converter behind a **digital engine** — a crank and cam wheel the timers capture,
   injector and spark outputs the timers drive, sensors on the A/D inputs, and an engine model
   that turns fuel and spark into torque and crank speed. The ECM then runs the engine.
   **Built so far** (`patina-re::chip`, `sim`, the `sim_*` session tools): the CPU starts from
   the reset vector and processes exceptions as the chip does (`trapa`, interrupts accepted by
   priority against SR's mask, `sleep` until the next interrupt, code run from RAM). The SH7058
   model has the interrupt controller's priority registers, the compare-match timers, ATU-II
   channels 1A, 3–5 (one status register shared) and 11 as wrapping compare timers, the ATU0
   free-running counter, the five serial channels (clock-synchronous ones exchange bytes with
   SPI chips on the board: a 25-series EEPROM), the A/D converters (readings as given), port
   pins as driven, and both HCAN2 controllers (a frame is sent when its transmit-pending bit is
   set; frames fed in land in the receive mailbox holding their identifier). Every other
   register is plain storage, counted per use, so a firmware stall shows where the next model
   is needed. Register addresses and vectors come from a community header and are checked
   against what firmware does with them. On a VK56DE 5AT ECM (9GC4B) Nissan's bootloader runs,
   waits for key-on (port L bit 4), reads its EEPROM and enters the application through
   `trapa #62` (application vectors at 0x20004); the scheduler ticks on ATU channel 3 compare A
   and the ECM sends 0x160, 0x180, 0x182 and 0x1F9 every 10.25 ms and 0x551, 0x580 and 0x6E2
   every 102.5 ms on HCAN1, taking in fed frames (0x174) by polling. Emulated time is one
   instruction per cycle at 40 MHz — calibrated on those periods, the truck's 10 ms messages —
   and runs a little faster than real time. A VQ37 7AT ECM (SH7059 family) boots on the same
   model and also sends 0x22B on its second CAN controller.

   **The digital engine** (`patina-re::engine`): wheels (crank, cams) turning as edges on the
   timer inputs the firmware captures (ATU0 input capture, compare registers set to capture);
   the firmware's outputs read back as pin changes — compare-match outputs and ATU8 one-shot
   pulses, including pulses a channel 1 / 2 compare starts. Injector pulses put fuel in the
   cylinders (flow × (width − opening time)), a spark burns the cylinder whose compression TDC
   is next, the work turns the crank against friction, load and the converter (or the engine
   is held at a speed, as on a motoring dyno: the firmware still fires it), and sensors drive
   analog inputs through the vehicle's curves. The VK56DE as its ECM reads it (now data: see
   Rigs below), worked out by running the firmware: it syncs, reads the right speed, and fires
   injectors (ATU8 A–H) and sparks (ATU5 A/B) in the firing order, and its sensors — air flow,
   coolant, intake air, baro, battery, throttle, pedal, air/fuel and rear oxygen — drive the
   inputs the firmware reads them on (some through the board's analog multiplexer,
   `chip::AnalogMux`, at a position set by port pins), through curves taken from the ECM's
   own OBD-II readings (see KNOWLEDGE §2a), so the ECM answers OBD-II requests with the
   engine's values. The board also carries what the firmware's self-checks expect around the
   CPU — SPI shift registers that echo their last command (`chip::ShiftRegister`), an analog
   input reading a port output back (`chip::Loopback`), a square wave on a timer input
   (`Board::pulses`), a monitoring chip's alive pattern on a serial channel
   (`chip::Repeater`) — so its sensor diagnostics run and set the trouble codes a real ECM
   would. The engine's electronic throttle (`engine::ThrottleMotor`) follows the ECM's motor
   drive (two PWM duties) against its springs, so the ECM controls the plate from the pedal
   as on the truck, the plate having inertia so the ECM's position loop holds it still. Each
   burn's work goes into the crank over the expansion stroke; the starter's draw pulls the
   supply down to about 10 V (the ECM ends its start phase on a battery above 13.5 V);
   cold fuel partly stays liquid or wets the port walls (`fuel_vapor`, `fuel_film`, fitted
   to the ECM's own cranking and after-start enrichment), so cold starts work from −30 °C.
   The injectors open as slowly as the ECM's own compensation says (by supply voltage), and
   a cylinder's air is what it held when its intake valve closed, so a pedal press in gear
   runs lean only briefly (λ about 1.4) and pulls away. Each bank's air/fuel sensor reads
   its own cylinders' exhaust, against a reference the board holds, so the ECM runs closed
   loop and trims each bank.
   (Earlier: no fuel at start behind what behaved like the immobilizer check — the
   immobilizer RAM hold and the battery sag were what it needed, KNOWLEDGE §2a.)

   **Controllers on the bus** (`sim::CanPeer`): anything that takes the firmware's frames each
   millisecond and answers with its own. `patina-virtual::vehicle::TransmissionNode` is a
   transmission definition's gearbox and its TCU behaviour (the behavioural simulator's, so
   the same `defs/` drive both): the 7AT's (re7r01b) exchanges 0x174 / 0x176 / 0x177 / 0x560
   with the VQ37 7AT ECM and the 5AT's with the VK56DE ECM, shifts by its calibration, and
   loads the engine through a converter model. `vehicle::ReplayNode` is the rest of the
   vehicle as a message set describes it: every message sent at its period with its `data`
   bytes (`nissan-legacy-body`: what the VK56DE ECM hears from the ABS, meter and body
   modules), so the ECM's timeout checks pass. The CAN controller model receives each
   mailbox on its own: a frame waiting for a full mailbox holds up no other identifier, and
   a newer one of its identifier replaces it (an overrun); it lands a frame time after the
   firmware empties the mailbox, as the next frame has to cross the bus, and a controller
   reset clears what was waiting and the transmit acknowledgements.

   **A vehicle's buses** (`patina-virtual::vehicle`): a vehicle definition's `[sim]` lists its
   buses and the controllers on them, by kind — `firmware` (the image on its rig, the one
   that runs), `behavior` (a transmission's gearbox and TCU behaviour, with the converter,
   gearbox and the chassis' road load behind it, so the selector and brake move the vehicle
   and the converter loads the engine) and `replay` (a message set). Code knows the kinds,
   the vehicle definition the members. A `Bus` is one `CanPeer` per CAN controller: every
   member hears every frame but its own, the firmware at once, the others at the next
   millisecond, and the diagnostic connector is one more member, so a tool on the wire sees
   the whole bus as on the vehicle. The virtual car attaches the buses at every boot (the
   other controllers outlive a power-down), and `sim_open` builds them from the vehicle
   definition that runs the controller (`vehicle`).

   **Key cycles**: a run can end by saving the EEPROM and the on-chip RAM, and the next start
   from them. The ECM keeps RAM alive on its back-up supply with the key off (its fault
   history, learned values and the marker that says RAM is intact), so a run from a blank
   RAM is a start after the battery was disconnected; one from the saved RAM, the next key
   cycle. Key-off (`Sim::key_off`) drops the board's key input, silences the other
   controllers and stops a held engine; the firmware then runs its after-run on its own
   power relay (`Board::power_hold`) and the run ends when the board loses power
   (`Sim::run_powered`): the relay output released, or the external watchdog
   (`sim::Watchdog`) left unfed — the VK56DE ECM ends its after-run that way, testing that
   the watchdog takes it down. The board's other companions are modelled the same way, as
   what the firmware checks of them: `PwmSense` reads a PWM-driven load back (a solenoid's
   driver), `PinWave` drives a port input with a square wave (another chip's heartbeat).
   **Rigs: boards and engines are data** (`patina-re::rig`). Code knows the chip, the engine
   model and the kinds of board parts; what a member is — this ECM's board, how it is wired
   to this engine, what its software needs — is in `defs/`. A controller definition's `[sim]`
   names the chip (`cpu`), the engine definition it is wired to, the CAN controller on the
   diagnostic connector, and holds `[sim.board]` (a `sim::Board`: pins, analog inputs, the
   multiplexer, loopbacks, SPI devices, square waves, key, power relay, watchdog, EEPROM),
   `[sim.wiring]` (which timer input each of the engine's named wheels drives, the injector and
   coil outputs, the sensors' analog inputs and curves, the throttle motor's PWM outputs) and
   `[[sim.software]]` (bytes that identify an image, RAM held for a run — the 9GC4B's valid-key
   immobilizer state — and named RAM values to show). The engine definition's `[sim]` is the
   engine itself: named wheels, firing order, TDC, mechanics, throttle body. Every entry keeps
   its evidence (grades and code addresses as TOML comments; holds and named values carry an
   `evidence` field). An image finds its rig by signature (`rig::identify`), as interfaces
   find their definitions; `Rig::start` boots it with its state (`EcuState`: EEPROM and RAM
   kept in `.patina/ecus/<image>`). patina-defs passes `[sim]` through untouched; the
   simulator owns and checks that schema. Two chips are emulated: the SH7058 (`sim::Sim`) and the
   MC68336 family (`board32::Rig32`, its own board runner beside it, chosen by `cpu`); a rig
   naming any other chip is refused. The digital engine talks to the chip
   through a handful of calls (timer inputs and edges, the output pin log, analog inputs,
   registers): the seam a second chip would extract a trait from, when it exists.

   **The virtual car** (`patina-virtual::car`, `patina-bench`): a rig run in real time on its
   own thread, paced to wall-clock time, as a program treated exactly like a car. Its window is
   the driver's seat — key (with the after-run and power-down, and the next boot from the
   state it kept), starter, pedal, load, and the conditions the sensors report — and the
   simulator's inside view: speed, throttle plate and the ECM's motor drive, per-cylinder
   injection, spark advance and dwell from the firmware's output pins, every output pin,
   CAN traffic per identifier, named RAM values, and the emulator's real-time headroom. Its
   only link out is its diagnostic wire: the diagnostic CAN controller's frames on a CAN channel
   picked by URI, by default an SLCAN adapter served on a local socket (`tcp:…?serve`). Patina
   connects to it as it would to a CANable on the truck and sees only what its OBD-II
   connection shows. The rig's `cpu` picks the emulator, so the same car runs a CPU32 board
   (the GM P59 with its LQ4): its wire then carries the J1850 VPW data link's frames, served
   as `vpw:…?serve` (J1850 frames as lines on a socket, the counterpart of `tcp:`). Key off
   reads 0 V on the board's ignition input and takes the supply from the injectors and
   coils; the firmware runs its after-run (the P59 computes its CVNs then) until it powers
   itself down (stopped with every interrupt masked), and the RAM the board keeps on its
   standby supply (`kept_ram`, the P59's 0xFF8000 block) is saved like the SH7058's state
   and put back at the next boot.
   `patina-obd` speaks OBD-II over a J1850 channel as over CAN (SAE J1979 framing, nodes by
   address), so the engine's `connect_vehicle` and the scan tab reach that car at `vpw:…`. The emulator crate is optimized even in dev builds (the workspace's
   `profile.dev.package.patina-re`): unoptimized it runs at about a tenth of real time. The
   in-process `sim:` channel (`patina-virtual::SimChannel`, the same car without the wire)
   remains until the GUI's scan tab moves to the wire.


   **A second chip family: CPU32 (GM P01 / P59).** `patina-re::cpu32` decodes the Motorola
   CPU32 (the 68000 set with the 68010 / 68020 additions it keeps, and its table lookup and
   interpolate, `tbl*`) to an `Op` that prints as Motorola text and carries `Effect`s (d0–d7
   are registers 0–7, a0–a7 8–15); `emu32::Machine` runs it with the same `Device` trait,
   records and controls as the SH-2 machine (24-bit bus, supervisor / user stacks, CPU32
   exception frames, vectored and autovectored interrupts, `stop`). `mc68336::Mc68336` is the
   chip around it, built as far as the firmware needs: SCIM (reset status, clock lock,
   watchdog, periodic timer), RAM-module and TPU-RAM control, QSM (SCI; QSPI queues through
   `SpiDevice`s, wraparound and halt), QADC (queues on demand from analog inputs by channel),
   the TPU's host interface with its timebases, and GM's J1850 data link controller at
   0xfff600 (frames out; frames in with the receive states the firmware decodes, its
   interrupt, and the echo of the node's own frames with the completion code that says so,
   without which it resends; each frame takes its VPW time on the bus, one at a time, and the
   transmitter reads busy until its frame has gone). The TPU runs
   mask-ROM functions whose numbering is GM's own, so `tpu::Kind` names what a function does
   (stamp the time on a host request, raise a done flag…) and the board's data says which
   number is which. External chips the firmware needs answers from are `mc68336::Registers`
   (free-running counters, identification registers, status bits read through a mask).
   `board32::Board32` is the board as data, every entry graded, and `Rig32` runs an image on
   it, read from a controller definition's `[sim]` when `cpu = "mc68336"` (`Rig::start32`).
   `crank32::Crank` is the engine as the board's crank decoder shows it: a wheel at a set
   speed giving a tooth-period register, a reference interrupt every few teeth (acknowledged
   by a register write) and a TPU channel's tooth time and period — where each sits and what
   clocks it is data. On the 2004 LQ4 image (OS 12587603) the firmware boots through its own
   initialisation, runs its scheduler on the periodic timer, announces itself on J1850 and
   answers OBD-II requests on the wire (mode 01 PIDs, the VIN) from its own code; it needs
   ignition voltage on an analog input or it shuts itself down. With the crank turning it
   synchronises and computes the engine speed it reports. The cam (a TPU channel and a level
   register) and a position chip on the QSPI answering the crank's tooth let it place the
   cylinder; sensors on analog inputs, the MAF as a frequency an external chip counts
   (`board32::Frequency`) and the theft deterrent's fuel disable held clear for the run (as
   the VK56DE's immobilizer state is, the RAM self-test's stores passing the hold) let it
   fuel. At each reference the crank model reads the board's output registers — that
   cylinder's injector pulse and the spark angle — into `firings`. The board turns the same
   generic digital engine the SH7058 boards do, detached from any chip: the controller's
   engine definition (`engines/lq4`) gives the decoder its wheel and cam and the cylinders'
   top dead centres; every 0.5 ms of emulated time the rig steps the engine, sets the crank
   to its speed, puts its sensors on the QADC and frequency inputs, and sends each firing's
   spark into its cylinder at its angle, then the pulse into its port for the next cycle —
   or, when the outputs give an end of injection (`injection_btdc`, or `injection_end`: the
   angle the controller writes to the chip), the cylinder's word as it stands at that angle, plus the offset register the chip adds to every pulse
   (`injector_offset`), so a pedal step's first pulses land in the right cycle. The engine's
   breathing (`volumetric_map`, by speed and manifold pressure) and its port film by load
   (`fuel_film_map`) are the PCM's own models of its engine, read from the image, so what
   the PCM expects on a tip-in is what the cylinders get: a step from idle in D pulls away.
   The PCM cranks, starts and idles the engine on its own fuel and spark. The calibration is
   drive-by-wire: the PCM commands the plate's rotation over a serial link to a separate
   throttle actuator control module, which answers with the plate's rotation and the pedal.
   The TPU's serial functions are `tpu::Kind`s like the others (`serial_out`: the bytes in
   parameter words go out on a host request, the channel interrupting when they are out;
   `serial_in`: a frame arriving lands in parameter words and interrupts), and the module is
   an `actuator::SerialThrottle` on the board, wholly data: which channels, where the command
   and the answer's fields sit, the frame check, the message number echoed, the plate's lag
   and its opening against rotation. Its plate is the engine's (`Engine::driven_plate`), so
   the PCM's idle control and the driver's pedal move the air. The ASIC's own output
   sequencing and dwell are not modelled (KNOWLEDGE §2b). The PCM's own circuit tests read
   what the board answers, so a board that leaves a chip silent shows as trouble codes: a
   QSPI device is chosen by its chip select pattern and, where the firmware drives one, a
   port C pin (`mc68336::PortPin`); chips that only report status are `mc68336::FixedSpi`
   (one word while selected — an output driver with no fault); the position chip answers
   its tooth only to a question of its own length; the cam's edges are counted
   (`crank32::EdgeCounter`) and a level bit can be a latch, read some teeth late. With
   those, the idling P59 fails none of the circuit tests of its references, drivers, coils,
   cam or EVAP sensor.
   A transmission the controller shifts itself (the P59's 4L80E: no TCU, the PCM drives its
   shift solenoids and converter clutch and reads its range switch and speed sensors) is
   hardware the board drives: `patina-re::drivetrain` is the converter (`Converter`, from
   the transmission definition's `[converter]`), its lock-up clutch, a gearbox whose gear is
   whatever the solenoids select by the definition's `[solenoids]` table (a change shifting
   over its time), and the chassis's road load. The board's `[sim.board.transmission]` says
   where each solenoid's output bit is, which input pins each switch the selector moves puts
   at which levels, which TPU channel or frequency input carries each shaft's speed, and
   which PWM registers apply the clutch; the controller's `[sim] vehicle` names the
   transmission and chassis. Each 0.5 ms the rig steps the drivetrain with the engine's speed
   and the firmware's outputs, puts its load on the engine and its shafts' pulses on the
   sensors. The selector is `Rig32::set_lever`; the brake the drivetrain's. Nothing in it is
   GM's: a 4L60E is another definition, another board wires another gearbox.
3. **Controllers together**: an ECM and a TCU image on a virtual CAN bus (and real hardware
   through a CANable), to see whether they agree on gears, torque requests and faults before
   anything is flashed.

Every model is checked against captures from the vehicle; a gap in one shows as odd
behaviour, not an error, so results from levels 2–3 carry the models' limits with them.
