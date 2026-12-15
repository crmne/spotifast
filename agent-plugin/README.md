# Spotifast agent plugin

Registers `spotifast mcp` (an MCP server on stdio) with Claude Code and adds a
DJ skill. Needs a `spotifast` build that has the `mcp` subcommand, on the
`PATH` the agent uses, and Spotifast running.

```text
/plugin marketplace add JoseToitio/spotifast
/plugin install spotifast@spotifast
```

Without the plugin: `claude mcp add spotifast -- spotifast mcp`.

Do both and the tools appear twice: use one.
