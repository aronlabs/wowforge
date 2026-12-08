use crate::model::{
    AddonUpdate, AddonVersionEntry, Flavor, ProviderKind, ReleaseChannel, SearchResult,
};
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
}

pub struct GitHubClient<'a> {
    client: &'a reqwest::Client,
    token: &'a str,
}

impl<'a> GitHubClient<'a> {
    pub fn new(client: &'a reqwest::Client, token: &'a str) -> Self {
        Self { client, token }
    }

    pub async fn fetch_latest_update(
        &self,
        repo: &str,
        flavor: Flavor,
        channel: ReleaseChannel,
        installed_version: &str,
        via_fallback: bool,
    ) -> Result<Option<AddonUpdate>> {
        let url = format!("https://api.github.com/repos/{repo}/releases?per_page=10");
        let mut req = self
            .client
            .get(&url)
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", "wowforge/0.1");
        if !self.token.trim().is_empty() {
            req = req.header("Authorization", format!("Bearer {}", self.token.trim()));
        }

        let resp = req.send().await?;
        if !resp.status().is_success() {
            return Ok(None);
        }
        let releases: Vec<GhRelease> = resp.json().await?;

        let allow_pre = !matches!(channel, ReleaseChannel::Stable);
        let rel = releases
            .into_iter()
            .filter(|r| !r.draft && (allow_pre || !r.prerelease))
            .find(|r| pick_zip_asset(&r.assets, flavor).is_some());

        let Some(rel) = rel else {
            return Ok(None);
        };

        let Some(asset) = pick_zip_asset(&rel.assets, flavor) else {
            return Ok(None);
        };

        let latest_ver = clean_version_tag(&rel.tag_name);
        let is_newer = is_version_different(&latest_ver, installed_version, &asset.name);

        Ok(Some(AddonUpdate {
            provider: ProviderKind::GitHub,
            latest_version: latest_ver,
            latest_file_id: None,
            file_name: asset.name.clone(),
            download_url: Some(asset.browser_download_url.clone()),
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
        }))
    }

    pub async fn list_versions(
        &self,
        repo: &str,
        flavor: Flavor,
        installed_version: &str,
    ) -> Result<Vec<AddonVersionEntry>> {
        let url = format!("https://api.github.com/repos/{repo}/releases?per_page=20");
        let mut req = self
            .client
            .get(&url)
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", format!("wowforge/{}", crate::self_update::CURRENT_VERSION));
        if !self.token.trim().is_empty() {
            req = req.header("Authorization", format!("Bearer {}", self.token.trim()));
        }

        let resp = req.send().await?;
        if !resp.status().is_success() {
            return Ok(Vec::new());
        }
        let releases: Vec<GhRelease> = resp.json().await?;
        let mut out = Vec::new();
        for rel in releases.into_iter().filter(|r| !r.draft) {
            let Some(asset) = pick_zip_asset(&rel.assets, flavor) else {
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
                download_url: Some(asset.browser_download_url.clone()),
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
            bail!("No downloadable .zip releases found on GitHub repo {repo}");
        };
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
        })
    }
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
}
