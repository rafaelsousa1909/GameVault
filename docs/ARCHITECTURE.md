# GameVault architecture

GameVault targets Windows x64. Rust and Tauri v2 own application lifecycle, storage, and OS integration. React, TypeScript, Vite, and plain CSS render the main window and toast. The frontend uses CSS custom properties for live themes.

| Module | Responsibility |
| --- | --- |
| `src-tauri/src/lib.rs`, `tray.rs`, `autostart.rs` | Native startup, single-instance routing, tray commands, Windows sign-in, and session flushing on quit |
| `tracker.rs`, `roms.rs` | Win32 process detection, foreground and inactivity checks, sessions, ROM scanning and process attribution |
| `db.rs`, `schema.sql`, `db/` | SQLite schema, migrations, queries, preference storage, statistics, and validated ZIP export and restore |
| `steam.rs`, `metadata.rs`, `metadata/catalog.rs` | Steam library discovery, Steam, GOG and Wikipedia search, metadata, and artwork caching |
| `achievements.rs`, `achievements/non_steam.rs`, `emulator.rs`, `overlay.rs` | Steam and non-Steam achievement lookup, PSN trophies, native filesystem notifications, milestones, and toast queue |
| `discord.rs` | Background Discord IPC activity updates and clearing |
| `commands.rs` | Typed Tauri command boundary and application orchestration |
| `src/` | Library, Stats, settings, onboarding, achievement toast, and English and European Portuguese strings |

## Tracking and window lifecycle

A native worker samples processes every three seconds using Tool Help snapshots. It uses `OpenProcess` and `QueryFullProcessImageNameW` to match executable paths, with executable-name fallback for protected processes. Foreground PID and idle input are sampled with `GetForegroundWindow`, `GetWindowThreadProcessId`, and `GetLastInputInfo`. Foreground games accrue time even with no recent keyboard or mouse input.

Session duration advances using monotonic ticks clamped to five seconds across long pauses. The tracker flushes elapsed time every minute and on process exit or application quit. ROM launches associate the child PID with the relevant game entry.

The main WebView is destroyed on close. Tauri stays in the tray and recreates the window on demand. A queued achievement notification creates a temporary transparent window with Win32 no-activation and click-through flags.

## Persistence

The database lives at `%LOCALAPPDATA%\GameVault\vault.db`. A shared, mutex-protected SQLite connection uses WAL, foreign keys, and a busy timeout. `games` stores library metadata and launch information, `sessions` records tracked intervals, `achievements` stores Steam, local, and milestone records, and `settings` stores user preferences and integration settings.

Cover art and achievement icons are cached locally. An export checkpoints SQLite and archives a consistent snapshot with those caches. Restore validates a staged archive, saves the current database as a `.bak`, and applies the replacement during restart before workers start.

## Frontend boundary

React invokes Rust commands for library changes, importing, launching, settings, backups, and aggregate statistics. Events refresh metadata, achievements, language, and theme across views. Tauri capabilities scope file dialogs and cached-artwork access. The tracker and Discord worker operate independently of React.
