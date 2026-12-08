use crate::model::{
    AddonUpdate, AddonVersionEntry, Flavor, ProviderKind, ReleaseChannel, SearchResult,
};
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const CF_BASE: &str = "https://api.curseforge.com/v1";
const WOW_GAME_ID: u32 = 1;
const WOW_ADDONS_CLASS_ID: u32 = 1;

#[derive(Debug, Deserialize)]
struct CfEnvelope<T> {
    data: T,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CfMod {
    pub id: u32,
    pub name: String,
    pub slug: String,
    pub summary: Option<String>,
    pub download_count: Option<u64>,
    pub allow_mod_distribution: Option<bool>,
    pub links: Option<CfLinks>,
    pub authors: Option<Vec<CfAuthor>>,
    pub latest_files: Option<Vec<CfFile>>,
    pub latest_files_indexes: Option<Vec<CfFileIndex>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CfLinks {
    pub website_url: Option<String>,
    pub source_url: Option<String>,
    pub issues_url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CfAuthor {
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CfFile {
    pub id: u32,
    pub display_name: Option<String>,
    pub file_name: String,
    pub release_type: u32,
    pub file_date: Option<DateTime<Utc>>,
    pub download_url: Option<String>,
    pub game_versions: Option<Vec<String>>,
    pub sortable_game_versions: Option<Vec<CfSortableVersion>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CfSortableVersion {
    pub game_version_name: Option<String>,
    pub game_version_type_id: Option<u32>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CfFileIndex {
    pub file_id: u32,
    pub filename: String,
    pub release_type: u32,
    pub game_version_type_id: Option<u32>,
}

#[derive(Debug, Serialize)]
struct ModsBatchBody<'a> {
    #[serde(rename = "modIds")]
    mod_ids: &'a [u32],
}

#[derive(Debug, Serialize)]
struct FingerprintsBody<'a> {
    fingerprints: &'a [u32],
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CfFingerprintResult {
    pub exact_matches: Vec<CfFingerprintMatch>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CfFingerprintMatch {
    pub id: u32,
    pub file: CfFile,
}

pub struct CurseForgeClient<'a> {
    client: &'a reqwest::Client,
    api_key: &'a str,
}

impl<'a> CurseForgeClient<'a> {
    pub fn new(client: &'a reqwest::Client, api_key: &'a str) -> Self {
        Self { client, api_key }
    }

    pub fn is_configured(&self) -> bool {
        !self.api_key.trim().is_empty()
    }

    /// Quick connectivity + key validation against CurseForge API.
    pub async fn test_key(&self) -> Result<()> {
        if !self.is_configured() {
            bail!("CurseForge API key is empty");
        }
        let url = format!("{CF_BASE}/games/{WOW_GAME_ID}");
        let resp = self
            .client
            .get(&url)
            .header("x-api-key", self.api_key.trim())
            .header("Accept", "application/json")
            .header("User-Agent", format!("wowforge/{}", crate::self_update::CURRENT_VERSION))
            .send()
            .await
            .context("Failed to reach api.curseforge.com")?;
        if resp.status().is_success() {
            Ok(())
        } else {
            bail!("CurseForge API rejected key (HTTP {})", resp.status())
        }
    }

    /// Fetch full metadata for a batch of CurseForge mod IDs in a single request.
    pub async fn get_mods(&self, mod_ids: &[u32]) -> Result<HashMap<u32, CfMod>> {
        if !self.is_configured() || mod_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let mut out = HashMap::new();
        for chunk in mod_ids.chunks(50) {
            let url = format!("{CF_BASE}/mods");
            let resp = self
                .client
                .post(&url)
                .header("x-api-key", self.api_key.trim())
                .header("Accept", "application/json")
                .header("User-Agent", format!("wowforge/{}", crate::self_update::CURRENT_VERSION))
                .json(&ModsBatchBody { mod_ids: chunk })
                .send()
                .await
                .context("CurseForge batch mods request failed")?;
            if !resp.status().is_success() {
                bail!("CurseForge /v1/mods failed (HTTP {})", resp.status());
            }
            let env: CfEnvelope<Vec<CfMod>> = resp.json().await?;
            for m in env.data {
                out.insert(m.id, m);
            }
        }
        Ok(out)
    }

    /// Fetch files for a single mod filtered by flavor's `gameVersionTypeId`.
    pub async fn get_mod_files(&self, mod_id: u32, flavor: Flavor) -> Result<Vec<CfFile>> {
        if !self.is_configured() {
            return Ok(Vec::new());
        }
        let url = format!(
            "{CF_BASE}/mods/{mod_id}/files?gameVersionTypeId={}&pageSize=20",
            flavor.curseforge_type_id()
        );
        let resp = self
            .client
            .get(&url)
            .header("x-api-key", self.api_key.trim())
            .header("Accept", "application/json")
            .header("User-Agent", format!("wowforge/{}", crate::self_update::CURRENT_VERSION))
            .send()
            .await?;
        if !resp.status().is_success() {
            bail!(
                "CurseForge /v1/mods/{mod_id}/files failed (HTTP {})",
                resp.status()
            );
        }
        let env: CfEnvelope<Vec<CfFile>> = resp.json().await?;
        Ok(env.data)
    }

    /// Fetch one specific file record by `(mod_id, file_id)` (used for `curseforge://install?addonId=...&fileId=...`).
    pub async fn get_mod_file(&self, mod_id: u32, file_id: u32) -> Result<CfFile> {
        if !self.is_configured() {
            bail!("CurseForge API key is not configured");
        }
        let url = format!("{CF_BASE}/mods/{mod_id}/files/{file_id}");
        let resp = self
            .client
            .get(&url)
            .header("x-api-key", self.api_key.trim())
            .header("Accept", "application/json")
            .header("User-Agent", format!("wowforge/{}", crate::self_update::CURRENT_VERSION))
            .send()
            .await?;
        if !resp.status().is_success() {
            bail!(
                "CurseForge /v1/mods/{mod_id}/files/{file_id} failed (HTTP {})",
                resp.status()
            );
        }
        let env: CfEnvelope<CfFile> = resp.json().await?;
        Ok(env.data)
    }

    /// Look up a single CurseForge WoW addon by exact URL slug (`GET /v1/mods/search?gameId=1&slug=...`).
    pub async fn search_by_slug(&self, slug: &str, flavor: Flavor) -> Result<Option<SearchResult>> {
        if !self.is_configured() {
            return Ok(None);
        }
        let resp = self
            .client
            .get(format!("{CF_BASE}/mods/search"))
            .header("x-api-key", self.api_key.trim())
            .header("Accept", "application/json")
            .header("User-Agent", format!("wowforge/{}", crate::self_update::CURRENT_VERSION))
            .query(&[
                ("gameId", WOW_GAME_ID.to_string()),
                ("classId", WOW_ADDONS_CLASS_ID.to_string()),
                ("slug", slug.trim().to_ascii_lowercase()),
            ])
            .send()
            .await?;
        if !resp.status().is_success() {
            bail!("CurseForge slug search failed (HTTP {})", resp.status());
        }
        let env: CfEnvelope<Vec<CfMod>> = resp.json().await?;
        let Some(m) = env.data.into_iter().next() else {
            return Ok(None);
        };
        let files = self.get_mod_files(m.id, flavor).await.unwrap_or_default();
        let best_file = pick_best_cf_file(&files, flavor, ReleaseChannel::Stable).or_else(|| {
            pick_best_cf_file(
                m.latest_files.as_deref().unwrap_or(&[]),
                flavor,
                ReleaseChannel::Stable,
            )
        });
        let allow_dist = m.allow_mod_distribution.unwrap_or(true);
        let download_url = if allow_dist {
            best_file.as_ref().and_then(|f| f.download_url.clone())
        } else {
            None
        };
        let author = m
            .authors
            .as_ref()
            .and_then(|a| a.first())
            .map(|a| a.name.clone())
            .unwrap_or_default();
        let github_repo = m
            .links
            .as_ref()
            .and_then(|l| {
                l.source_url
                    .as_deref()
                    .and_then(crate::providers::extract_github_repo)
                    .or_else(|| {
                        l.issues_url
                            .as_deref()
                            .and_then(crate::providers::extract_github_repo)
                    })
            })
            .or_else(|| crate::providers::known_github_fallback(m.id).map(|s| s.to_string()));
        Ok(Some(SearchResult {
            provider: ProviderKind::CurseForge,
            external_id: format!("cf:{}", m.id),
            name: m.name,
            author,
            summary: m.summary.unwrap_or_default(),
            download_count: m.download_count.unwrap_or(0),
            latest_version: best_file
                .as_ref()
                .map(|f| f.display_name.clone().unwrap_or_else(|| f.file_name.clone()))
                .unwrap_or_else(|| "—".into()),
            website_url: m.links.and_then(|l| l.website_url),
            curseforge_id: Some(m.id),
            curseforge_slug: Some(m.slug),
            github_repo,
            wowi_id: None,
            tukui_slug: None,
            allow_distribution: allow_dist,
            direct_download_url: download_url,
            file_name: best_file.as_ref().map(|f| f.file_name.clone()),
            file_id: best_file.as_ref().map(|f| f.id),
        }))
    }

    /// Fetch version history (up to 25 recent releases) for a mod on `flavor`.
    pub async fn list_versions(
        &self,
        mod_id: u32,
        slug: Option<&str>,
        flavor: Flavor,
        allow_dist: bool,
        installed_file_id: Option<u32>,
        installed_version: &str,
    ) -> Result<Vec<AddonVersionEntry>> {
        let mut files = self.get_mod_files(mod_id, flavor).await?;
        files.sort_by(|a, b| b.file_date.cmp(&a.file_date).then(b.id.cmp(&a.id)));

        let mut out = Vec::with_capacity(files.len());
        for f in files {
            let ver = f
                .display_name
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| f.file_name.clone());
            let is_installed = match installed_file_id {
                Some(cur) => cur == f.id,
                None => {
                    ver.eq_ignore_ascii_case(installed_version)
                        || f.file_name.eq_ignore_ascii_case(installed_version)
                }
            };
            let channel = match f.release_type {
                2 => ReleaseChannel::Beta,
                3 => ReleaseChannel::Alpha,
                _ => ReleaseChannel::Stable,
            };
            let download_url = if allow_dist {
                f.download_url.clone().filter(|s| !s.is_empty())
            } else {
                None
            };
            let manual_download_url = slug.map(|s| {
                format!("https://www.curseforge.com/wow/addons/{s}/download/{}", f.id)
            });
            out.push(AddonVersionEntry {
                provider: ProviderKind::CurseForge,
                version: ver,
                file_id: Some(f.id),
                file_name: f.file_name,
                channel,
                published_at: f.file_date,
                download_url,
                manual_download_url,
                changelog: None,
                is_installed,
            });
        }
        Ok(out)
    }

    /// Match local addon folder fingerprints against CurseForge's database.
    pub async fn match_fingerprints(&self, hashes: &[u32]) -> Result<Vec<CfFingerprintMatch>> {
        if !self.is_configured() || hashes.is_empty() {
            return Ok(Vec::new());
        }
        let url = format!("{CF_BASE}/fingerprints/{WOW_GAME_ID}");
        let resp = self
            .client
            .post(&url)
            .header("x-api-key", self.api_key.trim())
            .header("Accept", "application/json")
            .header("User-Agent", format!("wowforge/{}", crate::self_update::CURRENT_VERSION))
            .json(&FingerprintsBody {
                fingerprints: hashes,
            })
            .send()
            .await?;
        if !resp.status().is_success() {
            bail!("CurseForge fingerprint lookup failed (HTTP {})", resp.status());
        }
        let env: CfEnvelope<CfFingerprintResult> = resp.json().await?;
        Ok(env.data.exact_matches)
    }

    /// Fetch changelog HTML/text for a specific mod file.
    pub async fn get_changelog(&self, mod_id: u32, file_id: u32) -> Result<String> {
        if !self.is_configured() {
            return Ok(String::new());
        }
        let url = format!("{CF_BASE}/mods/{mod_id}/files/{file_id}/changelog");
        let resp = self
            .client
            .get(&url)
            .header("x-api-key", self.api_key.trim())
            .header("Accept", "application/json")
            .header("User-Agent", format!("wowforge/{}", crate::self_update::CURRENT_VERSION))
            .send()
            .await?;
        if !resp.status().is_success() {
            return Ok(String::new());
        }
        let env: CfEnvelope<String> = resp.json().await?;
        Ok(strip_html_tags(&env.data))
    }

    /// Search CurseForge WoW addons for a given flavor.
    pub async fn search(
        &self,
        query: &str,
        flavor: Flavor,
        page_size: u32,
    ) -> Result<Vec<SearchResult>> {
        if !self.is_configured() {
            return Ok(Vec::new());
        }
        let mut req = self
            .client
            .get(format!("{CF_BASE}/mods/search"))
            .header("x-api-key", self.api_key.trim())
            .header("Accept", "application/json")
            .header("User-Agent", format!("wowforge/{}", crate::self_update::CURRENT_VERSION))
            .query(&[
                ("gameId", WOW_GAME_ID.to_string()),
                ("classId", WOW_ADDONS_CLASS_ID.to_string()),
                ("gameVersionTypeId", flavor.curseforge_type_id().to_string()),
                ("sortField", "2".to_string()), // Popularity
                ("sortOrder", "desc".to_string()),
                ("pageSize", page_size.to_string()),
            ]);
        if !query.trim().is_empty() {
            req = req.query(&[("searchFilter", query.trim())]);
        }

        let resp = req.send().await?;
        if !resp.status().is_success() {
            bail!("CurseForge search failed (HTTP {})", resp.status());
        }
        let env: CfEnvelope<Vec<CfMod>> = resp.json().await?;
        let mut results = Vec::with_capacity(env.data.len());
        for m in env.data {
            let best_file = pick_best_cf_file(
                m.latest_files.as_deref().unwrap_or(&[]),
                flavor,
                ReleaseChannel::Stable,
            );
            let allow_dist = m.allow_mod_distribution.unwrap_or(true);
            let download_url = if allow_dist {
                best_file.as_ref().and_then(|f| f.download_url.clone())
            } else {
                None
            };
            let author = m
                .authors
                .as_ref()
                .and_then(|a| a.first())
                .map(|a| a.name.clone())
                .unwrap_or_default();
            let github_repo = m
                .links
                .as_ref()
                .and_then(|l| {
                    l.source_url
                        .as_deref()
                        .and_then(crate::providers::extract_github_repo)
                        .or_else(|| {
                            l.issues_url
                                .as_deref()
                                .and_then(crate::providers::extract_github_repo)
                        })
                })
                .or_else(|| crate::providers::known_github_fallback(m.id).map(|s| s.to_string()));

            results.push(SearchResult {
                provider: ProviderKind::CurseForge,
                external_id: format!("cf:{}", m.id),
                name: m.name,
                author,
                summary: m.summary.unwrap_or_default(),
                download_count: m.download_count.unwrap_or(0),
                latest_version: best_file
                    .as_ref()
                    .map(|f| f.display_name.clone().unwrap_or_else(|| f.file_name.clone()))
                    .unwrap_or_else(|| "—".into()),
                website_url: m.links.and_then(|l| l.website_url),
                curseforge_id: Some(m.id),
                curseforge_slug: Some(m.slug),
                github_repo,
                wowi_id: None,
                tukui_slug: None,
                allow_distribution: allow_dist,
                direct_download_url: download_url,
                file_name: best_file.as_ref().map(|f| f.file_name.clone()),
                file_id: best_file.as_ref().map(|f| f.id),
            });
        }
        Ok(results)
    }
}

/// Choose the newest file matching `flavor` and `channel`.
pub fn pick_best_cf_file(
    files: &[CfFile],
    flavor: Flavor,
    channel: ReleaseChannel,
) -> Option<CfFile> {
    let target_type = flavor.curseforge_type_id();
    let prefixes = flavor.version_prefixes();

    let matches_flavor = |f: &CfFile| -> bool {
        if let Some(svs) = &f.sortable_game_versions {
            if svs.iter().any(|s| s.game_version_type_id == Some(target_type)) {
                return true;
            }
        }
        if let Some(gvs) = &f.game_versions {
            if gvs
                .iter()
                .any(|v| prefixes.iter().any(|p| v.starts_with(p)))
            {
                return true;
            }
        }
        false
    };

    let mut matching: Vec<&CfFile> = files
        .iter()
        .filter(|f| matches_flavor(f) && channel.allows_cf_release_type(f.release_type))
        .collect();

    // Fall back to any release type for this flavor if e.g. addon only publishes Betas
    if matching.is_empty() {
        matching = files.iter().filter(|f| matches_flavor(f)).collect();
    }

    matching.sort_by(|a, b| b.file_date.cmp(&a.file_date).then(b.id.cmp(&a.id)));
    matching.first().copied().cloned()
}

pub fn build_cf_update(
    cf_mod: &CfMod,
    best_file: &CfFile,
    installed_file_id: Option<u32>,
    installed_version: &str,
) -> AddonUpdate {
    let allow_dist = cf_mod.allow_mod_distribution.unwrap_or(true);
    let download_url = if allow_dist {
        best_file.download_url.clone().filter(|s| !s.is_empty())
    } else {
        None
    };
    let manual_url = Some(format!(
        "https://www.curseforge.com/wow/addons/{}/download/{}",
        cf_mod.slug, best_file.id
    ));
    let latest_version = best_file
        .display_name
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| best_file.file_name.clone());

    let is_newer = match installed_file_id {
        Some(cur_id) => best_file.id > cur_id,
        None => {
            !latest_version.eq_ignore_ascii_case(installed_version)
                && !best_file.file_name.eq_ignore_ascii_case(installed_version)
        }
    };

    AddonUpdate {
        provider: ProviderKind::CurseForge,
        latest_version,
        latest_file_id: Some(best_file.id),
        file_name: best_file.file_name.clone(),
        download_url,
        manual_download_url: manual_url,
        published_at: best_file.file_date,
        changelog: None,
        is_newer,
        via_fallback: false,
        fallback_note: if !allow_dist {
            Some("Author opted out of 3rd-party CurseForge API downloads".into())
        } else {
            None
        },
    }
}

fn strip_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .trim()
        .to_string()
}
