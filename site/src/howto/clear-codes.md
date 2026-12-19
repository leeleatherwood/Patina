# Clear trouble codes

**Status:** Simulator only

How to clear one module's trouble codes, in the desktop app or through your AI.

> [!WARNING]
> Clearing cannot be undone. It erases the module's stored and pending codes, its freeze
> frame, and its readiness monitors. With the monitors reset, the vehicle fails an emissions
> inspection until they complete again over several drive cycles. Permanent codes stay until
> the module erases them itself. Many modules refuse to clear with the engine running.

Read the codes and the freeze frame first, and write them down: once cleared, they are gone.

## In the desktop app

1. Connect in the scan tool, as in [Read live data and trouble codes](scan-vehicle.md), and
   pick the module.
2. Open **Trouble codes**.
3. Click **Clear codes**.

There is no confirmation: the codes are cleared at once, for the chosen module only. The
**Activity** view records the clear.

## With your AI

`clear_trouble_codes` is in the write tier, so with the suggested permissions your client
asks you before it runs. The call must state exactly what it will do, and the approval
prompt shows it:

| Argument | Must be |
|---|---|
| `channel` | the connected channel, so you see which vehicle |
| `module` | the one module to clear, such as `7E8`. A clear is never broadcast |
| `codes` | exactly the stored and pending codes that module reports now; `[]` if none |
| `erases` | all three of `trouble_codes`, `freeze_frame` and `readiness_monitors` |

Patina reads the module's codes again just before clearing, and clears nothing if anything
differs:

```text
nothing cleared: module 7E8's stored and pending codes are now ["P0603"], not the codes given; read them again and pass exactly those
```

```text
nothing cleared: erases must name everything the clear erases (trouble_codes, freeze_frame, readiness_monitors); missing freeze_frame
```

When it succeeds, the answer lists the codes cleared and the module's codes and readiness
afterwards.

## Related

- [Permissions and tool tiers](../concepts/permissions.md)
- [Safety and the law](../start/safety.md#the-law): clearing codes before an inspection can
  be unlawful.
