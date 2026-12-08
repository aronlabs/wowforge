use crate::model::{
    AddonUpdate, AddonVersionEntry, Flavor, FundingLink, ProviderKind, ReleaseChannel, SearchResult,
};
use crate::product_db::interface_to_version_string;
use crate::resilience::global_provider_health;
use anyhow::{bail, Result};
use chrono::{DateTime, Utc};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct GhRelease {
    pub tag_name: String,
    pub name: Option<String>,
    pub prerelease: bool,
    pub draft: bool,
    pub html_url: String,
    pub published_at: Option<DateTime<Utc>>,
    pub body: Option<String>,
    pub assets: Vec<GhAsset>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GhAsset {
    pub name: String,
    pub browser_download_url: String,
    /// GitHub REST API asset endpoint (`https://api.github.com/repos/.../releases/assets/<id>`).
    /// Supports private repo downloads when paired with `Authorization: Bearer <PAT>` + `Accept: application/octet-stream`.
    #[serde(default)]
    pub url: String,
}

/// BigWigsMods/packager `release.json` schema attached to many WoW addon GitHub releases.
#[derive(Debug, Clone, Deserialize)]
pub struct ReleaseMeta {
    #[serde(default)]
    pub releases: Vec<ReleaseMetaItem>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReleaseMetaItem {
    pub filename: String,
    #[serde(default)]
    pub nolib: bool,
    #[serde(default)]
    pub metadata: Vec<ReleaseMetaItemMetadata>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReleaseMetaItemMetadata {
    pub flavor: String,
    #[serde(default)]
    pub interface: u32,
}

pub struct GitHubClient<'a> {
    client: &'a reqwest::Client,
    token: &'a str,
}

impl<'a> GitHubClient<'a> {
    pub fn new(client: &'a reqwest::Client, token: &'a str) -> Self {
        Self { client, token }
    }

    fn has_token(&self) -> bool {
        !self.token.trim().is_empty()
    }

    fn apply_headers(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        let mut req = req
            .header("Accept", "application/vnd.github+json")
            .header(
                "User-Agent",
                format!("wowforge/{}", crate::self_update::CURRENT_VERSION),
            );
        if self.has_token() {
            req = req.header("Authorization", format!("Bearer {}", self.token.trim()));
        }
        req
    }

    /// Inspect GitHub rate-limit response headers and trip the circuit breaker if exhausted.
    fn inspect_rate_limit(&self, resp: &reqwest::Response) -> bool {
        let remaining = resp
            .headers()
            .get("x-ratelimit-remaining")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u32>().ok());
        let reset = resp
            .headers()
            .get("x-ratelimit-reset")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok());

        if remaining == Some(0) || resp.status().as_u16() == 429 {
            global_provider_health().record_rate_limit(ProviderKind::GitHub, reset);
            return true;
        }
        false
    }

    async fn fetch_releases(&self, repo: &str, per_page: u32) -> Result<Vec<GhRelease>> {
        if let Err(msg) = global_provider_health().check_allowed(ProviderKind::GitHub) {
            bail!("{msg}");
        }
        let url = format!("https://api.github.com/repos/{repo}/releases?per_page={per_page}");
        let resp = match self.apply_headers(self.client.get(&url)).send().await {
            Ok(r) => r,
            Err(e) => {
                global_provider_health().record_failure(ProviderKind::GitHub, e.to_string());
                return Err(e.into());
            }
        };

        if self.inspect_rate_limit(&resp) {
            bail!("GitHub API rate limit reached — add a free GitHub PAT in Settings for 5,000 req/hr");
        }
        if resp.status().as_u16() == 404 {
            return Ok(Vec::new());
        }
        if resp.status().is_server_error() {
            let status = resp.status();
            global_provider_health().record_failure(ProviderKind::GitHub, format!("HTTP {status}"));
            bail!("GitHub API error (HTTP {status})");
        }
        if !resp.status().is_success() {
            return Ok(Vec::new());
        }

        global_provider_health().record_success(ProviderKind::GitHub);
        let releases: Vec<GhRelease> = resp.json().await?;
        Ok(releases)
    }

    /// Fetch and parse a BigWigs packager `release.json` asset if present on `release`.
    async fn fetch_release_meta(&self, release: &GhRelease) -> Option<ReleaseMeta> {
        let asset = release
            .assets
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case("release.json"))?;

        // Use API asset URL when a PAT is configured (works for private repos too), else browser_download_url.
        let use_api_url = self.has_token() && !asset.url.is_empty();
        let url = if use_api_url {
            asset.url.as_str()
        } else {
            asset.browser_download_url.as_str()
        };

        let mut req = self.client.get(url).header(
            "User-Agent",
            format!("wowforge/{}", crate::self_update::CURRENT_VERSION),
        );
        if use_api_url {
            req = req
                .header("Authorization", format!("Bearer {}", self.token.trim()))
                .header("Accept", "application/octet-stream");
        }
        let resp = req.send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        resp.json::<ReleaseMeta>().await.ok()
    }

    fn download_url_for_asset(&self, asset: &GhAsset) -> String {
        if self.has_token() && !asset.url.is_empty() {
            asset.url.clone()
        } else {
            asset.browser_download_url.clone()
        }
    }

    /// Fetch author funding links from `.github/FUNDING.yml` on the repository (best-effort, silent on 404).
    pub async fn fetch_funding_links(&self, repo: &str) -> Vec<FundingLink> {
        if global_provider_health()
            .check_allowed(ProviderKind::GitHub)
            .is_err()
        {
            return Vec::new();
        }
        for branch in ["HEAD", "main", "master"] {
            let url =
                format!("https://raw.githubusercontent.com/{repo}/{branch}/.github/FUNDING.yml");
            let mut req = self.client.get(&url).header(
                "User-Agent",
                format!("wowforge/{}", crate::self_update::CURRENT_VERSION),
            );
            if self.has_token() {
                req = req.header("Authorization", format!("Bearer {}", self.token.trim()));
            }
            if let Ok(resp) = req.send().await {
                if resp.status().is_success() {
                    if let Ok(text) = resp.text().await {
                        let links = crate::toc::parse_funding_yml(&text);
                        if !links.is_empty() {
                            return links;
                        }
                    }
                    break;
                }
            }
        }
        Vec::new()
    }

    pub async fn fetch_latest_update(
        &self,
        repo: &str,
        flavor: Flavor,
        channel: ReleaseChannel,
        installed_version: &str,
        via_fallback: bool,
    ) -> Result<Option<AddonUpdate>> {
        let releases = self.fetch_releases(repo, 10).await?;
        let allow_pre = !matches!(channel, ReleaseChannel::Stable);

        for rel in releases
            .into_iter()
            .filter(|r| !r.draft && (allow_pre || !r.prerelease))
        {
            // 1. Prefer BigWigs packager `release.json` when available for exact flavor & interface matching
            let mut chosen: Option<(&GhAsset, Option<String>)> = None;
            if rel
                .assets
                .iter()
                .any(|a| a.name.eq_ignore_ascii_case("release.json"))
            {
                if let Some(meta) = self.fetch_release_meta(&rel).await {
                    if let Some((asset, iface)) =
                        pick_asset_from_release_meta(&rel.assets, &meta, flavor)
                    {
                        let target_ver = iface.and_then(interface_to_version_string);
                        chosen = Some((asset, target_ver));
                    } else {
                        // `release.json` explicitly lists supported flavors and none matched this flavor — skip release
                        continue;
                    }
                }
            }

            // 2. Fallback to filename-based heuristic if no `release.json`
            if chosen.is_none() {
                if let Some(asset) = pick_zip_asset(&rel.assets, flavor) {
                    chosen = Some((asset, None));
                }
            }

            let Some((asset, target_game_version)) = chosen else {
                continue;
            };

            let latest_ver = clean_version_tag(&rel.tag_name);
            let is_newer = is_version_different(&latest_ver, installed_version, &asset.name);

            return Ok(Some(AddonUpdate {
                provider: ProviderKind::GitHub,
                latest_version: latest_ver,
                latest_file_id: None,
                file_name: asset.name.clone(),
                download_url: Some(self.download_url_for_asset(asset)),
                manual_download_url: Some(rel.html_url),
                published_at: rel.published_at,
                changelog: rel.body.filter(|b| !b.trim().is_empty()),
                is_newer,
                via_fallback,
                fallback_note: if via_fallback {
                    Some(format!("Resolved via GitHub Releases ({repo})"))
                } else {
                    None
                },
                target_game_version,
            }));
        }

        Ok(None)
    }

    pub async fn list_versions(
        &self,
        repo: &str,
        flavor: Flavor,
        installed_version: &str,
    ) -> Result<Vec<AddonVersionEntry>> {
        let releases = self.fetch_releases(repo, 20).await?;
        let mut out = Vec::new();
        for rel in releases.into_iter().filter(|r| !r.draft) {
            let asset = if rel
                .assets
                .iter()
                .any(|a| a.name.eq_ignore_ascii_case("release.json"))
            {
                if let Some(meta) = self.fetch_release_meta(&rel).await {
                    pick_asset_from_release_meta(&rel.assets, &meta, flavor).map(|(a, _)| a)
                } else {
                    pick_zip_asset(&rel.assets, flavor)
                }
            } else {
                pick_zip_asset(&rel.assets, flavor)
            };

            let Some(asset) = asset else {
                continue;
            };
            let ver = clean_version_tag(&rel.tag_name);
            let is_installed = !is_version_different(&ver, installed_version, &asset.name);
            out.push(AddonVersionEntry {
                provider: ProviderKind::GitHub,
                version: ver,
                file_id: None,
                file_name: asset.name.clone(),
                channel: if rel.prerelease {
                    ReleaseChannel::Beta
                } else {
                    ReleaseChannel::Stable
                },
                published_at: rel.published_at,
                download_url: Some(self.download_url_for_asset(asset)),
                manual_download_url: Some(rel.html_url),
                changelog: rel.body.filter(|b| !b.trim().is_empty()),
                is_installed,
            });
        }
        Ok(out)
    }

    pub async fn inspect_repo(&self, repo: &str, flavor: Flavor) -> Result<SearchResult> {
        let update = self
            .fetch_latest_update(repo, flavor, ReleaseChannel::Stable, "", false)
            .await?;
        let Some(u) = update else {
            bail!("No downloadable .zip releases found on GitHub repo {repo} for {}", flavor.label());
        };
        let funding_links = self.fetch_funding_links(repo).await;
        let (owner, name) = repo.split_once('/').unwrap_or(("github", repo));
        Ok(SearchResult {
            provider: ProviderKind::GitHub,
            external_id: format!("gh:{repo}"),
            name: name.to_string(),
            author: owner.to_string(),
            summary: format!("GitHub repository https://github.com/{repo}"),
            download_count: 0,
            latest_version: u.latest_version,
            website_url: Some(format!("https://github.com/{repo}")),
            curseforge_id: None,
            curseforge_slug: None,
            github_repo: Some(repo.to_string()),
            wowi_id: None,
            tukui_slug: None,
            allow_distribution: true,
            direct_download_url: u.download_url,
            file_name: Some(u.file_name),
            file_id: None,
            required_dependency_cf_ids: Vec::new(),
            funding_links,
            categories: Vec::new(),
        })
    }
}

