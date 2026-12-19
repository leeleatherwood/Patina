# Reflash a controller (simulator only)

**Status:** Simulator only. Patina has never written to a real controller

How Patina reads a controller's whole image over its bus and writes a new one through the
controller's own boot loader. Today one flash method exists, for one family of Nissan engine
controllers, and it has been run only against the emulated controller in Patina's virtual
car.

> [!CAUTION]
> Do not use this on a real vehicle yet. A failed reflash can leave a controller unable to
> start. Read [Safety and the law](../start/safety.md) first.

## Before you start

- A controller whose definition names a flash method. `patina flash` lists them:

  ```sh
  patina flash
  ```

  ```text
  Flash methods: nissan-ncs-can
    nissan-ecm-vk56de-armada-2011        nissan-ncs-can [[O]], writes 0x8200..0x100000
  ```

- A channel to the controller that may transmit (`mode=normal`). For the
  [virtual car](virtual-car.md): `tcp:127.0.0.1:35000?mode=normal`, with the key on and the
  engine stopped.
- The image to write, built and checked: [Build and export an image](build-image.md) or
  [Apply a patch to an image](apply-patch.md).

## Read the controller

Reading erases and writes nothing. Patina finds the controller by asking each flash method for
its software, reads the whole image, and checks that it holds the expected software and that
every checksum holds.

- **In the desktop app**: **Flash › Read Vehicle…**, and under *On the vehicle* choose
  **SLCAN serial** for a CANable or **SLCAN over TCP** for the virtual car. Give its **Port**
  (`COM5`, or `127.0.0.1:35000`) and click **Read**. The image read becomes the stock version of a new tune
  project.
- **From your AI**: `read_controller`, on the connection `connect_vehicle` opened (vehicle
  tier, so your client asks you first).
- **From the command line**:

  ```sh
  patina flash read "tcp:127.0.0.1:35000?mode=normal" --out backup.bin
  ```

## Look at an unknown controller

Patina reads a whole image only from a controller whose software it recognizes. To find out
whether another controller is read the same way, ask for a few bytes with a known definition's
flash method:

```sh
patina flash memory "tcp:127.0.0.1:35000?mode=normal" --controller nissan-ecm-vk56de-armada-2011 --address 0x7000 --size 16
```

```text
Engine speed: 0 rpm
Reading as nissan-ecm-vk56de-armada-2011, method nissan-ncs-can; the controller on the channel is not identified.
00007000  39 47 43 34 42 01 41 06 04 00 00 00 00 00 00 00  9GC4B.A.........
```

A controller that is not read this way refuses, and the error names the request and the code.
The definition also says which module is asked. To try another one on the same bus, such as a
transmission controller, add `--module` with its id from `patina identify` (`--module 7E9`).

If it refuses the request itself, its family may read in another form. `--param` sets one of the
method's [settings](../reference/definitions/controllers.md) for this read, for example
`--param read_address_bytes=3` for the shorter KWP2000 request, `--param read_alfid=true` for the
UDS form with a format byte, or `--param "read_sessions = [0xc0, 0x40]"` to enter other sessions
first.

To see which sessions a module even has, and whether it reads in any of them, map it:

```sh
patina flash probe "tcp:127.0.0.1:35000?mode=normal" --module 7E9
```

It enters each session (service 10) and reports how the module answers a read (service 23) in
each. It switches sessions, which lapse on their own, and reads no memory.

Once a controller answers, `--out` reads a longer stretch into a new file:

```sh
patina flash memory "tcp:127.0.0.1:35000?mode=normal" --controller nissan-ecm-vk56de-armada-2011 --address 0 --size 0x100000 --out read.bin
```

What has been read is kept in `read.bin.part`. If the read stops, run the same command again: it
checks that the controller still holds what was kept, and goes on from there. The last bytes of
every 4 KB are read twice and must agree. Patina does not know this software, so it does not
check its checksums. An image can hold the VIN and immobilizer data: look before you share it.

Your AI looks at a few bytes the same way with `read_memory` (vehicle tier). Nothing is erased or written, but the
controller is moved into the diagnostic sessions the method uses, and it may store a code or
light a warning. Patina refuses if the vehicle reports engine speed. Stay in flash and RAM:
reading a peripheral's registers can have effects.

