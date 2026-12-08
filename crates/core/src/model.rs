use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Supported World of Warcraft client flavors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Flavor {
    Retail,
    Forever,
    Classic,
    ClassicEra,
    ClassicTbc,
    ClassicPtr,
    Ptr,
    Beta,
}

impl Flavor {
    pub const ALL: &'static [Flavor] = &[
        Flavor::Retail,
        Flavor::Forever,
        Flavor::Classic,
        Flavor::ClassicEra,
        Flavor::ClassicTbc,
        Flavor::ClassicPtr,
        Flavor::Ptr,
        Flavor::Beta,
    ];

    pub fn dir_name(self) -> &'static str {
        match self {
            Flavor::Retail => "_retail_",
            Flavor::Forever => "_forever_",
            Flavor::Classic => "_classic_",
            Flavor::ClassicEra => "_classic_era_",
            Flavor::ClassicTbc => "_anniversary_",
            Flavor::ClassicPtr => "_classic_ptr_",
            Flavor::Ptr => "_ptr_",
            Flavor::Beta => "_beta_",
        }
    }

    pub fn from_dir_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "_retail_" => Some(Flavor::Retail),
            "_forever_" => Some(Flavor::Forever),
            "_classic_" => Some(Flavor::Classic),
            "_classic_era_" => Some(Flavor::ClassicEra),
            "_anniversary_" | "_classic_tbc_" | "_tbc_" => Some(Flavor::ClassicTbc),
            "_classic_ptr_" | "_classic_era_ptr_" => Some(Flavor::ClassicPtr),
            "_ptr_" | "_xptr_" => Some(Flavor::Ptr),
            "_beta_" => Some(Flavor::Beta),
            _ => None,
        }
    }

    pub fn from_cli_str(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "retail" | "_retail_" | "mainline" => Some(Flavor::Retail),
            "forever" | "_forever_" | "camelot" => Some(Flavor::Forever),
            "classic" | "_classic_" | "mop" | "cata" => Some(Flavor::Classic),
            "classic_era" | "era" | "vanilla" | "_classic_era_" => Some(Flavor::ClassicEra),
            "tbc" | "classic_tbc" | "anniversary" | "_anniversary_" => Some(Flavor::ClassicTbc),
            "classic_ptr" | "_classic_ptr_" => Some(Flavor::ClassicPtr),
            "ptr" | "_ptr_" => Some(Flavor::Ptr),
            "beta" | "_beta_" => Some(Flavor::Beta),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Flavor::Retail => "Retail",
            Flavor::Forever => "Forever",
            Flavor::Classic => "Classic",
            Flavor::ClassicEra => "Classic Era",
            Flavor::ClassicTbc => "TBC / Anniv.",
            Flavor::ClassicPtr => "Classic PTR",
            Flavor::Ptr => "PTR",
            Flavor::Beta => "Beta",
        }
    }

    pub fn cli_name(self) -> &'static str {
        match self {
            Flavor::Retail => "retail",
            Flavor::Forever => "forever",
            Flavor::Classic => "classic",
            Flavor::ClassicEra => "classic_era",
            Flavor::ClassicTbc => "tbc",
            Flavor::ClassicPtr => "classic_ptr",
            Flavor::Ptr => "ptr",
            Flavor::Beta => "beta",
        }
    }

    /// CurseForge `gameVersionTypeId` for World of Warcraft (gameId = 1).
    pub fn curseforge_type_id(self) -> u32 {
        match self {
            Flavor::Retail | Flavor::Ptr | Flavor::Beta => 517,
            Flavor::Forever => 88568,
            Flavor::Classic | Flavor::ClassicPtr => 79434, // MoP Classic
            Flavor::ClassicEra => 67408,
            Flavor::ClassicTbc => 73246,
        }
    }

    pub fn from_curseforge_type_id(id: u32) -> Option<Self> {
        match id {
            517 => Some(Flavor::Retail),
            88568 => Some(Flavor::Forever),
            67408 => Some(Flavor::ClassicEra),
            73246 => Some(Flavor::ClassicTbc),
            73713 | 77522 | 79434 | 81212 => Some(Flavor::Classic),
            _ => None,
        }
    }

    /// Version prefix used for matching version strings (e.g. "12.", "1.60.").
    pub fn version_prefixes(self) -> &'static [&'static str] {
        match self {
            Flavor::Retail | Flavor::Ptr | Flavor::Beta => &["12.", "11."],
            Flavor::Forever => &["1.60."],
            Flavor::Classic | Flavor::ClassicPtr => &["5.5.", "4.4."],
            Flavor::ClassicEra => &["1.15."],
            Flavor::ClassicTbc => &["2.5."],
        }
    }

    /// Map a WoW `.toc` `## Interface:` integer (e.g. `120107`, `16001`, `11509`) to a `Flavor`.
    pub fn from_toc_interface(iface: u32) -> Option<Self> {
        match iface {
            16000..=16999 => Some(Flavor::Forever),
            100000..=199999 => Some(Flavor::Retail),
            11000..=11999 => Some(Flavor::ClassicEra),
            20000..=29999 => Some(Flavor::ClassicTbc),
            30000..=59999 => Some(Flavor::Classic),
            _ => None,
        }
    }

    /// BigWigs packager `release.json` flavor identifiers in preference order.
    pub fn release_json_flavors(self) -> &'static [&'static str] {
        match self {
            Flavor::Retail | Flavor::Ptr | Flavor::Beta => &["mainline"],
            Flavor::Forever => &["forever"],
            Flavor::Classic | Flavor::ClassicPtr => &["mists", "cata", "wrath"],
            Flavor::ClassicEra => &["classic"],
            Flavor::ClassicTbc => &["bcc", "tbc"],
        }
    }

    /// Fallback WoW `.toc` interface integer when neither `product.db` nor `.build.info` reports one.
    pub fn default_interface_version(self) -> u32 {
        match self {
            Flavor::Retail | Flavor::Ptr | Flavor::Beta => 120105,
            Flavor::Forever => 16001,
            Flavor::Classic | Flavor::ClassicPtr => 50500,
            Flavor::ClassicEra => 11507,
            Flavor::ClassicTbc => 20505,
        }
    }

    /// Keywords used to prefer flavor-specific GitHub release zip assets.
    pub fn asset_keywords(self) -> &'static [&'static str] {
        match self {
            Flavor::Retail | Flavor::Ptr | Flavor::Beta => &["retail", "mainline"],
            Flavor::Forever => &["forever", "camelot"],
            Flavor::Classic | Flavor::ClassicPtr => &["mists", "mop", "cata", "classic"],
            Flavor::ClassicEra => &["vanilla", "era", "classic"],
            Flavor::ClassicTbc => &["tbc", "bcc", "anniversary"],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseChannel {
    #[default]
    Stable,
    Beta,
    Alpha,
}

impl ReleaseChannel {
    pub fn label(self) -> &'static str {
        match self {
            ReleaseChannel::Stable => "Stable",
            ReleaseChannel::Beta => "Beta",
            ReleaseChannel::Alpha => "Alpha",
        }
    }

    /// CurseForge `releaseType`: 1 = Release, 2 = Beta, 3 = Alpha.
    pub fn allows_cf_release_type(self, rt: u32) -> bool {
        match self {
            ReleaseChannel::Stable => rt == 1,
            ReleaseChannel::Beta => rt <= 2,
            ReleaseChannel::Alpha => true,
        }
    }

    pub fn from_cf_preference(val: u32) -> Self {
        match val {
            2 => ReleaseChannel::Beta,
            3 => ReleaseChannel::Alpha,
            _ => ReleaseChannel::Stable,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    CurseForge,
    GitHub,
    WoWInterface,
    TukUI,
    RaiderIO,
    #[default]
    Local,
}

impl ProviderKind {
    pub fn label(self) -> &'static str {
        match self {
            ProviderKind::CurseForge => "CurseForge",
            ProviderKind::GitHub => "GitHub",
            ProviderKind::WoWInterface => "WoWInterface",
            ProviderKind::TukUI => "TukUI",
            ProviderKind::RaiderIO => "Raider.IO",
            ProviderKind::Local => "Local",
        }
    }
}

/// An author donation / sponsorship link extracted from `.toc` or `.github/FUNDING.yml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FundingLink {
    pub platform: String,
    pub url: String,
}

/// A WoW addon category (CurseForge classId=1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddonCategory {
    pub id: u32,
    pub name: String,
    pub slug: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BrowseSort {
    #[default]
    Popularity,
    TotalDownloads,
    LastUpdated,
}

impl BrowseSort {
    pub fn label(self) -> &'static str {
        match self {
            BrowseSort::Popularity => "Popular",
            BrowseSort::TotalDownloads => "Most Downloads",
            BrowseSort::LastUpdated => "Recently Updated",
        }
    }

    /// CurseForge `/v1/mods/search` `sortField` value.
    pub fn curseforge_sort_field(self) -> &'static str {
        match self {
            BrowseSort::Popularity => "2",
            BrowseSort::TotalDownloads => "6",
            BrowseSort::LastUpdated => "3",
        }
    }

    pub fn next(self) -> Self {
        match self {
            BrowseSort::Popularity => BrowseSort::TotalDownloads,
            BrowseSort::TotalDownloads => BrowseSort::LastUpdated,
            BrowseSort::LastUpdated => BrowseSort::Popularity,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectedFlavor {
    pub flavor: Flavor,
    pub flavor_dir: PathBuf,
    pub addons_dir: PathBuf,
    /// Installed WoW patch/build version from Battle.net `product.db` or `.build.info` (e.g. `"12.1.5.70688"`).
    #[serde(default)]
    pub game_version: Option<String>,
}

/// An installed (and tracked) addon within one WoW flavor.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstalledAddon {
    /// Stable unique key inside a flavor (e.g., "cf:267285", "gh:moody/dejunk", "local:MyAddon").
    pub id: String,
    pub name: String,
    pub author: String,
    pub notes: String,
    pub version: String,
    pub primary_folder: String,
    pub folders: Vec<String>,
    pub provider: ProviderKind,

    // Cross-provider external IDs (used for primary lookup + automatic fallback)
    #[serde(default)]
    pub curseforge_id: Option<u32>,
    #[serde(default)]
    pub curseforge_file_id: Option<u32>,
    #[serde(default)]
    pub curseforge_slug: Option<String>,
    #[serde(default)]
    pub github_repo: Option<String>,
    #[serde(default)]
    pub wowi_id: Option<u32>,
    #[serde(default)]
    pub wago_id: Option<String>,
    #[serde(default)]
    pub tukui_slug: Option<String>,
    #[serde(default)]
    pub website_url: Option<String>,
    #[serde(default)]
    pub source_url: Option<String>,

    #[serde(default)]
    pub channel: ReleaseChannel,
    #[serde(default)]
    pub ignored: bool,
    /// Exclude this individual addon from automatic updates (manual Update button still works).
    #[serde(default)]
    pub auto_update_disabled: bool,
    #[serde(default)]
    pub allow_cf_distribution: Option<bool>,
    #[serde(default)]
    pub installed_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub file_name_on_disk: Option<String>,
    /// Required addon folder dependencies declared via `.toc` `## RequiredDeps:` / `## Dependencies:`.
    #[serde(default)]
    pub required_deps: Vec<String>,
    /// Optional addon category from `.toc` `## X-Category:` or provider metadata.
    #[serde(default)]
    pub category: Option<String>,
    /// Optional author funding / donation links (`Ko-fi`, `Patreon`, `GitHub Sponsors`, etc.).
    #[serde(default)]
    pub funding_links: Vec<FundingLink>,
    /// True when managed by an external updater (e.g. Raider.IO desktop app) so WoWForge leaves it alone.
    #[serde(default)]
    pub externally_managed: bool,

    /// Transient / cached update status populated by `check_updates`.
    #[serde(default)]
    pub latest_update: Option<AddonUpdate>,
}

impl InstalledAddon {
    pub fn has_update(&self) -> bool {
        if self.ignored || self.externally_managed {
            return false;
        }
        self.latest_update
            .as_ref()
            .map(|u| u.is_newer)
            .unwrap_or(false)
    }

    pub fn is_browser_only_update(&self) -> bool {
        self.latest_update
            .as_ref()
            .map(|u| u.is_newer && u.download_url.is_none() && u.manual_download_url.is_some())
            .unwrap_or(false)
    }

    pub fn is_auto_update_eligible(&self) -> bool {
        if self.ignored || self.externally_managed || self.auto_update_disabled {
            return false;
        }
        self.latest_update
            .as_ref()
            .map(|u| u.is_newer && u.download_url.is_some())
            .unwrap_or(false)
    }

    /// Returns `true` if this addon's pending update targets a WoW patch newer than `installed_game_ver`.
    pub fn has_game_version_mismatch(&self, installed_game_ver: Option<&str>) -> bool {
        let Some(inst) = installed_game_ver else {
            return false;
        };
        let Some(target) = self
            .latest_update
            .as_ref()
            .filter(|u| u.is_newer)
            .and_then(|u| u.target_game_version.as_deref())
        else {
            return false;
        };
        crate::product_db::is_target_newer_than_installed(target, inst)
    }

    /// Return all providers this addon can switch between based on its known IDs.
    pub fn available_providers(&self) -> Vec<ProviderKind> {
        let mut out = Vec::new();
        if self.curseforge_id.is_some() {
            out.push(ProviderKind::CurseForge);
        }
        if self.github_repo.is_some() {
            out.push(ProviderKind::GitHub);
        }
        if self.wowi_id.is_some() {
            out.push(ProviderKind::WoWInterface);
        }
        if self.tukui_slug.is_some() {
            out.push(ProviderKind::TukUI);
        }
        out
    }

    /// Return any `.toc` required dependencies that are not present among installed folders
    /// (case-insensitive, excluding built-in `Blizzard_*` addons and folders owned by this addon).
    pub fn missing_required_deps(&self, installed_folders_lc: &std::collections::HashSet<String>) -> Vec<String> {
        let mut missing = Vec::new();
        for dep in &self.required_deps {
            let lc = dep.trim().to_ascii_lowercase();
            if lc.is_empty() || lc.starts_with("blizzard_") {
                continue;
            }
            let self_owned = self
                .folders
                .iter()
                .any(|f| f.eq_ignore_ascii_case(&lc));
            if !self_owned && !installed_folders_lc.contains(&lc) && !missing.iter().any(|m: &String| m.eq_ignore_ascii_case(dep)) {
                missing.push(dep.clone());
            }
        }
        missing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_addon(ignored: bool, auto_disabled: bool, has_direct_url: bool) -> InstalledAddon {
        InstalledAddon {
            id: "cf:1".into(),
            name: "Sample".into(),
            author: "Author".into(),
            notes: String::new(),
            version: "1.0".into(),
            primary_folder: "Sample".into(),
            folders: vec!["Sample".into()],
            provider: ProviderKind::CurseForge,
            curseforge_id: Some(1),
            curseforge_file_id: Some(10),
            curseforge_slug: None,
            github_repo: None,
            wowi_id: None,
            wago_id: None,
            tukui_slug: None,
            website_url: None,
            source_url: None,
            channel: ReleaseChannel::Stable,
            ignored,
            auto_update_disabled: auto_disabled,
            allow_cf_distribution: Some(true),
            installed_at: None,
            file_name_on_disk: None,
            required_deps: Vec::new(),
            category: None,
            funding_links: Vec::new(),
            externally_managed: false,
            latest_update: Some(AddonUpdate {
                provider: ProviderKind::CurseForge,
                latest_version: "2.0".into(),
                latest_file_id: Some(20),
                file_name: "Sample-2.0.zip".into(),
                download_url: if has_direct_url {
                    Some("https://example.invalid/Sample-2.0.zip".into())
                } else {
                    None
                },
                manual_download_url: Some("https://example.invalid/download".into()),
                published_at: None,
                changelog: None,
                is_newer: true,
                via_fallback: false,
                fallback_note: None,
                target_game_version: None,
            }),
        }
    }

    #[test]
    fn auto_update_eligibility_respects_per_addon_exclusion() {
        assert!(sample_addon(false, false, true).is_auto_update_eligible());
        assert!(!sample_addon(false, true, true).is_auto_update_eligible());
        assert!(!sample_addon(true, false, true).is_auto_update_eligible());
        assert!(!sample_addon(false, false, false).is_auto_update_eligible());
    }

    #[test]
    fn maps_toc_interface_numbers_to_flavors() {
        assert_eq!(Flavor::from_toc_interface(16001), Some(Flavor::Forever));
        assert_eq!(Flavor::from_toc_interface(120107), Some(Flavor::Retail));
        assert_eq!(Flavor::from_toc_interface(11509), Some(Flavor::ClassicEra));
        assert_eq!(Flavor::from_toc_interface(20506), Some(Flavor::ClassicTbc));
        assert_eq!(Flavor::from_toc_interface(50504), Some(Flavor::Classic));
    }

    #[test]
    fn detects_missing_required_deps_and_game_version_mismatch() {
        let mut addon = sample_addon(false, false, true);
        addon.required_deps = vec![
            "Blizzard_CombatLog".into(),
            "Sample".into(),
            "Ace3".into(),
            "MissingLib".into(),
        ];
        let installed: std::collections::HashSet<String> =
            ["sample".to_string(), "ace3".to_string()].into_iter().collect();
        assert_eq!(addon.missing_required_deps(&installed), vec!["MissingLib".to_string()]);

        addon.latest_update.as_mut().unwrap().target_game_version = Some("12.2.0".into());
        assert!(addon.has_game_version_mismatch(Some("12.1.5.70688")));
        assert!(!addon.has_game_version_mismatch(Some("12.2.0.80000")));

        addon.github_repo = Some("owner/sample".into());
        assert_eq!(
            addon.available_providers(),
            vec![ProviderKind::CurseForge, ProviderKind::GitHub]
        );
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddonUpdate {
    pub provider: ProviderKind,
    pub latest_version: String,
    pub latest_file_id: Option<u32>,
    pub file_name: String,
    /// Direct zip URL if available via API (None if CurseForge author opted out & no fallback found).
    pub download_url: Option<String>,
    /// Official web page URL for 1-click browser download when `download_url` is None.
    pub manual_download_url: Option<String>,
    pub published_at: Option<DateTime<Utc>>,
    pub changelog: Option<String>,
    pub is_newer: bool,
    pub via_fallback: bool,
    pub fallback_note: Option<String>,
    /// Target WoW patch version declared by the release (e.g. `"12.2.0"`), used for patch-mismatch warnings.
    #[serde(default)]
    pub target_game_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResult {
    pub provider: ProviderKind,
    pub external_id: String,
    pub name: String,
    pub author: String,
    pub summary: String,
    pub download_count: u64,
    pub latest_version: String,
    pub website_url: Option<String>,
    pub curseforge_id: Option<u32>,
    pub curseforge_slug: Option<String>,
    pub github_repo: Option<String>,
    pub wowi_id: Option<u32>,
    pub tukui_slug: Option<String>,
    pub allow_distribution: bool,
    pub direct_download_url: Option<String>,
    pub file_name: Option<String>,
    pub file_id: Option<u32>,
    /// Required CurseForge dependency mod IDs (relationType = 3) for automatic dependency installation.
    #[serde(default)]
    pub required_dependency_cf_ids: Vec<u32>,
    /// Author funding/donation links if known.
    #[serde(default)]
    pub funding_links: Vec<FundingLink>,
    /// Category names for Browse display.
    #[serde(default)]
    pub categories: Vec<String>,
}

/// A historical or alternate release version available to install/revert to.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddonVersionEntry {
    pub provider: ProviderKind,
    pub version: String,
    pub file_id: Option<u32>,
    pub file_name: String,
    pub channel: ReleaseChannel,
    pub published_at: Option<DateTime<Utc>>,
    pub download_url: Option<String>,
    pub manual_download_url: Option<String>,
    pub changelog: Option<String>,
    pub is_installed: bool,
}

/// A recent `.zip` file found in `~/Downloads` that looks like a WoW addon archive.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalZipCandidate {
    pub path: PathBuf,
    pub file_name: String,
    pub size_bytes: u64,
    pub modified_at: DateTime<Utc>,
    pub detected_folders: Vec<String>,
    /// Flavors declared by `## Interface:` inside the zip's `.toc` file(s).
    #[serde(default)]
    pub supported_flavors: Vec<Flavor>,
    /// Best target flavor for this zip (matched installed addon or `.toc` interface).
    #[serde(default)]
    pub recommended_flavor: Option<Flavor>,
    pub matched_addon_id: Option<String>,
    pub matched_addon_name: Option<String>,
    #[serde(default)]
    pub matched_flavor: Option<Flavor>,
    /// True if the matched addon already has this exact filename installed on disk.
    #[serde(default)]
    pub already_installed: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PersistedState {
    pub last_check: Option<DateTime<Utc>>,
    pub flavors: BTreeMap<Flavor, Vec<InstalledAddon>>,
}