/// Match a GitHub release `.zip` asset using BigWigsMods/packager `release.json` metadata.
/// Prefers `nolib == false` entries matching `flavor.release_json_flavors()`.
/// Returns `(matching_asset, highest_interface_for_flavor)`.
pub fn pick_asset_from_release_meta<'a>(
    assets: &'a [GhAsset],
    meta: &ReleaseMeta,
    flavor: Flavor,
) -> Option<(&'a GhAsset, Option<u32>)> {
    let target_flavors = flavor.release_json_flavors();

    let find_matching = |allow_nolib: bool| -> Option<(&'a GhAsset, Option<u32>)> {
        for item in &meta.releases {
            if !allow_nolib && item.nolib {
                continue;
            }
            let matching_ifaces: Vec<u32> = item
                .metadata
                .iter()
                .filter(|m| {
                    let fl = m.flavor.trim().to_ascii_lowercase();
                    target_flavors.iter().any(|t| *t == fl)
                })
                .map(|m| m.interface)
                .filter(|&i| i > 0)
                .collect();

            let flavor_matched = item.metadata.iter().any(|m| {
                let fl = m.flavor.trim().to_ascii_lowercase();
                target_flavors.iter().any(|t| *t == fl)
            });

            if !flavor_matched {
                continue;
            }

            if let Some(asset) = assets
                .iter()
                .find(|a| a.name.eq_ignore_ascii_case(&item.filename))
            {
                let max_iface = matching_ifaces.into_iter().max();
                return Some((asset, max_iface));
            }
        }
        None
    };

    find_matching(false).or_else(|| find_matching(true))
}

