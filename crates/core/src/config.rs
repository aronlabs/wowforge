use crate::model::{DetectedFlavor, Flavor, PersistedState};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    /// Base directories that contain `_retail_`, `_forever_`, `_classic_`, etc.
    #[serde(default)]
    pub wow_roots: Vec<PathBuf>,

    /// Official CurseForge Core API key from https://console.curseforge.com/
    #[serde(default)]
    pub curseforge_api_key: String,

    /// Optional GitHub personal access token (raises rate limit from 60/hr to 5000/hr).
    #[serde(default)]
    pub github_token: String,

    /// Automatically resolve CurseForge opt-out addons via GitHub Releases / WoWInterface.
    #[serde(default = "default_true")]
    pub enable_fallback_sources: bool,

    /// Background tray update-check interval in minutes.
    #[serde(default = "default_check_interval")]
    pub tray_check_interval_mins: u64,

    /// Send desktop notification when tray daemon finds new addon updates.
    #[serde(default = "default_true")]
    pub tray_notifications: bool,

    /// Optional custom downloads folder to watch for manually downloaded addon zips.
    #[serde(default)]
    pub downloads_dir: Option<PathBuf>,

    /// Whether we already ran the first-time CurseForge App import.
    #[serde(default)]
    pub imported_curseforge_once: bool,

    /// Dark-mode color palette: "plum" (default), "slate", "crimson", or "emerald".
    #[serde(default = "default_palette")]
    pub theme_palette: String,

    /// Automatically download and install eligible direct updates during background/scheduled checks.
    #[serde(default)]
    pub auto_update_enabled: bool,

    /// Automatically check GitHub Releases for new WoWForge versions on startup.
    #[serde(default = "default_true")]
    pub check_app_updates: bool,

    /// Automatically delete a `.zip` from Downloads after installing it via the Downloads tab.
    #[serde(default = "default_true")]
    pub delete_zip_after_install: bool,

    /// Generate the lightweight in-game `WoWForge_Companion` addon so WoW notifies you on login
    /// when addon updates are waiting.
    #[serde(default)]
    pub enable_companion_addon: bool,

    /// Warn before updating (and skip during auto-update) when an addon release targets a newer
    /// WoW patch than the currently installed client version.
    #[serde(default = "default_true")]
    pub warn_game_version_mismatch: bool,

    /// Per-flavor installed WoW version for which the user chose to silence patch-mismatch warnings.
    #[serde(default)]
    pub ignored_mismatch_versions: BTreeMap<Flavor, String>,

    /// Automatically start the background system tray (`wowforge-tray`) when opening `wowforge-ui`
    /// if the tray is not already running.
    #[serde(default = "default_true")]
    pub auto_start_tray_with_ui: bool,
}

fn default_palette() -> String {
    "plum".to_string()
}

fn default_true() -> bool {
    true
}

fn default_check_interval() -> u64 {
    60
}

impl Default for Config {
    fn default() -> Self {
        Self {
            wow_roots: Vec::new(),
            curseforge_api_key: String::new(),
            github_token: String::new(),
            enable_fallback_sources: true,
            tray_check_interval_mins: 60,
            tray_notifications: true,
            downloads_dir: None,
            imported_curseforge_once: false,
            theme_palette: default_palette(),
            auto_update_enabled: false,
            check_app_updates: true,
            delete_zip_after_install: true,
            enable_companion_addon: false,
            warn_game_version_mismatch: true,
            ignored_mismatch_versions: BTreeMap::new(),
            auto_start_tray_with_ui: true,
        }
    }
}

