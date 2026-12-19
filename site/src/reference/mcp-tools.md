# MCP tools

Every tool Patina offers an AI client over MCP (the Model Context Protocol), with its
arguments. This page is generated from Patina's tool catalogue, so it lists exactly what the
current code serves.

An AI client reaches these tools through the Patina engine. The desktop app runs one on
`127.0.0.1:7878`, and so does `patina engine`. For Claude Code:

```sh
claude mcp add --transport http patina http://127.0.0.1:7878/mcp
```

Clients that start a server themselves (Claude Desktop, or Claude Code configured with a command) run `patina mcp` instead: it relays to the engine at the port, starting one when none is there.

## Tiers

Each tool belongs to one tier, by what it can change. The tier sets the hints the tool
reports to the client (`readOnlyHint`, `destructiveHint`, `idempotentHint`; `openWorldHint`
is always `false`). Your AI client uses them, and its own permission settings, to decide
which tools run without asking.

`patina permissions` prints a Claude Code permission profile built from these tiers: tools in
the observe, analyze and draft tiers are allowed, vehicle and write tools ask first.

{{#include generated/mcp-tools.md}}
