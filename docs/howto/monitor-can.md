# Monitor a CAN bus with a CANable

**Status:** Simulator only

How to watch a vehicle's CAN bus live, decode the messages Patina knows, and record
everything to a file. Patina only listens: nothing is sent on the bus.

> [!NOTE]
> Patina's CANable driver has been tested against a simulated adapter, not yet on a real
> vehicle.

## Before you start

- A CANable (or another SLCAN adapter) with its stock SLCAN firmware.
- A lead from the vehicle's OBD-II port to the adapter: CAN high on pin 6, CAN low on pin 14,
  signal ground on pin 5.
- The adapter's termination jumper **off**: the vehicle's bus is already terminated.

## Steps

1. Plug the adapter into your computer and find its port:

   ```sh
   patina ports
   ```

   It lists the serial ports and what each looks like. On Windows the CANable is a `COM`
   port; on Linux, `/dev/ttyACM0` or similar.

2. Turn the ignition on, then start monitoring:

   ```sh
   patina monitor slcan:COM5 --log first-drive.mf4
   ```

3. Press **Ctrl+C** to stop.

Every second, Patina prints each identifier on the bus, how often it is sent, and its decoded
signals where a message set describes it:

```text
-- t=11.0s  6736 frames  7 IDs --
       174 TCU_GEAR      100 Hz  gear_target=6 gear_engaged=5 counter=15
       176 TCU_SPEEDS    100 Hz  output_speed=2204 turbine_speed=1369 counter=15
…
```

## Options

| Option | Does |
|---|---|
| `--log FILE` | write every frame to `FILE`. A `.mf4` file is MDF 4, ASAM's measurement format: the frames in its bus-logging layout, and the decoded signals of each message the message sets describe, from the moment it is first seen. Any other name gets candump `-l` format |
| `--messages SET` | decode with this message set only. Use it when you know the vehicle: without it, Patina tries every set, and an identifier two sets use may be decoded with the wrong one |
| `--raw` | print every frame instead of a summary each second |
| `--seconds N`, `--count N` | stop after N seconds or N frames |
| `--quiet` | print only the totals at the end |

The bus runs at 500 kbit/s unless the URI says otherwise: `slcan:COM5?bitrate=125k`. See
[Channel URIs](../reference/channel-uris.md). The message sets Patina has are listed in
[Known hardware](../reference/known-hardware.md#message-sets).

## Read the log

An `.mf4` log opens in Patina with **File › Open log…** (see
[Play back a log](scan-vehicle.md#play-back-a-log)), showing the decoded signals. Other tools
read it as CAN traffic: asammdf, CANape, the MATLAB Vehicle Network Toolbox, python-can. The
file is written as it goes and is whole up to its last second, so unplugging the adapter or
a crash loses at most that second. Decoding uses `--messages` like the summary does.

A candump log is plain text, one frame a line, for can-utils and tools that read candump.

## Try it without a vehicle

A simulated drive is a channel too:

```sh
patina monitor drive:jr913e --messages nissan-legacy-pt
```

See [Watch two controllers talk](../tutorials/simulator.md).

## If it goes wrong

| What you see | What to do |
|---|---|
| `No serial ports found` | Check the cable, and on Windows that the adapter's driver is installed |
| `could not open slcan:COM5` | Wrong port, or another program has it open. Close SavvyCAN or any other tool using the adapter |
| No frames | Ignition off, CAN high and low swapped, or the wrong bit rate |
