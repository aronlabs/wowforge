# Changelog

> **Early-stage notice:** WoWForge is still very early and built/maintained in my free time — please do not expect constant updates.

## v0.2.0 — 2026-12-08

### Added
- **Native Windows 10/11 port (`windows-x86_64`):**
  - Prebuilt portable `.zip` (`wowforge-ui.exe`, `wowforge-tray.exe`, `wowforge-cli.exe`) plus `install-windows.ps1` (installs to `%LOCALAPPDATA%\WoWForge`, adds Start Menu shortcut, adds `wowforge-cli` to `PATH`, and enables tray autostart).
  - Automatic World of Warcraft discovery via Windows Registry + standard drives, plus read-only CurseForge App import from `%APPDATA%\CurseForge`.
  - Native Win32 system tray icon (`wowforge-tray.exe`), Windows toast notifications, and optional sign-in autostart toggle in Settings.
- **Dark-mode-only color palettes:** Added **Obsidian Plum** (purple & sky blue, default), **Midnight Slate** (dark slate & sky blue), **Crimson Ember** (dark red & ember), and **Emerald Fel** (dark green), switchable live in Settings or via quick swatch dots in the sidebar.
- **Global & per-addon Auto-Update:**
  - Global toggle in **Settings → Auto-Updates & Background System Tray**, in the system tray menu, and via `wowforge-cli auto-update on|off`.
  - Individual per-addon exclusion toggle (**Auto-Update: On / Off (Manual Only)**) under **My Addons → Options** with a `Manual Only` badge and filter pill.
- **Built-in GitHub Releases self-updater:**
  - Automatically checks `aronlabs/wowforge` on startup, verifies `SHA256SUMS.txt`, swaps all 3 binaries safely (Linux & Windows), restarts the tray, and relaunches with 1 click (**Update & Relaunch** banner, Settings card, or `wowforge-cli self-update`).
- **Always-visible version readout** in the sidebar header and Settings.

### Fixed
- Always send a `User-Agent` header on CurseForge API calls (including **Save & Test**) so CloudFront WAF does not reject valid keys with `HTTP 403`.
- Prevented flavor-mismatched CurseForge addons from falling back to unrelated GitHub monorepo releases, and filtered non-addon platform zip assets (`windows`/`macos`/`linux`).
- Avoided redundant GitHub fallback checks on already up-to-date CurseForge opt-out addons to preserve GitHub's anonymous rate limit.

---

## v0.1.0 — 2026-12-08

- Initial Linux (`x86_64`) release with `wowforge-ui`, `wowforge-tray`, and `wowforge-cli`.
- Multi-flavor World of Warcraft support (`Retail`, `WoW: Forever`, `Classic`, `Classic Era`, `TBC / Anniversary`, `PTR`, `Beta`).
- CurseForge Core API v1 + automatic GitHub Releases, WoWInterface, and TukUI providers + drag-and-drop / `~/Downloads` zip installer + 1-click `WTF/` backups.
