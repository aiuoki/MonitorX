# Development

MonitorX is one small Rust agent, which measures, keeps the history and serves two local pages, plus a SwiftUI menu bar app, which is a client of its API. The agent listens on 127.0.0.1 only and reads transcripts without changing them.

- http://localhost:4711/mac/: Mac resources
- http://localhost:4711/claude/: Claude Code usage

## Build and run

```sh
./scripts/build-app.sh          # dist/MonitorX.app (Apple Silicon, macOS 14+); needs Xcode for the icon
./scripts/build-dmg.sh          # dist/MonitorX.dmg and dist/MonitorX-es.dmg, the installers to share
./scripts/launchd.sh install    # keep the agent running from login on
cargo test
```

## How it stays light

| | |
|---|---|
| Sampling | every 2 s while a page is visible, every 15 s otherwise. Counters are cumulative, so averages stay right |
| Sources | direct system calls and the [macmon](https://github.com/vladkens/macmon) library. The agent launches only `ps`, for other users' processes, at most once a minute when idle, and `claude` (see below); the app, `system_profiler` while the Bluetooth card is on screen |
| Transcripts | read when a page asks, plus once every 6 h: Claude Code deletes old ones, and the database is then the only copy |
| Database | closed after a minute unused |

## API

All `GET` unless noted, all JSON. There is no password: any account logged in to the Mac can ask. Pages of other sites are refused.

| Path | |
|---|---|
| `/api/health` | name, version, process and user |
| `/api/settings`, `POST /api/settings?mac=true&claude=false` | which halves are on; one always stays on |
| `/api/mac/now?live=ms` | the figures the menu bar shows; `live` samples at that pace, from 2000 to 10000 ms, while it keeps being asked |
| `/api/mac/traffic` | bytes received and sent today and this month, from the saved history |
| `/api/mac/state`, `/api/mac/events` | latest sample with the last 30 minutes; live stream |
| `/api/mac/window?seconds=60\|300\|900\|1800\|start` | totals per app |
| `/api/mac/peaks?from&to` | each hour of a day: average, peak, its minute and the apps behind it (at most 2 days) |
| `/api/mac/history?from&to&q&app` | saved history (times in ms) |
| `/api/claude/summary?from&to` | everything on the Claude page (dates as YYYY-MM-DD) |
| `/api/claude/usage` | the 5-hour and weekly limits, last 7 days and month |
| `/api/claude/history?from&to&q&limit&offset`, `/api/claude/history/conversation?id` | search, one conversation |
| `/api/claude/events` | live stream |
| `/api/{mac,claude}/history/export`, `POST …/import` | a SQLite copy; merge one back |

## Data and settings

| Folder in `~/Library/Application Support/` | |
|---|---|
| `recursos-mac/` | `history.db`; optional `groups.json`, same shape as `config/groups.json` |
| `claude-uso/` | `usage.db`, `rate-limits.jsonl`; optional `categories.json` and `pricing.json`, merged over those in `config/` |
| `mac-panel/` | `settings.json`: which halves are on. One that is off does no work |

Changing `config/` needs a rebuild; the user files apply on save.

Environment: `MAC_PANEL_PORT`, `MAC_PANEL_OLD_PORT` (0 = off), `MAC_PANEL_DATA`, `RECURSOS_DATA`, `RECURSOS_KEEP_DAYS`, `CLAUDE_USO_DATA`, `CLAUDE_USO_TRANSCRIPTS`, `CLAUDE_USO_APP_SESSIONS`; for the app, `MAC_PANEL_URL`, to use another agent.

## Exact plan limits

While someone is looking, or the ring measures Claude, the agent runs `claude -p /usage` every 5 minutes: no model runs and no tokens are used. It needs the terminal Claude Code signed in to the plan (`claude auth login`). The text it returns is not a documented format; if it changes, the bars go back to an estimate. `MAC_PANEL_CLAUDE` names the command, or `off`.

`mac-panel statusline` still works as a Claude Code status line and saves the same readings.

## Menu bar app

`menubar/`: SwiftUI, a client of the API. The panel is built when opened and released when closed. Battery details, Bluetooth, other disks and network interfaces are read by the app itself (`Devices.swift`), only while the monitor is on screen. With the icon hidden, opening the app shows the panel and closing the panel ends the app. `MonitorX --snapshot <folder>` saves a picture of every section, to check the design.

The icon is an Icon Composer file, `menubar/icon/AppIcon.icon`; `scripts/icon.swift` draws its artwork.

`docs/ReadMe.txt` and `docs/Leeme.txt` are the short guides, one in each installer. `scripts/demo-agent.py` answers with invented figures, for the pictures of the README.

## Releases

1. Raise `version` in `Cargo.toml`, then `./scripts/build-app.sh` and `./scripts/build-dmg.sh`.
2. Publish a GitHub release with the tag `v<version>` and both installers.

The app looks for the latest release when it opens and once a day (`Updater.swift`). It downloads `MonitorX.dmg`, checks its SHA-256 against the one GitHub publishes, the signature of the app and its version, and only then offers to install it. The name of that file must not change. `MONITORX_FEED` points it to another address, for tests.

The app has no Apple developer signature, so what vouches for an update is GitHub: whoever can publish a release there can update the app.
