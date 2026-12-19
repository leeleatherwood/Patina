# How Patina fits together

Patina is one core with several front ends. Every front end, the AI included, works through
the core, so nothing can be done from one of them that the core has not checked.

## The engine and its front ends

At the centre is the **engine**: one process that holds the working session, Patina's
definitions and the connection to a vehicle. Only one program at a time can own a CAN
adapter, so the vehicle connection lives here, not in a front end.

```text
                        ┌── desktop app   tune by hand, watch every change
   Patina engine ───────┼── MCP           Claude Code, VS Code, Claude Desktop
   session, journal,    └── /events       a live stream of the session, for scripts
   definitions,
   vehicle connection
```

- **The desktop app** runs an engine inside itself. Starting the app is usually all you need:
  it also serves the engine's MCP server on `127.0.0.1:7878` for AI clients.
- **`patina engine`** runs an engine without a window, for an AI client or a script on its own.
- **`patina mcp`** is for AI clients that can only start a server themselves, such as Claude
  Desktop. It passes everything on to a running engine, or runs one while the client is
  connected.

Because there is only one session, an edit made by an AI appears in the desktop app as it is
made, and a change made in the app is what the AI reads next.

The rest of the `patina` command (reading and writing images, monitoring a bus, flashing,
simulating) runs on its own and does not need an engine.

## The session

The session holds the **draft**, the calibration tables being worked on, and everything that
happens to it. Every action, from a person in the app, an AI or a script, is checked by the
session and recorded as an **event**: who did it, when, what changed (before and after), why,
and what it was expected to do.

The events are written to a **journal**, one per line. The session's state is exactly what
replaying the journal gives, which is what makes these possible:

- the app redraws as each event arrives, so an AI's edit shows as it happens;
- every change can be undone, and undoing is itself a new event, refused if the cells have
  changed since;
- when Patina starts again, it carries on where it stopped.

The journal is `session.jsonl` in the active project's `.patina/` folder (see
[Projects and where Patina keeps things](projects.md)). Each saved version of a tune project
also keeps the journal of the changes it contains.

An accepted proposal's edits stay linked to it, so what it predicted can be checked against
later logs. Reads from a vehicle are not logged, and replaying a journal never reconnects to a
vehicle: the connection belongs to the engine, not the session.

People and AI use the same operations: set, fill, add, scale, interpolate and smooth, on a
range of cells. The AI has no powers the app does not have, and an AI's edit must say why it
was made.

## Code knows families, data knows members

Patina's core never names a specific engine, transmission, controller or maker. What is true
of particular hardware lives in two other places:

- **Definitions** (data): every fact that can be written down, such as message layouts, gear
  codes, ratios, where tables sit in an image, checksums.
- **Vendor crates** (code): behaviour that has to run, such as how a family of controllers
  acts on the bus, its reflash steps, its enhanced diagnostic data.

See [Definitions and vendor crates](definitions.md).

## Adapters and channels

Patina reaches a vehicle bus through an **adapter**, chosen by a
[channel URI](../reference/channel-uris.md) such as `slcan:COM5`. Tools are written against
the kind of bus (CAN, K-line, J1850), never against one adapter, so a new adapter works with
every tool. A channel opens listen-only unless its URI says `mode=normal`.

A simulated car is reached the same way: its diagnostic connector is served on a local
socket (`tcp:127.0.0.1:35000`), and Patina connects to it exactly as it would to an adapter
on a real vehicle.

## Related

- [The chat directs the GUI](chat-directs-gui.md)
- [Tune projects](tune-projects.md)
- [The simulator and the virtual car](simulator.md)