## Write a new image

Every way of writing shows the plan first and runs only what was shown: the controller and
its flash method, the channel, the image and its SHA-256, the area erased, and where the
backup goes.

### In the desktop app

1. With the project open, choose **Flash › Write Vehicle…**.
2. Choose the interface under *On the vehicle* and its **Port**, the **Version** to write
   and the **Controller**, and say in **Prediction** what the next drive or log should show.
3. Click **Prepare write…**. Patina connects, builds the version, checks it, and shows the
   plan under **Write this?**.
4. Check it, then click **Write to the controller**. Progress is shown while it runs; do not
   interrupt it.

The backup goes into the project, under `.patina/backups/`, and the project records which
version the controller now holds.

### From your AI

`prepare_write` lays the plan out (draft tier: it touches no vehicle), then
`write_controller` must carry the plan's fields unchanged (write tier: your client asks you
first, and the approval prompt shows the plan). See
[Permissions and tool tiers](../concepts/permissions.md).

### From the command line

1. Run the write without `--confirm`. Patina checks the image and says what it will do,
   without touching the controller:

   ```sh
   patina flash write "tcp:127.0.0.1:35000?mode=normal" --file 9GC4B-8gear.bin --backup backup.bin
   ```

   ```text
   Nissan ECM, VK56DE (2011 Armada) (nissan-ecm-vk56de-armada-2011), method nissan-ncs-can [[O]]
   9GC4B-8gear.bin: SHA-256 63e72617…; its software and sums check.
   Writing it erases 0x8200..0x100000 of the controller and writes the image there.
   To go ahead, run again with --confirm 63e72617…
   ```

2. Check that this is the image you mean to write, then run the same command again with
   `--confirm` and the full SHA-256 it printed. Any other hash is refused before a single
   frame is sent.

### What every write does

1. Reads the controller's current image, checks it, and stores it as the backup before
   anything is erased.
2. Checks that everything outside the part it will write already matches the controller.
3. Unlocks the controller's boot loader, erases, writes, and has the controller verify.
4. Reads the controller back and compares it with the image, apart from the areas the boot
   loader itself keeps.

While a read or write runs, the diagnostic connection is busy: other requests are refused,
not queued. A read or write cannot be cancelled once it has started.

## If a write stops

A write that stops after the erase (the cable pulled, power lost, a tester too slow for the
boot loader) leaves the controller with no program: it boots into its boot loader and stays
there. The boot loader refuses reads, so Patina can neither read the controller nor tell what
it is, but it can write it again. The backup the stopped write kept stands for what the
controller held. Name the controller, and give the image and that backup:

```sh
patina flash recover URI --controller ID --file IMAGE.bin --backup BACKUP.bin
```

Without `--confirm`, it prints the image's SHA-256 and what it will do. Run it again with
`--confirm SHA256` to write. Recovery makes the same checks as a write: the image's software
and checksums, and nothing outside the written span differing from the backup. It refuses a
controller that still answers reads, since one that can be read should be written normally.
It reads the image back at the end.

The VK56DE ECM's boot loader resets itself if a consecutive frame comes about 15 ms or more
after its flow control. Use an interface that answers within a few milliseconds.

## Timing

Against the virtual car in real time, a full backup and write takes about half an hour, as
it would on a vehicle: the image crosses the bus a few dozen bytes at a time. For
development, the `reflash` example runs the same flash engine in lockstep with the emulated
controller, which passes time only while Patina waits. Every wait counts the controller's
time, not the computer's, so two runs are the same exchange to the cycle, however fast the
computer is. It reads the backup, writes the 8-gear patched image, and reads it back:

```sh
cargo run --release -p patina-virtual --example reflash -- 9GC4B.bin --backup backup.bin
```

```text
flashed 1015296 bytes; backup ea261894…; read back a15bfad0… (171 bytes differ from the image, all in the loader's own spans)
```

That run took about four minutes on a desktop PC.

## Related

- [Safety and the law](../start/safety.md#what-patina-checks)
- [Command line: flash methods](../reference/command-line.md#flash-methods)
