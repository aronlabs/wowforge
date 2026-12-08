# WoWForge

A fast, lightweight, native Rust World of Warcraft addon manager for **Linux (Wayland & X11)** and **Windows (10/11)** — built as a clean drop-in replacement for heavy Electron addon managers.

> **Early-stage note:** WoWForge is still very early and worked on in my free time — please do not expect constant updates.

- **~6 MB RAM** background tray daemon (`wowforge-tray`) vs. ~800 MB–1.2 GB for Electron managers
- **0 MB UI RAM** when the window is closed (`wowforge-ui` runs purely on-demand)
- **Native GPU-accelerated UI** (`eframe` / `egui`) with deeply rounded dark slate cards
- **Multi-flavor support:** Retail (`_retail_`), WoW: Forever (`_forever_`), Classic (`_classic_`), Classic Era (`_classic_era_`), TBC / Anniversary (`_anniversary_`), PTR & Beta
- **Multi-source provider engine:**
  - **CurseForge Core API v1** (using your own free API key from [console.curseforge.com](https://console.curseforge.com/))
  - **Automatic GitHub Releases & WoWInterface fallback** for addons that opt out of 3rd-party CurseForge API downloads (`allowModDistribution: false`)
  - **TukUI / ElvUI** open catalog
  - **1-click Browser Download + `~/Downloads` auto-detector & drag-and-drop `.zip` installer** for CurseForge-exclusive opt-out addons
- **Safe atomic installs & optional auto-updates:** Replaces only the addon's tracked folders — never touches `WTF/` or `SavedVariables/`, with built-in 1-click `WTF/` zip backup, optional global auto-updates (in Settings or the system tray), and per-addon **Auto-Update** exclusions (`Manual Only`).
- **Built-in self-updater:** Automatically checks GitHub Releases on startup, verifies `SHA256SUMS.txt`, swaps all 3 binaries safely (Linux & Windows), restarts the tray, and relaunches WoWForge in 1 click (or via `wowforge-cli self-update`).
- **One-click CurseForge migration:** Automatically reads CurseForge's `AddonGameInstance.json` (read-only) on first launch so all existing addons are tracked immediately.

## Screenshots

### My Addons
![WoWForge My Addons](docs/screenshots/my-addons.png)

### Settings
![WoWForge Settings](docs/screenshots/settings.png)

## Components

| Binary | Role | Footprint |
|---|---|---|
| `wowforge-ui` / `wowforge-ui.exe` | Native GPU desktop app (Wayland / X11 / Windows) | On-demand (0 MB closed) |
| `wowforge-tray` / `wowforge-tray.exe` | Optional system tray update checker (SNI / Win32) | ~6–10 MB RSS |
| `wowforge-cli` / `wowforge-cli.exe` | Scriptable CLI (`status`, `scan`, `check`, `update`, `search`, `install`, `remove`, `backup-wtf`) | On-demand |

## Installation

### Windows (10/11)

1. Download `wowforge-vX.Y.Z-windows-x86_64.zip` from [GitHub Releases](https://github.com/aronlabs/wowforge/releases).
2. Extract the zip and either double-click `wowforge-ui.exe` directly (portable), **or** run `install-windows.ps1` (right-click → *Run with PowerShell*) to install into `%LOCALAPPDATA%\WoWForge`, create a Start Menu shortcut, add `wowforge-cli` to `PATH`, and start the system tray on sign-in.
3. WoWForge automatically detects World of Warcraft via the Windows Registry / standard drives and imports existing CurseForge tracking from `%APPDATA%\CurseForge`.

### Linux — Build from source (Rust 1.80+)

```bash
git clone https://github.com/aronlabs/wowforge.git
cd wowforge
./install.sh
```

The Linux installer builds release binaries, installs them to `~/.local/bin`, installs the desktop launcher (`WoWForge.desktop`), and installs the optional `wowforge-tray.service` user systemd unit. Prebuilt Linux binaries are also attached to every [GitHub Release](https://github.com/aronlabs/wowforge/releases).

### Setting up CurseForge API access (optional, recommended)

1. Generate a free personal API key at [console.curseforge.com](https://console.curseforge.com/).
2. Paste it into **Settings → CurseForge API Key** and click **Save & Test**, or via CLI:

```bash
wowforge-cli set-key "<YOUR_CURSEFORGE_API_KEY>"
```

Keys are stored locally in `~/.config/wowforge/config.toml` and are never embedded in the binary. Even without a CurseForge key, GitHub Releases, WoWInterface, TukUI, and local `.zip` installs work out of the box.

## CLI Quick Reference

```bash
wowforge-cli status
wowforge-cli check
wowforge-cli update --flavor retail
wowforge-cli search "BigWigs" --flavor retail
wowforge-cli install gh:moody/dejunk --flavor forever
wowforge-cli backup-wtf --flavor retail
```

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).
