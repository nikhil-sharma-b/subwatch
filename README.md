# subwatch

Cross-platform monitor for AI subscription quota windows. Current release provides
Claude Code and Codex quota collection, CLI output, and a persistent Waybar module.

## Data sources

- Codex: queries the official local `codex app-server` JSON-RPC interface. Subwatch
  never reads Codex credentials.
- Claude Code: receives the official status-line JSON on stdin. Claude offers no
  standalone quota query, so this is the last observation from an active session.

Claude observations remain visible indefinitely. They receive the `stale` class
after 24 hours.

## Install

Requires a current Rust toolchain and the provider CLIs you use.

```sh
cargo install --path .
subwatch doctor
```

## Claude Code

Add a command status line to `~/.claude/settings.json`:

```json
{
  "statusLine": {
    "type": "command",
    "command": "subwatch claude-ingest",
    "padding": 0
  }
}
```

Claude supplies quota fields after the first subscription-backed API response.
This command intentionally emits no text, allowing collection without adding a
Claude status line. If you already use a status-line command, pipe the same stdin
payload to `subwatch claude-ingest` from that command instead of replacing it.

## Commands

```text
subwatch status                 Human-readable usage; refresh Codex
subwatch status --json          Stable machine-readable snapshot
subwatch status --no-refresh    Read cache without starting Codex
subwatch claude-ingest          Read Claude status JSON from stdin
subwatch waybar                 Persistent Waybar JSON, refresh every 5 minutes
subwatch waybar --interval 60   Custom refresh interval (minimum 30 seconds)
subwatch doctor                 Check CLIs, cache, and provider access
```

State contains quota percentages and timestamps only. Default locations:

- Linux: `$XDG_STATE_HOME/subwatch/state.json` or `~/.local/state/subwatch/state.json`
- macOS: `~/Library/Application Support/subwatch/state.json`
- Windows: `%LOCALAPPDATA%/subwatch/state.json`

## Waybar

Add this module to Waybar configuration:

```json
"custom/subwatch": {
  "exec": "subwatch waybar",
  "return-type": "json",
  "restart-interval": 5,
  "tooltip": true
}
```

Then include `custom/subwatch` in `modules-left`, `modules-center`, or
`modules-right`.

Optional CSS classes:

```css
#custom-subwatch.warning { color: #e5c07b; }
#custom-subwatch.critical { color: #e06c75; }
#custom-subwatch.stale { color: #7f848e; }
```

## Status

Implemented:

- Provider-neutral quota model
- Private atomic cache
- Claude Code status-line ingestion
- Codex App Server quota query
- Human and JSON CLI output
- Waybar text, tooltip, and threshold classes
- Dependency/provider diagnostics

Planned:

- macOS menu-bar adapter
- Windows notification-area adapter
- Configurable thresholds and stale interval
- Native packages and signed release artifacts

## Security

Subwatch does not read, store, or transmit OAuth tokens, API keys, prompts, or
session content. Cache files are created with mode `0600` on Unix.
