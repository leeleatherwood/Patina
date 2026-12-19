# Read enhanced (vendor) data

**Status:** Simulator only; Nissan engine controllers only

Beyond the standard OBD-II values, controllers hold their maker's own diagnostic data. Patina
reads it for makers it has a provider for: today Nissan, whose engine controllers answer about
196 extra values once their enhanced session is open.

> [!NOTE]
> One Nissan value is named so far (DID 1209, mass air flow). The rest are shown as raw bytes
> until each is identified.

## What the enhanced session does

The maker's data is behind a diagnostic session switch (Nissan's `10 C0`). It is not security
access, and it changes nothing stored in the controller. But while it is held:

- it applies only to the one module it was opened on;
- on some controllers, the standard OBD-II values stop answering. On the Nissan engine
  controller, a standard PID request is refused until the session is closed.

Patina keeps the session alive while you read, and lets it lapse when you close it: the
module returns to its default session when the session times out.

## In the desktop app

1. Connect in the scan tool, as in [Read live data and trouble codes](scan-vehicle.md), and
   pick the module.
2. Open **Enhanced** and click **Open enhanced session**.

   Patina lists every value the module answers: named ones decoded with their unit, the rest
   as raw bytes.

3. Click **Close session** when done.

## With your AI

The AI opens the session with `open_enhanced_session`, naming the module (vehicle tier:
your client asks you first), reads with `read_enhanced`, and closes with
`close_enhanced_session`.

On the virtual car, DID 1209 read 5.29 g/s at idle.

## Related

- [MCP tools: `read_enhanced`](../reference/mcp-tools.md#read_enhanced)
- [Read live data and trouble codes](scan-vehicle.md)
