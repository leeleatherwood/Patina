# The chat directs the GUI

Patina's desktop app has no chat panel. You talk to your AI in the client built for that,
such as Claude Code, VS Code or Claude Desktop, and the AI works through Patina's
[MCP tools](../reference/mcp-tools.md). The desktop app shows that work as it happens and is
where you make your own changes.

## Why

AI clients already do conversation well: they keep history, handle files, run other tools and
let you set what the AI may do. A chat panel inside Patina would be a weaker copy, and would
put a second set of permissions beside the ones you already use.

The desktop app is built for a tuner's own work first: tables, history, versions. It does not
need an AI to be useful.

## One direction

The chat directs the app; the app never directs the chat.

- **The AI changes the shared session**, and the app shows it: edited cells change in the
  grid, and **HISTORY** lists each change with its reason.
- **The AI can read what you are looking at** when you ask it to. Select cells in a table and
  say "smooth what I selected": the AI's `read_selection` tool returns your selection and its
  values.
- **The app never sends anything to the AI.** Nothing you do in the app starts a
  conversation or a tool call.

## Not in the app yet

The AI can also propose a set of edits for you to accept, pin a note to a table, and point
at the table it is working on. Patina records all of these in the session, but the desktop
app does not show them yet: for now you review a proposal by asking the AI about it.

## Related

- [Connect your AI client](../tutorials/connect-ai.md)
- [Permissions and tool tiers](permissions.md)
