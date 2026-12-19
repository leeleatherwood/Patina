# Watch two controllers talk

**Status:** Works

In this tutorial you put an engine controller and a transmission controller on a simulated
CAN bus and drive them through a launch, a cruise and a stop. You see what goes wrong when a
transmission with more gears than the engine controller expects is fitted, and how Patina's
*virtual gears* fix it. You need no vehicle, adapter or image.

The vehicle is a 2011 Nissan Armada with its VK56DE V8 and its engine controller. The
controllers here are Patina's **behaviour models**: simplified stand-ins that act
on the bus the way the real controllers were observed to, built from their definitions.

## Before you start

- Patina built and installed: [Build and run Patina](build-and-run.md).

## 1. Drive with the transmission the engine controller knows

The truck's own 5-speed automatic:

```sh
patina sim --trans re5r05a
```

```text
   time   shift   on the bus   cut requested
  4.57s   1->2       1->2        35%
  9.56s   2->3       2->3        18%
…
Torque cuts applied:   4 of 4 upshifts
Invalid gear codes:    0
ECM thought reverse:   0.0 s while moving
ECM gears seen:        1 2 3 4 5
ECM DTCs:              none
```

Each line is a shift: the gear change, the gear numbers the transmission controller sent on
the bus, and how much engine torque it asked the engine controller to cut to smooth the
shift. At the end, the summary says what the engine controller made of it all. Everything
is clean: every upshift got its torque cut.

## 2. Fit a 9-speed that reports its real gears

```sh
patina sim --trans jr913e --true-gears
```

```text
 10.10s   6->7       6->7        18%
 10.51s   7->8       7->8        18%
 10.91s   8->9       8->9        18%
…
Torque cuts applied:   6 of 8 upshifts
Invalid gear codes:    284
ECM thought reverse:   15.7 s while moving
ECM gears seen:        R 1 2 3 4 5 6 7
```

The engine controller was built for transmissions of up to 7 gears. Its definition records
how it reads the gear code on the bus: 8 is not a gear it knows, so it reads it as 1st, and 9
is its code for reverse. So in 8th it believes the truck is in 1st, and in 9th that it is in
reverse. The shifts into 8th and 9th no longer look like upshifts, so it skips their torque
cuts.

## 3. Report virtual gears instead

```sh
patina sim --trans jr913e
```

```text
  9.70s   5->6       5->6        18%
 10.10s   6->7       5->6        18%
 10.51s   7->8       5->6        18%
 10.91s   8->9       5->6        18%
…
Torque cuts applied:   8 of 8 upshifts
Invalid gear codes:    0
ECM thought reverse:   0.0 s while moving
ECM gears seen:        1 2 3 4 5
```

Patina now has the transmission controller report every gear above 5th as 5th, and, during
an upshift, a target one gear above what it reports. The engine controller sees only gears
it understands, and every upshift still looks like one, so it applies every torque cut. That
is a *virtual gear*: the transmission controller is changed, and the engine controller is
left as it is. See [Virtual gears](../concepts/virtual-gears.md).

`--virtual-cap N` reports gears above N as N instead of 5.

## 4. Watch the bus itself

`patina monitor` decodes a CAN bus live, a real one through an adapter or this simulator:

```sh
patina monitor drive:jr913e --messages nissan-legacy-pt --seconds 12
```

Every second it prints each message on the bus, how often it is sent and its decoded
signals. Near the end of the launch:

```text
-- t=11.0s  6724 frames  7 IDs --
       160 ECM_PEDAL     100 Hz  torque_demand=13.5 torque_actual=13.5 pedal=3.0 pedal_complement=96.9
       174 TCU_GEAR      100 Hz  gear_target=6 gear_engaged=5 counter=13
       176 TCU_SPEEDS    100 Hz  output_speed=2212 turbine_speed=1507 counter=13
       177 TCU_SHIFT     100 Hz  torque_reduction=0.2 shift_type=4
       180 ECM_TORQUE    100 Hz  torque_actual=11.0 torque_demand=13.5 pedal=3.0 counter=14
       1F9 ECM_ENGINE    100 Hz  engine_speed=1672.6
       560 TCU_STATUS     10 Hz  atf_temp=70.0 ident_page=22 ident_data=190
```

`TCU_GEAR` shows the virtual gears at work: the transmission is in a gear above 5th, so it
reports 5 engaged and 6 as the target.

`--messages nissan-legacy-pt` decodes with the powertrain message set only. Without it,
Patina tries every message set it knows. An identifier that two sets use can then be decoded
with the wrong one.

## What you learned

- Patina can run controllers against each other before anything is changed on a vehicle.
- A controller's definition records how it reads what the others send, and its limits.
- Virtual gears let a transmission with more gears work with an engine controller that
  expects fewer, without changing the engine controller.

## Next

- [Channel URIs](../reference/channel-uris.md): the options of `drive:` and every other
  channel.
- [The simulator and the virtual car](../concepts/simulator.md): Patina's other way of
  simulating, which runs a controller's own software.