impl Config {
    pub fn config_dir() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("wowforge")
    }

    pub fn config_path() -> PathBuf {
        Self::config_dir().join("config.toml")
    }

    pub fn state_path() -> PathBuf {
        Self::config_dir().join("state.json")
    }

    pub fn effective_downloads_dir(&self) -> PathBuf {
        self.downloads_dir
            .clone()
            .or_else(dirs::download_dir)
            .unwrap_or_else(|| {
                dirs::home_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join("Downloads")
            })
    }

    pub fn load() -> Result<Self> {
        let path = Self::config_path();
        if !path.exists() {
            let mut cfg = Self::default();
            cfg.discover_wow_roots();
            return Ok(cfg);
        }
        let raw = std::fs::read_to_string(&path)
            .with_context(|| format!("Failed to read {}", path.display()))?;
        let mut cfg: Self =
            toml::from_str(&raw).with_context(|| format!("Invalid TOML in {}", path.display()))?;
        if cfg.wow_roots.is_empty() {
            cfg.discover_wow_roots();
        }
        Ok(cfg)
    }

    pub fn save(&self) -> Result<()> {
        let dir = Self::config_dir();
        std::fs::create_dir_all(&dir)?;
        let path = Self::config_path();
        let body = toml::to_string_pretty(self)?;
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, body)?;
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }

    pub fn load_state() -> PersistedState {
        let path = Self::state_path();
        if !path.exists() {
            return PersistedState::default();
        }
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save_state(state: &PersistedState) -> Result<()> {
        let dir = Self::config_dir();
        std::fs::create_dir_all(&dir)?;
        let path = Self::state_path();
        let body = serde_json::to_string_pretty(state)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, body)?;
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }

    /// Discover common World of Warcraft installation folders on Linux/macOS/Windows.
    pub fn discover_wow_roots(&mut self) {
        let mut candidates: Vec<PathBuf> = Vec::new();

        #[cfg(target_os = "windows")]
        {
            // Query Windows Registry for Blizzard / Battle.net WoW install path
            for reg_key in [
                r"HKLM\SOFTWARE\WOW6432Node\Blizzard Entertainment\World of Warcraft",
                r"HKLM\SOFTWARE\Blizzard Entertainment\World of Warcraft",
                r"HKCU\SOFTWARE\Blizzard Entertainment\World of Warcraft",
            ] {
                if let Some(p) = query_windows_wow_reg(reg_key) {
                    candidates.push(p);
                }
            }

            // Common Windows drive letters & install folders
            for drive in ["C", "D", "E", "F", "G"] {
                candidates.push(PathBuf::from(format!(
                    r"{drive}:\Program Files (x86)\World of Warcraft"
                )));
                candidates.push(PathBuf::from(format!(
                    r"{drive}:\Program Files\World of Warcraft"
                )));
                candidates.push(PathBuf::from(format!(r"{drive}:\Games\World of Warcraft")));
                candidates.push(PathBuf::from(format!(
                    r"{drive}:\Battle.net\World of Warcraft"
                )));
                candidates.push(PathBuf::from(format!(r"{drive}:\World of Warcraft")));
            }
        }

        #[cfg(target_os = "macos")]
        {
            candidates.push(PathBuf::from("/Applications/World of Warcraft"));
            candidates.push(PathBuf::from("/Users/Shared/World of Warcraft"));
            candidates.push(PathBuf::from("/Users/Shared/Battle.net/World of Warcraft"));
            if let Some(home) = dirs::home_dir() {
                candidates.push(home.join("Applications/World of Warcraft"));
                candidates.push(home.join("Games/World of Warcraft"));
            }
        }

        #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
        {
            // Standard Linux game mount & home locations
            candidates.push(PathBuf::from("/mnt/games/World of Warcraft"));
            candidates.push(PathBuf::from(
                "/mnt/games/Battle.net/drive_c/Games/World of Warcraft",
            ));
            candidates.push(PathBuf::from(
                "/mnt/games/Battle.net/drive_c/Program Files (x86)/World of Warcraft",
            ));

            if let Some(home) = dirs::home_dir() {
                candidates.push(home.join("Games/World of Warcraft"));
                candidates.push(
                    home.join("Games/battlenet/drive_c/Program Files (x86)/World of Warcraft"),
                );
                candidates.push(home.join("Games/battlenet/drive_c/Games/World of Warcraft"));
                candidates.push(home.join(".wine/drive_c/Program Files (x86)/World of Warcraft"));
            }
        }

        // Also check Battle.net's `product.db` (Windows, macOS, and Linux Wine/Lutris prefixes)
        for prod in crate::product_db::discover_bnet_products() {
            candidates.push(prod.install_root);
        }

        // Also check CurseForge's existing AddonGameInstance.json if present
        if let Some(cf_roots) = crate::cf_import::discover_wow_roots_from_curseforge() {
            candidates.extend(cf_roots);
        }

        let mut canonical_seen: BTreeSet<PathBuf> = BTreeSet::new();
        for existing in &self.wow_roots {
            if let Ok(c) = std::fs::canonicalize(existing) {
                canonical_seen.insert(strip_verbatim_prefix(c));
            }
        }

        for cand in candidates {
            if !has_any_wow_flavor(&cand) {
                continue;
            }
            let canon = std::fs::canonicalize(&cand)
                .map(strip_verbatim_prefix)
                .unwrap_or_else(|_| cand.clone());
            if canonical_seen.insert(canon.clone()) {
                self.wow_roots.push(canon);
            }
        }
    }

    /// Return all detected WoW flavor directories across configured roots, enriched with each
    /// flavor's installed WoW patch/build version from `.build.info` and Battle.net `product.db`.
    pub fn detect_flavors(&self) -> Vec<DetectedFlavor> {
        let mut bnet_versions: HashMap<Flavor, String> = HashMap::new();
        for prod in crate::product_db::discover_bnet_products() {
            if let (Some(fl), Some(ver)) = (prod.flavor, prod.version) {
                bnet_versions.entry(fl).or_insert(ver);
            }
        }

        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        for root in &self.wow_roots {
            let build_info_versions = crate::product_db::parse_build_info_file(root);
            for &flavor in Flavor::ALL {
                let flavor_dir = root.join(flavor.dir_name());
                let addons_dir = flavor_dir.join("Interface").join("AddOns");
                if flavor_dir.is_dir() && (addons_dir.is_dir() || flavor_dir.join("WTF").is_dir()) {
                    let key = (
                        flavor,
                        std::fs::canonicalize(&flavor_dir).unwrap_or_else(|_| flavor_dir.clone()),
                    );
                    if seen.insert(key) {
                        let game_version = build_info_versions
                            .get(&flavor)
                            .cloned()
                            .or_else(|| bnet_versions.get(&flavor).cloned());
                        out.push(DetectedFlavor {
                            flavor,
                            flavor_dir,
                            addons_dir,
                            game_version,
                        });
                    }
                }
            }
        }
        out
    }

    pub fn addons_dir_for(&self, flavor: Flavor) -> Option<PathBuf> {
        self.detect_flavors()
            .into_iter()
            .find(|d| d.flavor == flavor)
            .map(|d| d.addons_dir)
    }

    pub fn flavor_dir_for(&self, flavor: Flavor) -> Option<PathBuf> {
        self.detect_flavors()
            .into_iter()
            .find(|d| d.flavor == flavor)
            .map(|d| d.flavor_dir)
    }
}

