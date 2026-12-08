# WoWForge

A fast, lightweight, native Rust World of Warcraft addon manager for Linux (Wayland & X11) — built as a clean drop-in replacement for heavy Electron addon managers.

- **~6 MB RAM** background tray daemon (`wowforge-tray`) vs. ~800 MB–1.2 GB for Electron managers
- **0 MB UI RAM** when the window is closed (`wowforge-ui` runs purely on-demand)
- **Native GPU-accelerated UI** (`eframe` / `egui`) with deeply rounded dark slate cards
- **Multi-flavor support:** Retail (`_retail_`), WoW: Forever (`_forever_`), Classic (`_classic_`), Classic Era (`_classic_era_`), TBC / Anniversary (`_anniversary_`), PTR & Beta
- **Multi-source provider engine:**
  - **CurseForge Core API v1** (using your own free API key from [console.curseforge.com](https://console.curseforge.com/))
  - **Automatic GitHub Releases & WoWInterface fallback** for addons that opt out of 3rd-party CurseForge API downloads (`allowModDistribution: false`)
  - **TukUI / ElvUI** open catalog
  - **1-click Browser Download + `~/Downloads` auto-detector & drag-and-drop `.zip` installer** for CurseForge-exclusive opt-out addons
- **Safe atomic installs:** Replaces only the addon's tracked folders — never touches `WTF/` or `SavedVariables/`, with built-in 1-click `WTF/` zip backup.
- **One-click CurseForge migration:** Automatically reads CurseForge's `AddonGameInstance.json` (read-only) on first launch so all existing addons are tracked immediately.

## Screenshots

### My Addons
![WoWForge My Addons](docs/screenshots/my-addons.png)

### Settings
![WoWForge Settings](docs/screenshots/settings.png)

## Components

| Binary | Role | Footprint |
|---|---|---|
| `wowforge-ui` | Native Wayland/X11 GPU desktop app | On-demand (0 MB closed) |
| `wowforge-tray` | Optional Waybar/SNI system tray update checker | ~6 MB RSS |
| `wowforge-cli` | Scriptable CLI (`status`, `scan`, `check`, `update`, `search`, `install`, `remove`, `backup-wtf`) | On-demand |

## Installation

### Build from source (Rust 1.80+)

```bash
git clone https://github.com/aronlabs/wowforge.git
cd wowforge
./install.sh
```

The installer builds release binaries, installs them to `~/.local/bin`, installs the desktop launcher (`WoWForge.desktop`), and installs the optional `wowforge-tray.service` user systemd unit.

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
