# Glossary

The terms this site uses, in alphabetical order. Each links to the page that explains it.

| Term | Meaning |
|---|---|
| **Adapter** | The hardware or program that connects Patina to a bus, such as a CANable or the virtual car's socket. Named by a [channel URI](channel-uris.md). |
| **Boot loader** | The small program in a controller that rewrites its flash memory. Patina reflashes through the controller's own boot loader. See [Reflash a controller](../howto/reflash.md). |
| **Bring-up** | Getting a controller's own software running on an emulated board well enough to test against. See [Bring up a controller in the simulator](../howto/bring-up.md). |
| **Build** | An image made from a version of a tune project, after every check has passed. See [Build and export an image](../howto/build-image.md). |
| **CAN** | Controller Area Network: the bus most controllers since about 2008 talk on. |
| **CANable** | A low-cost USB adapter for CAN, which Patina reaches as `slcan:`. See [Monitor a CAN bus with a CANable](../howto/monitor-can.md). |
| **Channel URI** | A short text naming a bus connection and its options, such as `slcan:COM5` or `tcp:127.0.0.1:35000`. See [Channel URIs](channel-uris.md). |
| **Checksum** | A value stored in an image that the controller checks at start-up. Patina recomputes it whenever it builds an image. |
| **Controller** | An electronic control unit: the engine controller (ECM), the transmission controller (TCU), or one that does both (PCM). |
| **Definition** | A data file in `defs/` describing one engine, transmission, controller, vehicle, message set or patch. See [Definitions and vendor crates](../concepts/definitions.md). |
| **DID** | Data identifier: the number of one value in a maker's enhanced diagnostic data. See [Read enhanced (vendor) data](../howto/enhanced-data.md). |
| **Draft** | The calibration tables being worked on in the current session, before they are saved as a version. See [How Patina fits together](../concepts/architecture.md#the-session). |
| **DTC** | Diagnostic trouble code, such as P0101. See [Read live data and trouble codes](../howto/scan-vehicle.md). |
| **ECM** | Engine control module: the engine controller. |
| **Engine (Patina's)** | The Patina process that holds the session, the definitions and the vehicle connection, and serves MCP. Not the vehicle's engine. See [How Patina fits together](../concepts/architecture.md). |
| **Enhanced data** | A maker's own diagnostic values, beyond the standard OBD-II ones. See [Read enhanced (vendor) data](../howto/enhanced-data.md). |
| **Evidence grade** | How a fact is known: [M] manual, [O] observed, [I] inferred, [D] derived, [W] web-unverified. See [Evidence grades](../concepts/evidence-grades.md). |
| **Family** | Controllers that behave alike on the bus and reflash alike, such as one maker's engine controllers of one era. Code handles families; definitions name the members. See [Definitions and vendor crates](../concepts/definitions.md). |
| **Flash method** | The steps that read or write one family of controllers over its bus. See [Reflash a controller](../howto/reflash.md). |
| **Freeze frame** | The values a controller stored when a trouble code set. |
| **Image** | The whole content of a controller's flash memory, as a file (`.bin`): its software and its calibration. |
| **J1850 VPW** | The older bus GM vehicles use for diagnostics, before CAN. |
| **Journal** | The record of every change made in a session, one event per line, from which the session can be replayed. See [How Patina fits together](../concepts/architecture.md#the-session). |
| **Listen-only** | A channel that receives but never transmits; every CAN and J1850 channel opens this way unless its URI says `mode=normal`. See [Channel URIs](channel-uris.md). |
| **MCP** | Model Context Protocol: how AI clients such as Claude Code, VS Code and Claude Desktop call Patina's tools. See [Connect your AI client](../tutorials/connect-ai.md). |
| **MDF 4** | ASAM's measurement data format, which Patina writes logs in. Other tools read it: asammdf, CANape, python-can. |
| **OBD-II** | The standard diagnostic interface and values every vehicle sold in the US since 1996 answers. See [Diagnostics](../howto/diagnostics.md). |
| **Patch** | A change to a controller's software, not only its tables: given bytes at given places, for one exact software version. See [Apply a patch to an image](../howto/apply-patch.md). |
| **PCM** | Powertrain control module: one controller for engine and transmission. |
| **PID** | Parameter identifier: the number of one standard OBD-II value, such as PID 0C for engine speed. |
| **Project** | A folder holding one vehicle's or controller's images, builds, notes and Patina's state for it. See [Projects and where Patina keeps things](../concepts/projects.md). |
| **Proposal** | A set of edits an AI suggests, with its evidence and prediction, for a person to accept or reject. See [The chat directs the GUI](../concepts/chat-directs-gui.md). |
| **Readiness monitor** | A controller's self-test of an emissions system; it must complete before an inspection passes. See [Make the readiness monitors complete in the simulator](../howto/monitors.md). |
| **Simulation session** | An emulated controller kept open across MCP calls, run step by step by an AI. See [The simulator and the virtual car](../concepts/simulator.md#simulation-sessions). |
| **Standard table** | A calibration table in Patina's one form: the same meaning and unit whatever controller holds it. See [Standard tables and units](../concepts/standard-tables.md). |
| **Stock** | The image a controller came with from the factory, kept unchanged in every tune project. |
| **TCU** | Transmission control unit: the transmission controller. |
| **Tier** | The kind of risk an MCP tool carries: Observe, Analyze, Draft, Vehicle or Write. See [Permissions and tool tiers](../concepts/permissions.md). |
| **Tune project** | A project in git that keeps a controller's stock image, every version and variant, builds and flash history. See [Tune projects](../concepts/tune-projects.md). |
| **Variant** | A separate line of versions in a tune project, such as a summer tune and an E85 tune. See [Manage versions and variants](../howto/versions.md). |
| **Vendor crate** | The code for one maker's families of controllers: their behaviour on the bus, flash methods and enhanced data. See [Definitions and vendor crates](../concepts/definitions.md). |
| **Version** | A saved state of a tune project's tables, with a description. See [Manage versions and variants](../howto/versions.md). |
| **Virtual car** | A controller's own software running on an emulated board, turning a simulated engine, in real time (`patina-bench`). See [The simulator and the virtual car](../concepts/simulator.md). |
| **Virtual gears** | Gear numbers a transmission controller reports so an engine controller built for another transmission understands them. See [Virtual gears](../concepts/virtual-gears.md). |
| **Write plan** | What a write to a controller will do, prepared and shown for approval; the write runs only if it matches. See [Permissions and tool tiers](../concepts/permissions.md). |
| **XDF** | TunerPro's definition file format. See [Read an image through TunerPro](../howto/read-tunerpro.md). |
