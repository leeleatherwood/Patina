# Virtual gears

When a transmission is swapped into a vehicle, its controller and the engine controller have
to understand each other on the bus. The engine controller listens for the gear the
transmission is in and for torque cuts during shifts. It was built for one transmission, and
what it understands is limited by that.

A **virtual gear** is a gear number the transmission controller reports so the engine
controller understands it, instead of the true one. The engine controller is left as it is.

## The problem

An engine controller built for transmissions of up to 7 gears reads the gear code on the bus
with a small table: codes 1 to 7 are gears, 9 is reverse, 0 and 10 are park or neutral, and
anything else is read as 1st.
Put a 9-speed behind it, reporting its true gears, and in 8th the engine controller thinks the
vehicle is in 1st; in 9th, in reverse. Worse, the shifts into 8th and 9th no longer look like
upshifts, so it skips the torque cut that smooths them.
[Watch two controllers talk](../tutorials/simulator.md) shows this in the simulator.

## The rule

The engine controller needs only coarse gear information: park or neutral against in gear, a
shift in progress and its direction, low gears against high. So the transmission controller
reports:

- every gear above a **cap** as the cap (5, say: 6th to 9th all read as 5th);
- during an upshift, a target one above the gear it reports, so the engine controller still
  sees an upshift and applies the torque cut.

The cap is the highest gear the engine controller handles well. For the Nissan engine
controller in Patina's definitions it is 5, the size of its gear ratio table.

## Other ways to make two controllers agree

Virtual gears are the cheapest option, not the only one:

| Option | What changes | When it fits |
|---|---|---|
| **Report within the receiver's range** (virtual gears) | the sending controller's software | the receiver needs only a plausible value |
| **Teach the receiver** | the receiving controller's software, as a patch | the receiver must act on true values, such as a ratio per gear |
| **Teach the sender** | the sending controller's software | the sender can be given a new message format |
| **Translate** | a small module between them | neither controller's software can be changed |

Patina's definitions include one patch of the second kind: it teaches one Nissan engine
controller's software to read gears 1 to 8 (`nissan-9gc4b-8gear`, in
[Known hardware](../reference/known-hardware.md#patches)). It has been tried only in the
simulator.

## Status

Virtual gears work in Patina's simulator. No transmission controller has yet been
reprogrammed to report them.

## Related

- [The simulator and the virtual car](simulator.md)
- [Nissan ECM ↔ TCU interface](../kb/nissan-ecm-tcu.md): the evidence, and the 8-gear patch
