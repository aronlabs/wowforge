use crate::model::{Flavor, InstalledAddon, ProviderKind, ReleaseChannel};
use crate::providers::extract_github_repo;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Deserialize)]
struct CfInstance {
    #[serde(rename = "installPath")]
    install_path: Option<String>,
    #[serde(rename = "gameVersionTypeId")]
    game_version_type_id: Option<u32>,
    #[serde(rename = "installedAddons")]
    installed_addons: Option<Vec<CfInstalledAddon>>,
}

#[derive(Debug, Deserialize)]
struct CfInstalledAddon {
    #[serde(rename = "addonID")]
    addon_id: u32,
    name: String,
    #[serde(rename = "primaryAuthor")]
    primary_author: Option<String>,
    #[serde(rename = "allowModDistribution")]
    allow_mod_distribution: Option<bool>,
    #[serde(rename = "webSiteURL")]
    website_url: Option<String>,
    #[serde(rename = "sourceURL")]
    source_url: Option<String>,
    #[serde(rename = "issuesURL")]
    issues_url: Option<String>,
    #[serde(rename = "fileNameOnDisk")]
    file_name_on_disk: Option<String>,
    #[serde(rename = "dateInstalled")]
    date_installed: Option<DateTime<Utc>>,
    #[serde(rename = "preferenceReleaseType")]
    preference_release_type: Option<u32>,
    #[serde(rename = "isLocked")]
    is_locked: Option<bool>,
    #[serde(rename = "installedFile")]
    installed_file: Option<CfFile>,
}

#[derive(Debug, Deserialize)]
struct CfFile {
    id: u32,
    #[serde(rename = "fileName")]
    file_name: Option<String>,
    #[serde(rename = "displayName")]
    display_name: Option<String>,
    modules: Option<Vec<CfModule>>,
}

#[derive(Debug, Deserialize)]
struct CfModule {
    foldername: String,
}

pub fn curseforge_instances_path() -> Option<PathBuf> {
    let rel = Path::new("CurseForge")
        .join("agent")
        .join("GameInstances")
        .join("AddonGameInstance.json");
    let mut candidates = Vec::new();
    if let Some(cfg) = dirs::config_dir() {
        candidates.push(cfg.join(&rel));
    }
    if let Some(local) = dirs::data_local_dir() {
        candidates.push(local.join(&rel));
    }
    if let Some(home) = dirs::home_dir() {
        candidates.push(home.join("curseforge").join("agent").join("GameInstances").join("AddonGameInstance.json"));
    }
    candidates.into_iter().find(|p| p.is_file())
}

pub fn discover_wow_roots_from_curseforge() -> Option<Vec<PathBuf>> {
    let path = curseforge_instances_path()?;
    let raw = std::fs::read_to_string(path).ok()?;
    let instances: Vec<CfInstance> = serde_json::from_str(&raw).ok()?;
    let mut roots = Vec::new();
    for inst in instances {
        if let Some(ip) = inst.install_path {
            let p = PathBuf::from(ip.trim_end_matches(['/', '\\']));
            if let Some(parent) = p.parent() {
                if parent.is_dir() {
                    roots.push(parent.to_path_buf());
                }
            }
        }
    }
    Some(roots)
}

/// Read CurseForge's `AddonGameInstance.json` (strictly read-only) and return imported addons per flavor.
pub fn import_from_curseforge() -> BTreeMap<Flavor, Vec<InstalledAddon>> {
    let mut out: BTreeMap<Flavor, Vec<InstalledAddon>> = BTreeMap::new();
    let Some(path) = curseforge_instances_path() else {
        return out;
    };
    let Ok(raw) = std::fs::read_to_string(path) else {
        return out;
    };
    let Ok(instances) = serde_json::from_str::<Vec<CfInstance>>(&raw) else {
        return out;
    };

    for inst in instances {
        let flavor = inst
            .install_path
            .as_deref()
            .and_then(|p| {
                Path::new(p.trim_end_matches(['/', '\\']))
                    .file_name()
                    .and_then(|n| n.to_str())
                    .and_then(Flavor::from_dir_name)
            })
            .or_else(|| {
                inst.game_version_type_id
                    .and_then(Flavor::from_curseforge_type_id)
            });

        let Some(flavor) = flavor else {
            continue;
        };

        let mut list = Vec::new();
        for a in inst.installed_addons.unwrap_or_default() {
            let mut folders: Vec<String> = a
                .installed_file
                .as_ref()
                .and_then(|f| f.modules.as_ref())
                .map(|mods| mods.iter().map(|m| m.foldername.clone()).collect())
                .unwrap_or_default();
            folders.sort();
            folders.dedup();

            let primary_folder = folders
                .first()
                .cloned()
                .unwrap_or_else(|| a.name.clone());

            let cf_slug = a.website_url.as_deref().and_then(extract_cf_slug);
            let source_url = a.source_url.clone().or_else(|| a.issues_url.clone());
            let github_repo = a
                .source_url
                .as_deref()
                .and_then(extract_github_repo)
                .or_else(|| a.issues_url.as_deref().and_then(extract_github_repo))
                .or_else(|| {
                    crate::providers::known_github_fallback(a.addon_id).map(|s| s.to_string())
                });

            let file_name = a
                .installed_file
                .as_ref()
                .and_then(|f| f.file_name.clone())
                .or_else(|| a.file_name_on_disk.clone());

            let version = a
                .installed_file
                .as_ref()
                .and_then(|f| f.display_name.clone().or_else(|| f.file_name.clone()))
                .unwrap_or_default();

            list.push(InstalledAddon {
                id: format!("cf:{}", a.addon_id),
                name: a.name,
                author: a.primary_author.unwrap_or_default(),
                notes: String::new(),
                version,
                primary_folder,
                folders,
                provider: ProviderKind::CurseForge,
                curseforge_id: Some(a.addon_id),
                curseforge_file_id: a.installed_file.as_ref().map(|f| f.id),
                curseforge_slug: cf_slug,
                github_repo,
                wowi_id: None,
                wago_id: None,
                tukui_slug: None,
                website_url: a.website_url,
                source_url,
                channel: a
                    .preference_release_type
                    .map(ReleaseChannel::from_cf_preference)
                    .unwrap_or_default(),
                ignored: a.is_locked.unwrap_or(false),
                auto_update_disabled: false,
                allow_cf_distribution: a.allow_mod_distribution,
                installed_at: a.date_installed,
                file_name_on_disk: file_name,
                required_deps: Vec::new(),
                category: None,
                funding_links: Vec::new(),
                externally_managed: false,
                latest_update: None,
            });
        }

        out.entry(flavor).or_default().extend(list);
    }

    out
}

pub fn extract_cf_slug(url: &str) -> Option<String> {
    let idx = url.find("/addons/")?;
    let rest = &url[idx + 8..];
    let slug = rest.split(['/', '?', '#']).next()?.trim();
    if slug.is_empty() {
        None
    } else {
        Some(slug.to_string())
    }
}
