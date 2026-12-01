<div align="center">
  <img src="src-tauri/icons/gamevault-logo.svg" alt="" width="112">
  <h1>GameVault</h1>
  <p>A local game library, playtime tracker, and achievement companion for Windows.</p>
</div>

![Rust](https://img.shields.io/badge/Rust-native-000000?logo=rust)
![Tauri v2](https://img.shields.io/badge/Tauri-v2-24C8D8?logo=tauri)
![React](https://img.shields.io/badge/React-19-61DAFB?logo=react)
![TypeScript](https://img.shields.io/badge/TypeScript-5-3178C6?logo=typescript)
![Windows x64](https://img.shields.io/badge/Windows-x64-0078D4)
[![MIT License](https://img.shields.io/badge/License-MIT-green)](LICENSE)

## Quick Download & Install

1. Open [GitHub Releases](https://github.com/rafaelsousa1909/gamevault/releases/latest) and download the Windows x64 `*-setup.exe` under **Assets**.
2. Run the installer and open **GameVault** from the Start menu. The release also includes a standalone `gamevault.exe` that uses the same local library.
3. Use **Scan Steam** or **Add Game** to start a library. Close the window to keep tracking in the tray.

See the [user guide](docs/USER_GUIDE.md) for first-run setup, SmartScreen, and integration help.

## Key Features

- **Tray standby** destroys the main WebView when its window closes. The native tracker keeps running, and an achievement toast creates a temporary WebView only when needed.
- **Playtime tracking** detects Win32 game processes, records sessions, and accounts for idle time and sleep. Stats include a 26-week heatmap, genre totals, and session averages.
- **Library and Backlog** search Steam, GOG, and Wikipedia, save games without an executable, link executables later, and cache artwork.
- **ROM import** supports PCSX2, RPCS3, Dolphin, and Ryujinx. Launch tracked ROMs from GameVault for per-game attribution.
- **Achievements** combine Steam sync, non-Steam and PSN trophy lookup, a local emulator achievement-file watcher, and GameVault milestones. Unlock notifications use a click-through overlay.
- **Discord Rich Presence** shares the current game, session time, and public game artwork.
- **Live personalization** includes theme presets, custom colours, English, European Portuguese, and a first-run setup wizard.
- **ZIP backup and restore** packages the local database and cached artwork. Restore saves a safety copy of the current database before replacing it.

## Screenshots

The [screenshots folder](docs/screenshots/) is reserved for release screenshots.

## Build from Source

Use a Windows x64 machine with Node.js 24, pnpm 11, stable Rust for `x86_64-pc-windows-msvc`, Visual Studio Build Tools with **Desktop development with C++**, and the Microsoft Edge WebView2 Runtime. [Tauri Windows prerequisites](https://v2.tauri.app/start/prerequisites/#windows)

```powershell
pnpm install --frozen-lockfile
pnpm tauri dev
```

```powershell
cargo check --locked --manifest-path src-tauri/Cargo.toml
cargo test --locked --manifest-path src-tauri/Cargo.toml
pnpm build
pnpm tauri build --bundles nsis
```

A default release build writes `src-tauri/target/release/gamevault.exe` and the NSIS installer under `src-tauri/target/release/bundle/nsis/`. The app stores its data in `%LOCALAPPDATA%\GameVault`.

[Architecture](docs/ARCHITECTURE.md) · [Contributing](CONTRIBUTING.md) · [MIT License](LICENSE)
