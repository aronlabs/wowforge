# WoWForge

A fast, lightweight, native Rust World of Warcraft addon manager for **Linux (Wayland & X11)**, **Windows (10/11)**, and **macOS (Apple Silicon)** — built as a clean drop-in replacement for heavy Electron addon managers.

> **Early-stage note:** WoWForge is still very early and worked on in my free time — please do not expect constant updates.
>
> **Upstream credit:** Several features in WoWForge — including the Battle.net `product.db` protobuf decoder schema, BigWigs `release.json` GitHub release handling, patch-version mismatch guard, flavor-aware `.toc` / `X-Part-Of` grouping rules, Raider.IO desktop client detection, per-provider circuit breaker, and the generated in-game companion addon pattern — are Rust ports of designs authored by **[@jliddev](https://github.com/jliddev)** and **WowUp LLC** in **[WowUp](https://github.com/WowUp/WowUp)** (GPL-3.0).

- **~6 MB RAM** background tray daemon (`wowforge-tray`) vs. ~800 MB–1.2 GB for Electron managers
- **0 MB UI RAM** when the window is closed (`wowforge-ui` runs purely on-demand)
- **Native GPU-accelerated UI** (`eframe` / `egui`) with deeply rounded dark slate cards
- **Multi-flavor support:** Retail (`_retail_`), WoW: Forever (`_forever_`), Classic (`_classic_`), Classic Era (`_classic_era_`), TBC / Anniversary (`_anniversary_`), PTR & Beta
- **Multi-source provider engine:**
  - **CurseForge Core API v1** (using your own free API key from [console.curseforge.com](https://console.curseforge.com/)) — including Popular/Category discovery browsing and automatic required-dependency installation
  - **Automatic GitHub Releases & WoWInterface fallback** (with BigWigs `release.json` flavor/interface parsing, GitHub rate-limit awareness, and private-repo PAT download support) for addons that opt out of 3rd-party CurseForge API downloads (`allowModDistribution: false`)
  - **TukUI / ElvUI** open catalog
  - **Per-provider circuit breaker & resilient downloads:** Automatic retries with exponential backoff + expired-URL refresh so a downed or rate-limited upstream never stalls your checks.
  - **1-click `curseforge://` browser install links:** Clicking *Install* on `curseforge.com` opens directly in WoWForge (with single-instance handoff and target flavor selection).
  - **Paste direct URLs in Browse:** Paste `github.com/owner/repo`, `wowinterface.com/downloads/...`, `curseforge.com/wow/addons/...`, `curseforge://...`, or direct `.zip` links to install.
  - **1-click Browser Download + `~/Downloads` auto-detector & drag-and-drop `.zip` installer** for CurseForge-exclusive opt-out addons.
- **Battle.net `product.db` / `.build.info` auto-discovery & Patch-Version Mismatch Guard:** Detects your installed WoW patch version per flavor and warns (and holds auto-updates) when an addon release targets a newer WoW patch than what is currently installed.
- **Optional In-Game Companion Addon (`WoWForge_Companion`):** Opt-in setting that writes a lightweight generated addon into `Interface/AddOns/` so WoW prints pending updates in chat on login (or via `/wowforge`).
- **Smarter addon management:** Flavor-aware `.toc` parsing & `X-Part-Of` grouping, Raider.IO desktop client auto-detection, missing required-dependency warnings, per-addon **Reinstall**, **Open Folder**, in-place **Switch Provider**, multi-select bulk actions, and author **Support / Funding** links.
- **Sync & Share addon lists:** Export any flavor's addon list as a compact `WF1:...` clipboard share code or JSON file and batch-import missing addons on another PC.
- **Check All / Update All flavors + sorting:** Refresh or update every installed WoW flavor in one click and sort `My Addons` by Updates First, Name, Recently Updated, or Source.
- **Safe atomic installs, version rollback & WTF manager:** Replaces only the addon's tracked folders — never touches `WTF/` or `SavedVariables/`. Includes per-addon **Version History & Rollback**, 1-click `WTF/` backup & restore (with automatic pre-restore safety backup), and conservative orphaned `SavedVariables` scanning/cleanup.
- **Built-in self-updater:** Automatically checks GitHub Releases on startup, verifies `SHA256SUMS.txt`, swaps all 3 binaries safely (Linux, Windows & macOS), restarts the tray, and relaunches WoWForge in 1 click (or via `wowforge-cli self-update`).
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

### macOS (Apple Silicon)

1. Download `wowforge-vX.Y.Z-macos-arm64.tar.gz` from [GitHub Releases](https://github.com/aronlabs/wowforge/releases).
2. Extract and run `wowforge-ui` (WoWForge automatically discovers `/Applications/World of Warcraft`).

### Setting up CurseForge API access (optional, recommended)

1. Generate a free personal API key at [console.curseforge.com](https://console.curseforge.com/).
2. Paste it into **Settings → CurseForge API Key** and click **Save & Test**, or via CLI:

```bash
wowforge-cli set-key "<YOUR_CURSEFORGE_API_KEY>"
```

Keys are stored locally in `~/.config/wowforge/config.toml` and are never embedded in the binary. Even without a CurseForge key, GitHub Releases, WoWInterface, TukUI, and local `.zip` installs work out of the box.

### Why do some addons show `CF Opt-Out` (and skip auto-update)?

`CF Opt-Out` is **not** a WoWForge setting — it is a project setting controlled by the **addon author** on CurseForge (`allowModDistribution: false`).

* CurseForge allows addon authors to disable direct downloads through the 3rd-party CurseForge API (typically because CurseForge ad-revenue sharing only counts downloads made through the official CurseForge app or website).
* When an author disables 3rd-party distribution, CurseForge's API still reports new versions to WoWForge, but omits the direct `.zip` download URL.
* WoWForge automatically checks **GitHub Releases** and **WoWInterface** as fallbacks when available (and you can link a GitHub repo manually under **Options → GitHub Repo**).
* If the author does not publish public GitHub Releases or a WoWInterface mirror either, auto-update skips that addon and WoWForge provides a 2-click flow instead: click **Download ↗** to save the `.zip` from CurseForge in your browser, then install it in one click from WoWForge's **Downloads** tab (which can automatically delete the `.zip` afterward).

## CLI Quick Reference

```bash
wowforge-cli status
wowforge-cli check
wowforge-cli update --flavor retail
wowforge-cli reinstall "BigWigs" --flavor retail
wowforge-cli switch-provider "BigWigs" github --flavor retail
wowforge-cli companion on
wowforge-cli categories
wowforge-cli search "BigWigs" --flavor retail
wowforge-cli install gh:moody/dejunk --flavor forever
wowforge-cli export --flavor forever --code
wowforge-cli import "WF1:..." --flavor forever
wowforge-cli register-uri
wowforge-cli backup-wtf --flavor retail
wowforge-cli clean-saved-vars --flavor retail
```

## Credits

* **[WowUp](https://github.com/WowUp/WowUp)** (GPL-3.0), authored by **[@jliddev](https://github.com/jliddev)** and **WowUp LLC** (with contributors) — WoWForge's Battle.net `product.db` protobuf schema, BigWigs `release.json` parsing, patch-version mismatch guard, flavor-aware `.toc` and `X-Part-Of` grouping rules, Raider.IO desktop client detection, per-provider circuit breaker, author funding links, and generated in-game companion addon design ([WowUp.Addon](https://github.com/WowUp/WowUp.Addon)) are Rust ports of features authored in WowUp.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).
