# Changelog

> **Early-stage notice:** WoWForge is still very early and built/maintained in my free time — please do not expect constant updates.

## v0.4.1 — 2026-12-08

### Fixed
- **Prevent Hyprland / Wayland "Application Not Responding" (ANR) dialogs:**
  - Moved the single-instance heartbeat and `curseforge://` URI queue watcher off the UI repaint loop onto a background Tokio task so `wowforge-ui` performs **0 GPU repaints while idle**.
  - Disabled EGL VSync blocking on Linux (`vsync: false` — Wayland compositors already handle tear-free presentation) so occluded/inactive-workspace windows never stall `eglSwapBuffers` on NVIDIA + Wayland.
  - Offloaded synchronous disk & service actions (`Backup WTF/`, `Restore WTF`, `Re-scan Disk`, `Import from CurseForge App`, `Scan/Clean Orphaned SavedVariables`, `Install Zip`, `Refresh Downloads`, `Remove Addon` / bulk remove, and tray service checks/toggles) onto background threads so the UI event loop stays instant.
  - Set Wayland `app_id` to `"WoWForge"` so compositors like Hyprland match `class: "WoWForge"` and `WoWForge.desktop` cleanly.

### Added
- **Auto-start system tray with UI:** Launching `wowforge-ui` now automatically starts `wowforge-tray` if it was previously stopped (configurable via **Settings → Start system tray automatically when opening WoWForge**).

---

## v0.4.0 — 2026-12-08

