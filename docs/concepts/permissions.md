# Permissions and tool tiers

Who may do what is decided in your AI client, not in Patina. Claude Code has permission
modes and allow, ask and deny rules per tool; VS Code and Claude Desktop ask before tool
calls. Patina does not add a second permission system. Instead it makes yours work well.

## One tool per kind of risk

Reading, editing the draft, connecting to a vehicle and changing what a controller stores are
never the same tool. "Allow reads, ask before anything that touches the vehicle" is therefore
just a list of tool names. Tool names say what they do: `write_controller`, not `apply`.

Every tool belongs to one **tier**:

| Tier | What its tools do | Suggested rule |
|---|---|---|
| **Observe** | read the session, the definitions or a vehicle; the vehicle only answers | allow |
| **Analyze** | compute without changing anything: image analysis, simulation | allow |
| **Draft** | change the session's draft or a project's files; never a vehicle | allow |
| **Vehicle** | connect to a vehicle, or change a controller's diagnostic session; erase nothing | ask |
| **Write** | change or erase what a controller stores | ask |

The tier sets the hints each tool reports to your client (read-only, destructive). The
[MCP tools](../reference/mcp-tools.md) reference lists every tool by tier, and
`patina permissions` prints a Claude Code profile with the suggested rules. You can loosen or
tighten it in your client, up to letting the AI work entirely on its own.

## The prompt shows what will happen

When your client asks you to approve a tool call, it shows the call's arguments. Patina makes
those arguments say exactly what will happen, and refuses to do anything else:

- **Clearing trouble codes** (`clear_trouble_codes`) must name the channel, the one module,
  exactly the codes that module reports at that moment, and what else is erased (the freeze
  frame and the readiness monitors). Patina reads the codes again first and clears nothing if
  anything differs.
- **Writing to a controller** takes two calls. `prepare_write` lays out the plan without
  touching the vehicle: the controller and its flash method, the channel, the image file and
  its SHA-256, where the backup goes, a summary a person can check, and a prediction of what
  the write will do. `write_controller` must then carry every one of those fields. It is
  refused if any differs, if the image file no longer has that hash, or if the connection is
  not that channel. Approving a prompt can never authorise more than it showed.

The desktop app works the same way for a person: **Flash › Write Vehicle…** lays out the
plan, shows it under **Write this?**, and writes only that.

## What Patina enforces whoever asks

Permissions decide who may act. Some things hold whoever acts and whatever was approved, and
Patina checks them itself:

- values outside a table's limits are refused;
- an AI's edit must give its reason;
- a built image must pass every check;
- a reflash needs the confirmed image, a backup first, and a read-back after.

See [Safety and the law](../start/safety.md#what-patina-checks).

A table's limits come from its definition. `update_definition` (draft tier) replaces a
project's definition, limits included, so it can widen them. Treat it as a tool that can.

## Related

- [Connect your AI client](../tutorials/connect-ai.md)
- [The chat directs the GUI](chat-directs-gui.md)
