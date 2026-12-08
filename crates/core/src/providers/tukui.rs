use crate::model::{AddonUpdate, ProviderKind, SearchResult};
use crate::providers::github::is_version_different;
use crate::resilience::global_provider_health;
use anyhow::{bail, Result};
use serde::Deserialize;

const TUKUI_API: &str = "https://api.tukui.org/v1/addons";

#[derive(Debug, Clone, Deserialize)]
pub struct TukuiAddon {
    pub slug: String,
    pub name: String,
    pub author: Option<String>,
    pub version: Option<String>,
    pub url: Option<String>,
    pub web_url: Option<String>,
    pub small_desc: Option<String>,
}

pub struct TukuiClient<'a> {
    client: &'a reqwest::Client,
}

impl<'a> TukuiClient<'a> {
    pub fn new(client: &'a reqwest::Client) -> Self {
        Self { client }
    }

    pub async fn list_all(&self) -> Result<Vec<TukuiAddon>> {
        if let Err(msg) = global_provider_health().check_allowed(ProviderKind::TukUI) {
            bail!("{msg}");
        }
        let resp = match self
            .client
            .get(TUKUI_API)
            .header(
                "User-Agent",
                format!("wowforge/{}", crate::self_update::CURRENT_VERSION),
            )
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                global_provider_health().record_failure(ProviderKind::TukUI, e.to_string());
                return Err(e.into());
            }
        };
        if resp.status().is_server_error() {
            global_provider_health()
                .record_failure(ProviderKind::TukUI, format!("HTTP {}", resp.status()));
            bail!("TukUI API failed (HTTP {})", resp.status());
        }
        if !resp.status().is_success() {
            bail!("TukUI API failed (HTTP {})", resp.status());
        }
        global_provider_health().record_success(ProviderKind::TukUI);
        let items: Vec<TukuiAddon> = resp.json().await?;
        Ok(items)
    }

    pub async fn fetch_update(
        &self,
        slug: &str,
        installed_version: &str,
    ) -> Result<Option<AddonUpdate>> {
        let all = self.list_all().await?;
        let Some(found) = all.into_iter().find(|a| a.slug.eq_ignore_ascii_case(slug)) else {
            return Ok(None);
        };
        let latest = found.version.clone().unwrap_or_default();
        let file_name = format!("{}-{}.zip", found.slug, latest);
        let is_newer = is_version_different(&latest, installed_version, &file_name);
        Ok(Some(AddonUpdate {
            provider: ProviderKind::TukUI,
            latest_version: latest,
            latest_file_id: None,
            file_name,
            download_url: found.url,
            manual_download_url: found.web_url,
            published_at: None,
            changelog: None,
            is_newer,
            via_fallback: false,
            fallback_note: None,
            target_game_version: None,
        }))
    }

    pub async fn search(&self, query: &str) -> Result<Vec<SearchResult>> {
        let all = self.list_all().await?;
        let q = query.trim().to_ascii_lowercase();
        Ok(all
            .into_iter()
            .filter(|a| {
                q.is_empty()
                    || a.name.to_ascii_lowercase().contains(&q)
                    || a.slug.to_ascii_lowercase().contains(&q)
                    || a.small_desc
                        .as_deref()
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .contains(&q)
            })
            .map(|a| SearchResult {
                provider: ProviderKind::TukUI,
                external_id: format!("tukui:{}", a.slug),
                name: a.name,
                author: a.author.unwrap_or_else(|| "TukUI".into()),
                summary: a.small_desc.unwrap_or_else(|| "TukUI / ElvUI official addon".into()),
                download_count: 0,
                latest_version: a.version.unwrap_or_else(|| "—".into()),
                website_url: a.web_url,
                curseforge_id: None,
                curseforge_slug: None,
                github_repo: None,
                wowi_id: None,
                tukui_slug: Some(a.slug.clone()),
                allow_distribution: true,
                direct_download_url: a.url,
                file_name: Some(format!("{}.zip", a.slug)),
                file_id: None,
                required_dependency_cf_ids: Vec::new(),
                funding_links: Vec::new(),
                categories: Vec::new(),
            })
            .collect())
    }
}