fn pick_zip_asset(assets: &[GhAsset], flavor: Flavor) -> Option<&GhAsset> {
    let zips: Vec<&GhAsset> = assets
        .iter()
        .filter(|a| {
            let n = a.name.to_ascii_lowercase();
            n.ends_with(".zip")
                && !n.contains("nolib")
                && !n.contains("source")
                && !n.contains("windows")
                && !n.contains("macos")
                && !n.contains("darwin")
                && !n.contains("linux")
                && !n.contains("win64")
                && !n.contains("x86_64")
        })
        .collect();
    if zips.is_empty() {
        return None;
    }
    if zips.len() == 1 {
        return Some(zips[0]);
    }

    // Prefer asset matching the active flavor keywords
    let keywords = flavor.asset_keywords();
    if let Some(matched) = zips.iter().find(|a| {
        let n = a.name.to_ascii_lowercase();
        keywords.iter().any(|kw| n.contains(kw))
    }) {
        return Some(*matched);
    }

    // Otherwise prefer the universal zip (no classic/tbc/cata/wrath/vanilla/retail suffix)
    let flavor_words = [
        "classic", "vanilla", "era", "tbc", "bcc", "wrath", "wotlk", "cata", "mop", "mists",
        "retail", "mainline", "forever",
    ];
    if let Some(universal) = zips.iter().find(|a| {
        let n = a.name.to_ascii_lowercase();
        !flavor_words.iter().any(|w| n.contains(w))
    }) {
        return Some(*universal);
    }

    Some(zips[0])
}

