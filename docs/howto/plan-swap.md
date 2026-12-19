# Plan a drivetrain swap

**Status:** Simulator only; no swap has been made on a vehicle with Patina

How to work out, before anything is flashed, what has to change for controllers that were
never meant to meet to work together: an engine from one vehicle with a transmission from
another, or a newer controller in an older vehicle. A swap is a negotiation between
controllers. Patina's job is to show what each side believes and what has to change.

## 1. Answer the basic questions

1. **Who controls what?** One powertrain controller for engine and transmission, or two
   apart? If one, the donor's transmission logic is already in its engine controller's image.
2. **Can they hear each other at all?** Bus type, speed and addressing must match. A J1850-only
   controller cannot talk to a CAN-only one: that needs another generation of controller, or a
   translator.
3. **What do they exchange?** Which messages each side sends and expects, their layout, ranges,
   counters, checksums and timeouts.
4. **What does each assume about the other?** Gear count, ratios, torque requests and their
   units, how engine torque is reported, the selector, where speeds come from.
5. **Security.** Immobilizer pairing, VIN checks, signed updates, read protection.
6. **The physical side.** Speed sensors and their pulses per turn, range switch coding,
   solenoids, park lock, wiring.

## 2. Identify both images

For each controller, find out which software it runs and what it was built for. The
calibration says it: a gear-ratio table matched against the transmissions in
[Known hardware](../reference/known-hardware.md#transmissions) names the transmission, and
final drive, tire size and injector size do the same for the rest. A file name or a forum
label is only a hint.

## 3. Decode both sides

Ask your AI to compare what the two controllers send and expect, with the analysis tools
from [Decipher an image with no definition](decipher-image.md):

- `find_can_messages` lists the messages each image sends and receives. Given a second image
  (`other_image`), it compares them: what an engine controller built for one transmission exchanges
  against one built for another.
- `find_can_messages` with `trace` follows each received message into the code: where each byte is
  stored and what it is compared with. Given a second image, it shows the differences byte by
  byte.
- `trace_variable` shows what the code does with a stored value.

For every signal the other side sends, record the range the receiver accepts, what it does
outside that range, and which values change its behaviour. The decisive findings are usually
range limits: a receiver that accepts gears 1 to 7 reads an 8th gear as its default, which
can be a valid gear with another meaning.

## 4. Choose the cheapest fix

| Option | What changes | When it fits |
|---|---|---|
| **Report within the receiver's range** ([virtual gears](../concepts/virtual-gears.md)) | the sender's calibration or code | the receiver only needs a plausible value |
| **Teach the receiver** | the receiver's code, as a [patch](apply-patch.md) | it must act on true values, such as a ratio per gear |
| **Teach the sender** | the sender's code | the sender can be given a new message format |
| **Translate** | a small module between them | neither image can be changed |

## 5. Prove it in the simulator

1. Put both sides on one bus: the real software where you have an image
   ([the virtual car](virtual-car.md)), a behaviour model from the definition where you do not.
   A planned build is a vehicle definition with `variant_of` naming the vehicle it varies.
2. Run the same drive with each option and compare, gear by gear and event by event: what the
   receiver believes, what it does (torque cuts, shift and lock-up requests, limits), and
   which faults it sets. Run the technician checks (`patina-bench IMAGE --check`).
3. Write a code change as a **patch definition**: for each site, the bytes expected and the
   bytes written, the software it applies to, and the checksums to recompute. It refuses any
   other image. To carry it to another software version, find each site again by its code,
   not its address.
4. Only then flash, and record the first real drive: both sides' messages, what the receiver
   reports over diagnostics, and any faults, to confirm what the simulator predicted.

## Related

- [Watch two controllers talk](../tutorials/simulator.md)
- [Virtual gears](../concepts/virtual-gears.md)
