# GameVault user guide

## Get started

Download the Windows x64 `*-setup.exe` from [GameVault Releases](https://github.com/rafaelsousa1909/gamevault/releases/latest). Open GameVault and use the setup wizard to choose a language and theme. Steam integration is optional. You can reopen the wizard from **Settings → General → Run Setup Wizard**.

Use **Scan Steam** to find installed games, or **Add Game → Installed Game (.exe)** to select a game manually. Launch a game from GameVault or start the linked executable yourself. Open its detail page to see sessions, edit its status, or change its Steam match. Under **Sessions**, you can edit the hours, minutes and seconds of a finished session or delete it. Both actions update the game total and activity statistics. New sessions record active time by local day. Historical sessions without daily records keep their original start-day attribution.

## Organize your library

- **Installed only** shows games with a linked executable. Combine it with a status or search. In **List view**, select titles and apply a status to the selection.
- Open a backlog game and choose **Add to Up next**. Use the arrows above the library to order up to three games.
- When a Steam installation matches a backlog entry by Steam App ID, importing it attaches the executable to that entry. For other duplicates, open the entry to keep and choose **Merge duplicate**. Select the other title and the cover to use. Confirming moves its history and achievements and removes its separate entry. If both entries have executables, the retained entry supplies the launch configuration.
- **Import Steam playtime** uses the SteamID64 and API key in Settings. It imports the difference between Steam's lifetime total and the time already in GameVault once per game. Future sessions continue to count locally.
- Right-click the tray icon during play to see the current game and pause tracking until the process exits, or resume earlier from the same menu.

## Xbox import

For Xbox, choose **Library → Import from Xbox**. Use **Get an OpenXBL key** to sign in to the third-party service with your Xbox account, then paste your personal API key into GameVault. Choose **Load Xbox history**, select games and import. The list comes from play history, so purchased games you have never launched may be absent. The key stays in memory for the duration of the dialog.

Repeat the import to refresh hours and achievements. GameVault matches the Xbox account and title ID. A missing statistic leaves the existing time intact. The game total uses the higher of the Xbox lifetime time and the existing total to avoid counting the same play twice. Partial results appear beside each game and can be retried.

## Steam achievements

1. Sign in to Steam in your browser and open the [Steam Web API key page](https://steamcommunity.com/dev/apikey).
2. Register a free key if Steam offers registration on your account. Follow Steam’s prompts, then copy the key shown on that page.
3. Paste it into **Settings → General → Integrations → Steam Web API key**.
4. To sync your own unlocks, also enter your numeric SteamID64. Sign in to [Steam account details](https://store.steampowered.com/account/) and look for the Steam ID under your account heading. A numeric profile URL such as `https://steamcommunity.com/profiles/<SteamID64>` also shows the ID.
5. Select **Save settings**, then open a Steam-linked game and choose **Achievements → Sync Achievements**.

Your key is stored locally in the GameVault database and sent to Steam when syncing. If definitions load and player unlocks fail, check the SteamID64 and your Steam **Game details** privacy setting. Keep API keys out of screenshots, logs, and issue reports. [Valve Web API documentation](https://steamcommunity.com/dev)

## Add a game you plan to play

Open **Add Game → Add to Backlog (No EXE)**, type the game name, and choose a result from Steam, GOG, or Wikipedia. Console games can also appear in search results. GameVault adds the selected game without requiring an executable. After installing it, open the game and choose **Link Executable** to enable launching and playtime tracking.

## Import emulator games and ROMs

Install and configure your emulator first. Confirm the game runs in it, then use **Add Game → Import ROMs**. Choose an emulator preset, its executable, and the folder containing your games. Choose **Scan ROM folder**, review the file paths, and select the titles to import. GameVault scans subfolders and skips duplicate imports.

| Preset | Files scanned |
| --- | --- |
| PCSX2 | `.iso`, `.bin`, `.chd` |
| RPCS3 | `EBOOT.BIN` in an extracted game folder |
| Dolphin | `.iso`, `.rvz`, `.wbfs` |
| Ryujinx | `.nsp`, `.xci` |

Use **Launch** inside GameVault so the tracker can associate the emulator process with that ROM. The local achievement watcher is a separate integration. It reads supported `achievements.json` or `achievements.ini` files under a Steam App ID directory. Add any additional compatible roots in **Settings → General → Integrations**.

## Customize GameVault

- **Settings → Appearance** offers preset themes, custom accent and background colours, a glow toggle, and a test achievement toast.
- **Settings → General → Language / Idioma** changes the app, tray menu, and toast to **English** or **Português**.
- **Settings → General → Discord Rich Presence** lets you enable activity sharing and optionally enter your own Application ID from the [Discord Developer Portal](https://discord.com/developers/applications).

## Export and restore a backup

Choose **Settings → General → Backup → Export Backup** and save the ZIP. It contains the library, sessions, settings, and cached artwork. New exports exclude Steam and RAWG API keys. Enter them again after restoring. Older backups may contain saved keys.

Choose **Restore Backup**, select the ZIP, and confirm. GameVault restarts with the selected library and keeps a `.bak` copy of the previous database in `%LOCALAPPDATA%\GameVault`. If games are now on another drive or computer, use **Edit Game** to resolve executable paths. If a ROM or emulator has moved, launch the game and use the locate action to select its new file.

## Windows and tray troubleshooting

- **SmartScreen warning:** Windows may flag an unsigned installer with little download history. Verify it came from the official release page before running it. On a company-managed PC, follow your administrator’s instructions. [Microsoft SmartScreen help](https://support.microsoft.com/en-us/windows/security/windows-security/app-browser-control-in-the-windows-security-app)
- **Window disappeared:** Look in the notification area, including its overflow menu. Click the GameVault icon or select **Open Library**. Closing the window keeps the tracker running. Select **Quit** from the tray to save and end the current session.
- **Nothing opens:** Check for an existing tray instance and make sure the [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/en-us/microsoft-edge/webview2/) is installed.
- **No playtime:** Verify the executable path points to the process that actually runs the game. For ROMs, launch them from GameVault with the matching emulator preset.
- **Start at sign-in:** Enable **Start with Windows** in **Settings → General** to boot directly into the tray.