> **Upstream credit:** The Battle.net `product.db` schema, BigWigs `release.json` parsing, patch-version mismatch guard, flavor-aware `.toc` / `X-Part-Of` rules, Raider.IO client detection, per-provider circuit breaker, author funding links, and generated in-game companion addon design are Rust ports of features authored by [@jliddev](https://github.com/jliddev) and WowUp LLC in [WowUp](https://github.com/WowUp/WowUp) (GPL-3.0).

### Added
- **GitHub `release.json` parsing & rate-limit handling:**
  - Parses BigWigsMods/packager `release.json` assets on GitHub Releases for exact flavor (`mainline`, `forever`, `classic`, `bcc`, `mists`, `cata`, `wrath`), non-`nolib`, and target `## Interface:` matching before falling back to filename heuristics.
  - Tracks GitHub `x-ratelimit-remaining` / `x-ratelimit-reset` headers and sends `Accept: application/octet-stream` + PAT auth on GitHub API asset URLs for private-repo downloads.
- **Battle.net `product.db` & `.build.info` auto-discovery + Patch-Version Mismatch Guard:**
  - Zero-dependency protobuf decoder for Battle.net's `product.db` (Windows, macOS, and Linux Wine/Lutris prefixes) plus `.build.info` parsing to auto-discover WoW installs and detect each flavor's exact installed WoW patch/build version.
  - Flags updates targeting a newer WoW patch than the installed client (`Patch X.Y.Z` badge), skips them during auto-update and CLI `update` (override with `--force`), and opens a confirmation modal (*Skip Mismatched*, *Update Anyway*, or *Ignore for WoW \<ver\>*).
- **In-game Companion Addon (`WoWForge_Companion`):**
  - Opt-in toggle in **Settings** (or `wowforge-cli companion on|off`) that writes a lightweight generated addon into `Interface/AddOns/` whenever updates are checked/installed so WoW prints pending addon updates in chat on login (or via `/wowforge` / `/wf`). Automatically hidden from the user addon list.
- **Smarter flavor-aware `.toc` parsing & Raider.IO desktop client detection:**
  - Prioritizes flavor-matching `.toc` files (`_Mainline.toc`, `_Vanilla.toc`, `_Forever.toc`, `## Interface-<Flavor>:`, `## AllowLoadGameType:`) and groups sub-modules via `## X-Part-Of:` and `## X-Tukui-ProjectFolders:`.
  - Auto-detects externally managed Raider.IO desktop client installations (`RaiderIO` + `RaiderIO_DB_*`) and groups/ignores them so the two updaters never conflict.
- **Dependency auto-install & missing-dependency warnings:**
  - Automatically installs missing required CurseForge dependencies (`relationType = 3`) during addon installs, displays required dependency counts in Browse, and flags missing `.toc` `RequiredDeps` in **My Addons**.
- **Per-addon quick actions, multi-select bulk bar & Author Funding links:**
  - Added **Reinstall**, **Open Folder** (per-folder buttons for multi-folder addons), in-place **Switch Provider** (CurseForge / GitHub / WoWI / TukUI), and a multi-select bulk actions bar (**Ignore/Resume**, **Auto On/Manual Only**, **Stable/Beta/Alpha**, **Remove Selected**).
  - Extracts author donation/sponsorship links from `.toc` directives and `.github/FUNDING.yml` and surfaces **Support Author** buttons inside addon Options.
- **Browse & Install Category + Sort dropdowns:**
  - Auto-loads CurseForge WoW addon categories and Popular addons on opening Browse, with clean **Category** and **Sort** (`Popular`, `Most Downloads`, `Recently Updated`) dropdown menus (also via `wowforge-cli categories` and `search --category <id>`).
- **Resilient downloads & per-provider circuit breaker:**
  - 3-attempt exponential-backoff download retries, automatic expired-URL refresh retry on update, and a per-provider circuit breaker with live UI warning banner when an upstream is temporarily paused or rate-limited.

---

## v0.3.0 — 2026-12-08

### Added
- **CurseForge `curseforge://` browser install handler:**
  - Clicking **Install** on `curseforge.com` now opens directly in WoWForge (with single-instance handoff to an already-open window), resolves `addonId` + exact `fileId` (with automatic GitHub fallback for opt-out addons), detects matching WoW flavors, and lets you confirm the target flavor in one click.
  - One-click **Register / Unregister `curseforge://` Handler** in **Settings**, automatic registration in `install.sh` (Linux XDG MIME) and `install-windows.ps1` (Windows `HKCU\Software\Classes\curseforge`, no admin prompt required), plus `wowforge-cli register-uri`.
- **Paste direct URLs in Browse:** Paste `github.com/owner/repo`, `wowinterface.com/downloads/info...`, `curseforge.com/wow/addons/...`, `tukui.org/...`, `curseforge://install?...`, or a direct `.zip` link into **Browse & Install** (or `wowforge-cli install <url>`).
- **Export / Import Addon Lists (Sync & Share):** Copy a compact `WF1:...` clipboard share code or export JSON in **Settings** (or via `wowforge-cli export` / `import`) to sync your addon list across PCs or share it with friends — batch-installs missing addons and preserves channel & auto-update settings.
- **Check All / Update All Flavors:** Refresh or update every installed WoW flavor in one click from the **My Addons** header.
- **Addon Sorting + WTF Backup Manager & Orphaned SavedVariables Cleanup:**
  - Sort **My Addons** by `Updates First`, `Name A-Z`, `Recently Updated`, or `Source`.
  - List, restore (with 2-step confirmation and automatic pre-restore safety backup), and delete saved `WTF/` backups in **Settings**, plus scan and safely clean orphaned `SavedVariables` `.lua` files (always creates a full `WTF/` backup first). Also available via `wowforge-cli restore-wtf` and `wowforge-cli clean-saved-vars`.
- **macOS (Apple Silicon) support & release builds:** Added `/Applications/World of Warcraft` auto-discovery, macOS target gating for `wowforge-ui` and `wowforge-tray`, macOS self-updater asset matching, and prebuilt `wowforge-v0.3.0-macos-arm64.tar.gz` release archives in GitHub Actions.

---

## v0.2.6 — 2026-12-08

### Fixed
- **Downloads cleanup & already-installed detection:**
  - Added a **Delete `.zip` from Downloads automatically after installing** toggle (enabled by default) so installed archives disappear cleanly from the Downloads list.
  - Added a 1-click **Delete Zip** button on every Downloads entry.
  - Archives matching the already-installed filename now show an **Already Installed** badge and stop triggering the sidebar `Downloads` notification count.

---

## v0.2.5 — 2026-12-08

### Added
- **Per-addon Version History & Rollback (`Versions` modal):**
  - Open **Options → Versions** on any addon in **My Addons** (or run `wowforge-cli versions "<addon>" --flavor <flavor>`) to browse up to 25 recent releases from CurseForge or GitHub Releases with dates, release channels (`Stable`/`Beta`/`Alpha`), and 1-click **Install** / **Revert** (or browser download link for CurseForge opt-out releases).
  - Includes a **Set addon to Manual Only after installing a specific version** toggle (on by default) so rollbacks aren't overwritten by auto-update.

### Fixed
- **Flavor-smart `Downloads` matching:** Inspects `.toc` `## Interface:` headers and flavor suffixes inside downloaded `.zip` files and matches across all installed WoW flavors. Defaults to `Matching <ActiveFlavor>` (with an `All Flavors` toggle) and targets the correct flavor (`Update in Forever`) so Forever-only archives never offer to install into Retail.

---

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
