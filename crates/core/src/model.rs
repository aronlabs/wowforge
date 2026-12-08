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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    CurseForge,
    GitHub,
    WoWInterface,
    TukUI,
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
            ProviderKind::Local => "Local",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectedFlavor {
    pub flavor: Flavor,
    pub flavor_dir: PathBuf,
    pub addons_dir: PathBuf,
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

    /// Transient / cached update status populated by `check_updates`.
    #[serde(default)]
    pub latest_update: Option<AddonUpdate>,
}

impl InstalledAddon {
    pub fn has_update(&self) -> bool {
        if self.ignored {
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
        if self.ignored || self.auto_update_disabled {
            return false;
        }
        self.latest_update
            .as_ref()
            .map(|u| u.is_newer && u.download_url.is_some())
            .unwrap_or(false)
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
