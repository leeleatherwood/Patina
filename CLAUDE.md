@AGENTS.md

## In Claude Code

`AGENTS.md` (imported above) is the orientation for every agent and person. Only this is
specific to Claude Code:

- After a `git commit`, the PostToolUse hooks in `.claude/settings.json` re-index the
  codebase-memory graph (AGENTS.md rule 11) and run the docs check (rule 9), whose findings
  arrive as hook output: act on them as rule 9 says. `.githooks/post-commit` stays quiet inside
  Claude Code, so the report comes only once. If the re-index hook warns that it did not report
  `status: indexed`, run `index_repository` yourself.
- `cargo run -p patina-cli -- permissions` prints a Claude Code permission profile for Patina's
  MCP tools.