pub fn has_any_wow_flavor(root: &Path) -> bool {
    if !root.is_dir() {
        return false;
    }
    Flavor::ALL
        .iter()
        .any(|f| root.join(f.dir_name()).join("Interface").is_dir())
}

/// Remove Windows `\\?\` verbatim prefix returned by `std::fs::canonicalize`.
pub fn strip_verbatim_prefix(p: PathBuf) -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(s) = p.to_str() {
            if let Some(rest) = s.strip_prefix(r"\\?\") {
                return PathBuf::from(rest);
            }
        }
    }
    p
}

#[cfg(target_os = "windows")]
fn query_windows_wow_reg(key: &str) -> Option<PathBuf> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("reg")
        .args(["query", key, "/v", "InstallPath"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        if let Some(idx) = line.find("REG_SZ") {
            let raw = line[idx + 6..].trim().trim_end_matches(['\\', '/']);
            if raw.is_empty() {
                continue;
            }
            let p = PathBuf::from(raw);
            // InstallPath frequently points to `_retail_`; normalize to the WoW root folder
            if p.file_name()
                .and_then(|n| n.to_str())
                .and_then(Flavor::from_dir_name)
                .is_some()
            {
                return p.parent().map(|parent| parent.to_path_buf());
            }
            return Some(p);
        }
    }
    None
}
