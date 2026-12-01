<p align="center">
  <img src="src-tauri/icons/128x128.png" width="92" alt="GameVault Logo" />
</p>
<h1 align="center">GameVault</h1>
<p align="center">A fast, native Windows game library, playtime tracker, and achievement engine built with Rust and Tauri v2.</p>

<p align="center">
  <a href="https://github.com/rafaelsousa1909/GameVault/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/rafaelsousa1909/GameVault?style=flat-square&amp;color=8b5cf6" /></a>
  <a href="https://github.com/rafaelsousa1909/GameVault/releases"><img alt="Total downloads" src="https://img.shields.io/github/downloads/rafaelsousa1909/GameVault/total?style=flat-square&amp;color=06b6d4" /></a>
  <a href="https://github.com/rafaelsousa1909/GameVault/actions/workflows/release.yml"><img alt="Release build status" src="https://img.shields.io/github/actions/workflow/status/rafaelsousa1909/GameVault/release.yml?style=flat-square" /></a>
  <img alt="Windows x64" src="https://img.shields.io/badge/Platform-Windows%20x64-0078D4?style=flat-square" />
  <img alt="Rust and Tauri v2" src="https://img.shields.io/badge/Stack-Rust%20%2B%20Tauri%20v2-24C8D8?style=flat-square" />
  <a href="LICENSE"><img alt="MIT License" src="https://img.shields.io/badge/License-MIT-green?style=flat-square" /></a>
</p>

<p align="center">
  <a href="#download--quick-start">Download</a> ·
  <a href="#screenshots">Screenshots</a> ·
  <a href="#features">Features</a> ·
  <a href="#build-from-source">Build from Source</a> ·
  <a href="#architecture">Architecture</a>
</p>

<p align="center">
  <a href="docs/screenshots/hero-library.png"><img src="docs/screenshots/hero-library.png" width="920" alt="GameVault library showing cover art, playtime, backlog status, and achievement counts" /></a><br />
  <em>The GameVault library with playtime and achievement progress at a glance.</em>
</p>

## Download & Quick Start

**[Download GameVault for Windows x64](https://github.com/rafaelsousa1909/GameVault/releases/latest)**

1. Open **Assets** and download the `GameVault_*_x64-setup.exe` installer. The standalone `gamevault.exe` is also available.
2. Open GameVault and use **Scan Steam** or **Add Game** to start your library.
3. Close the window to keep tracking in the tray. Click the tray icon to reopen your library.

**Discord Rich Presence** works with the built-in application ID when the Discord desktop client is running. **Signed automatic updates** are checked through GitHub Releases on startup. When a signed update is available, choose **Update & Restart** to install it.

<details>
<summary>Windows SmartScreen</summary>

Windows may flag an installer without an Authenticode signature or established download reputation. If you got the file from the official GameVault release and trust it, choose **More info → Run anyway** if Windows offers that option.

</details>

## Features

| | |
| --- | --- |
| **Lightweight tray standby**<br>Closing the library destroys its WebView. The native Rust tracker continues in the tray. | **Automatic playtime**<br>Win32 process and foreground tracking accounts for idle time and sleep. Review sessions and a 26-week activity heatmap. |
| **Multi-source library and ROMs**<br>Search Steam, GOG, and Wikipedia. Add games to your backlog without an executable or launch imported ROMs through PCSX2, RPCS3, Dolphin, or Ryujinx. | **Unified achievements**<br>Sync Steam achievements, look up PSN trophies, watch local emulator achievement files, and track milestones. Unlocks appear in a click-through toast. |
| **Discord Rich Presence**<br>Share the current game, public game artwork, achievement progress, and elapsed session time. | **Themes, languages, and backups**<br>Customize themes and colours, switch between English and European Portuguese, and export or restore your local library and cached artwork as a ZIP. |

## Screenshots

<table>
  <tr>
    <td width="50%" align="center">
      <a href="docs/screenshots/setup-language.png"><img src="docs/screenshots/setup-language.png" width="460" alt="Setup wizard offering English and Portuguese" /></a><br />
      <strong>Language</strong><br />Choose English or European Portuguese.
    </td>
    <td width="50%" align="center">
      <a href="docs/screenshots/setup-theme.png"><img src="docs/screenshots/setup-theme.png" width="460" alt="Setup wizard showing five theme presets and the accent glow toggle" /></a><br />
      <strong>Theme</strong><br />Preview a preset and adjust accent glow.
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <a href="docs/screenshots/setup-steam.png"><img src="docs/screenshots/setup-steam.png" width="460" alt="Optional Steam integration step in the setup wizard" /></a><br />
      <strong>Steam integration</strong><br />Connect Steam achievements during setup or skip this step.
    </td>
    <td></td>
  </tr>
</table>

## Architecture

Rust handles tracking, the system tray, and SQLite persistence. Tauri v2 connects the native backend to a React and TypeScript interface built with Vite. [Architecture guide](docs/ARCHITECTURE.md)

## Build from Source

Use Windows x64, Node.js 24, pnpm 11, stable Rust for `x86_64-pc-windows-msvc`, Visual Studio Build Tools with **Desktop development with C++**, and the Microsoft Edge WebView2 Runtime. [Tauri Windows prerequisites](https://v2.tauri.app/start/prerequisites/#windows)

```powershell
pnpm install --frozen-lockfile
pnpm tauri dev
```

To build the NSIS installer with updater artifacts, configure the matching Tauri signing key first. [Tauri updater signing](https://v2.tauri.app/plugin/updater/#signing-updates)

```powershell
pnpm tauri build --bundles nsis
```

By default, the build writes `src-tauri/target/release/gamevault.exe` and places the installer in `src-tauri/target/release/bundle/nsis/`. GameVault stores user data in `%LOCALAPPDATA%\GameVault`.

[User guide](docs/USER_GUIDE.md) · [Contributing](CONTRIBUTING.md) · [MIT License](LICENSE)