pub fn clean_version_tag(tag: &str) -> String {
    let trimmed = tag.trim();
    // Handle tags like `PeaversCommons-1.1.78` -> `1.1.78`
    if let Some((_, tail)) = trimmed.rsplit_once('-') {
        if tail.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false) {
            return tail.to_string();
        }
    }
    trimmed.trim_start_matches(['v', 'V']).to_string()
}

pub fn is_version_different(latest: &str, installed: &str, asset_name: &str) -> bool {
    let norm = |s: &str| {
        s.trim()
            .trim_end_matches(".zip")
            .trim_start_matches(['v', 'V'])
            .to_ascii_lowercase()
    };
    let l = norm(latest);
    let i = norm(installed);
    if i.is_empty() || l.is_empty() {
        return true;
    }
    if l == i {
        return false;
    }
    // CurseForge displayName/fileName often contains the version inside e.g. `Dejunk-3.6.0.zip`
    let asset_l = norm(asset_name);
    if asset_l == i {
        return false;
    }
    if i.contains(&l) || l.contains(&i) {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_github_release_tags() {
        assert_eq!(clean_version_tag("v1.52.7"), "1.52.7");
        assert_eq!(clean_version_tag("PeaversCommons-1.1.78"), "1.1.78");
        assert_eq!(clean_version_tag("3.6.0"), "3.6.0");
    }

    #[test]
    fn compares_versions_cleanly() {
        assert!(!is_version_different("3.6.0", "Dejunk-3.6.0.zip", "Dejunk-3.6.0.zip"));
        assert!(is_version_different("1.1.78", "PeaversCommons-1.1.77.zip", "PeaversCommons-1.1.78.zip"));
    }

    #[test]
    fn selects_exact_asset_from_bigwigs_release_json() {
        let json = r#"{
            "releases": [
                {
                    "filename": "BigWigs-v350-nolib.zip",
                    "nolib": true,
                    "metadata": [{ "flavor": "mainline", "interface": 120105 }]
                },
                {
                    "filename": "BigWigs-v350.zip",
                    "nolib": false,
                    "metadata": [
                        { "flavor": "mainline", "interface": 120105 },
                        { "flavor": "forever", "interface": 16001 }
                    ]
                },
                {
                    "filename": "BigWigs-v350-classic.zip",
                    "nolib": false,
                    "metadata": [{ "flavor": "classic", "interface": 11507 }]
                }
            ]
        }"#;
        let meta: ReleaseMeta = serde_json::from_str(json).unwrap();
        let assets = vec![
            GhAsset {
                name: "BigWigs-v350-nolib.zip".into(),
                browser_download_url: "https://example.invalid/nolib.zip".into(),
                url: String::new(),
            },
            GhAsset {
                name: "BigWigs-v350.zip".into(),
                browser_download_url: "https://example.invalid/main.zip".into(),
                url: String::new(),
            },
            GhAsset {
                name: "BigWigs-v350-classic.zip".into(),
                browser_download_url: "https://example.invalid/classic.zip".into(),
                url: String::new(),
            },
        ];

        let (retail_asset, retail_iface) =
            pick_asset_from_release_meta(&assets, &meta, Flavor::Retail).unwrap();
        assert_eq!(retail_asset.name, "BigWigs-v350.zip");
        assert_eq!(retail_iface, Some(120105));

        let (era_asset, era_iface) =
            pick_asset_from_release_meta(&assets, &meta, Flavor::ClassicEra).unwrap();
        assert_eq!(era_asset.name, "BigWigs-v350-classic.zip");
        assert_eq!(era_iface, Some(11507));

        let (forever_asset, forever_iface) =
            pick_asset_from_release_meta(&assets, &meta, Flavor::Forever).unwrap();
        assert_eq!(forever_asset.name, "BigWigs-v350.zip");
        assert_eq!(forever_iface, Some(16001));

        // TBC not listed -> None
        assert!(pick_asset_from_release_meta(&assets, &meta, Flavor::ClassicTbc).is_none());
    }
}
