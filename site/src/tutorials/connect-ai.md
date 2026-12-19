# Connect your AI client

**Status:** Works

In this tutorial you connect an AI client to Patina, give it sensible permissions, and watch
it read and edit a table in the desktop app. Patina has no chat window of its own: you talk to
your AI in the client you already use, and the AI works through Patina's tools. See
[The chat directs the GUI](../concepts/chat-directs-gui.md).

## Before you start

- Patina built and installed: [Build and run Patina](build-and-run.md).
- A tune project open in the desktop app. The one from
  [Your first tune project](first-tune-project.md) is ideal.
- One of Claude Code, VS Code (with an AI agent that uses MCP tools) or Claude Desktop.

While the desktop app is open, it serves Patina's MCP server at
`http://127.0.0.1:7878/mcp`. Only programs on your own computer can reach it.

## 1. Connect the client

### Claude Code

```sh
claude mcp add --transport http patina http://127.0.0.1:7878/mcp
```

Start Claude Code and type `/mcp` to check that `patina` is connected.

### VS Code

Add Patina to `.vscode/mcp.json` in your workspace:

```json
{
  "servers": {
    "patina": { "type": "http", "url": "http://127.0.0.1:7878/mcp" }
  }
}
```

### Claude Desktop

Claude Desktop starts its servers itself, so it runs `patina mcp`. That command passes
everything on to the desktop app's server when the app is open, and starts an engine of its
own (`patina engine`, stopped when Claude Desktop goes) when it is not. Add Patina to Claude Desktop's
`claude_desktop_config.json`, with the full path of `patina` and of the repository's `defs`
folder:

```json
{
  "mcpServers": {
    "patina": {
      "command": "C:\\Users\\YOU\\.cargo\\bin\\patina.exe",
      "args": ["mcp"],
      "env": { "PATINA_DEFS": "C:\\path\\to\\patina\\defs" }
    }
  }
}
```

Restart Claude Desktop after saving the file.

## 2. Set permissions

Your AI client, not Patina, decides which tools the AI may use without asking. Patina makes
that easy: every tool belongs to a tier by what it can change, and `patina permissions`
prints a Claude Code profile built from those tiers.

```sh
patina permissions
```

```text
{
  "permissions": {
    "allow": [
      "mcp__patina__status",
      "mcp__patina__list_tables",
      "mcp__patina__read_table",
…
```

It allows everything that only reads, analyses or edits the draft, and asks before anything
that connects to a vehicle or changes what a controller stores. Merge it into
`.claude/settings.json` in your project, or `~/.claude/settings.json` for every project. If
you named the server something other than `patina`, pass that name: `patina permissions
NAME`. See [Permissions and tool tiers](../concepts/permissions.md).

## 3. Let the AI work

Keep the desktop app where you can see it, and ask your AI:

> List the tables in Patina, then read the main spark table and tell me where it gives the
> most advance.

The AI calls `list_tables` and `read_table`. Nothing changes.

Now ask for an edit:

> Lower the main spark table by half a degree at the two highest manifold pressures above
> 4000 rpm, and say why.

The AI calls `edit_table`. The cells change in the desktop app as you watch, and **HISTORY**
lists the change with the AI's reason. Patina refuses an edit that comes without a reason,
and any value outside the table's limits.

The AI's edit is like yours: **Edit › Undo** does not undo it (that only undoes your own
changes), but the **Undo** next to it in **HISTORY** does. Save a version when you like the
result.

## What you learned

- One Patina session is shared by you, the desktop app and the AI. An edit from any of them
  shows in all of them.
- Every AI edit carries a reason and stays in the history.
- Your client's permission settings decide how much the AI may do on its own.

## Next

- [MCP tools](../reference/mcp-tools.md): everything an AI can do in Patina.
- [Watch two controllers talk](simulator.md) in Patina's simulator.
