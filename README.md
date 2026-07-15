# subwatch

Cross-platform monitor for AI subscription quota windows. Current release provides
Claude Code and Codex quota collection, CLI output, a macOS menu bar app, and a
persistent Waybar module.

## Data sources

- Codex: queries the official local `codex app-server` JSON-RPC interface and uses
  rate-limit observations from the latest local Codex session as a freshness floor.
  Subwatch never reads Codex credentials.
- Claude Code: receives official status-line JSON and queries the official
  zero-token `/usage` command for model-specific weekly limits such as Fable.

Claude observations remain visible indefinitely. They receive the `stale` class
after 24 hours.

## Install

Requires a current Rust toolchain and the provider CLIs you use.

```sh
cargo install --path .
subwatch doctor
```

### macOS menu bar

Build the local unsigned app and open it:

```sh
./scripts/package-macos.sh
open target/release/Subwatch.app
```

Subwatch runs without a Dock icon. The menu bar title shows both primary usage
values, such as `C 42% · X 25%`. Its menu shows every quota window and reset,
refresh errors, a manual refresh action, and a quit action. Usage refreshes when
the app launches and every five minutes.

Finder-launched apps receive a restricted `PATH`. Subwatch searches the inherited
path plus `/opt/homebrew/bin`, `/usr/local/bin`, `~/.local/bin`, `~/.cargo/bin`,
and `~/.npm-global/bin` for provider CLIs. A provider remains visible from cache
and reports a refresh error if its CLI cannot be found.

The generated app is unsigned and built for the current Mac architecture. macOS
may require approval from System Settings when it is first opened.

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
- Native macOS menu bar app
- Waybar text, tooltip, and threshold classes
- Dependency/provider diagnostics

Planned:

- Windows notification-area adapter
- Configurable thresholds and stale interval
- Native packages and signed release artifacts

## Security

Subwatch does not read, store, or transmit OAuth tokens or API keys. It scans the
latest Codex session JSONL for rate-limit fields; prompt and response fields are
discarded. Cache files contain quota data only and use mode `0600` on Unix.
