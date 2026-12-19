# The simulator and the virtual car

Patina can run controllers before anything is changed on a vehicle, in two ways. They answer
different questions.

| | Behaviour simulation | The virtual car |
|---|---|---|
| **What runs** | Patina's own models of how controllers act on the bus | the controller's own software, on an emulated board |
| **What you need** | nothing: it is built from definitions | an image of a supported controller |
| **What it answers** | do these controllers agree on the bus? | what does this software do with this engine, these inputs, this change? |
| **How you run it** | `patina sim`, or the `drive:` channel | `patina-bench`, or a simulation session over MCP |

## Behaviour simulation

A behaviour model is a simplified stand-in for a controller, written in a vendor crate: it
sends and reads the messages the real controller was observed to, decides as the definition
says (which gear codes it understands, when it cuts torque) and reports faults. A generic
engine, gearbox and vehicle around them come from the engine, transmission and vehicle
definitions.

It runs fast and needs no image, so it is the place to try an idea about a swap:
[Watch two controllers talk](../tutorials/simulator.md) does exactly that. Its answers are
only as good as the models, which leave out everything the definitions do not describe.

## The virtual car

The virtual car runs a controller's own software, unchanged, on an emulated processor and
board, turning a simulated engine. It is a program of its own, `patina-bench`, run in real
time:

- **The driver's seat**: key, starter, pedal, selector, brake, load and the conditions the
  sensors report.
- **The inside view**: engine speed, throttle, each cylinder's injection and spark as the
  software commands them, every bus message, and named values in the controller's memory.
- **One link out**: its diagnostic connector, served on a local socket
  (`tcp:127.0.0.1:35000` on CAN, `vpw:127.0.0.1:35000` on J1850). Patina connects to it as
  it would to an adapter on a real vehicle and sees only what a real connection shows.

The controller keeps its memory between runs, as a real one does: learned values, stored
trouble codes and counters carry over to the next drive. A reflashed controller keeps its new
software.

Today two controllers run this way: a Nissan VK56DE engine controller (software 9GC4B) and a
GM P59 (operating system 12587603), each with its engine, and the P59 also shifting its
4L80E transmission. Patina does not include their images: you need your own.

### Simulation sessions

Your AI can run the same controllers without the bench window, through the `sim_` MCP tools.
A simulation session keeps one emulated controller open across calls. Emulated time moves
only when the AI runs it, so every run can be repeated exactly. It can save a checkpoint at
one moment and try several inputs from there, watch memory, read trouble codes over the
diagnostic wire, and send raw frames for protocol work. Sessions run every chip Patina
emulates, and can also run a bare chip for an image no definition describes yet. This is how
controllers are brought up: see [Bring up a controller in the simulator](../howto/bring-up.md).

### What is real and what is invented

The software is real; the board and the engine around it are models. What a model needs and
nothing documents (an engine's friction, a sensor's exact curve before it is measured) is
invented, graded **[I]** and kept as small as possible. Where a controller holds its own model
of the engine, such as its volumetric efficiency table, the simulated engine uses that.

So the virtual car shows what the software does with the inputs it gets. It does not prove
how a real engine will respond. Results are checked against captures from real vehicles as
those become available.

## Related

- [Run the virtual car](../howto/virtual-car.md)
- [Bring up a controller in the simulator](../howto/bring-up.md)
- [What works today](../start/what-works-today.md)
- [Channel URIs](../reference/channel-uris.md)
