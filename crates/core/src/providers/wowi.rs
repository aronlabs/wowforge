use crate::model::{AddonUpdate, ProviderKind, SearchResult};
use crate::providers::github::is_version_different;
use crate::resilience::global_provider_health;
use anyhow::{bail, Result};
use chrono::{DateTime, TimeZone, Utc};
use serde::Deserialize;

const WOWI_FILELIST: &str = "https://api.mmoui.com/v4/game/WOW/filelist.json";
const WOWI_DETAILS: &str = "https://api.mmoui.com/v4/game/WOW/filedetails";

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WowiListItem {
    pub id: u32,
    pub title: String,
    pub author: Option<String>,
    pub version: Option<String>,
    pub last_update: Option<i64>,
    pub downloads: Option<u64>,
    pub file_info_uri: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WowiDetails {
    pub id: u32,
    pub title: String,
    pub author: Option<String>,
    pub version: Option<String>,
    pub last_update: Option<i64>,
    pub download_uri: Option<String>,
    pub file_name: Option<String>,
    pub description: Option<String>,
}

pub struct WowiClient<'a> {
    client: &'a reqwest::Client,
}

impl<'a> WowiClient<'a> {
    pub fn new(client: &'a reqwest::Client) -> Self {
        Self { client }
    }

    pub async fn get_details(&self, id: u32) -> Result<Option<WowiDetails>> {
        if let Err(msg) = global_provider_health().check_allowed(ProviderKind::WoWInterface) {
            bail!("{msg}");
        }
        let url = format!("{WOWI_DETAILS}/{id}.json");
        let resp = match self
            .client
            .get(&url)
            .header(
                "User-Agent",
                format!("wowforge/{}", crate::self_update::CURRENT_VERSION),
            )
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                global_provider_health()
                    .record_failure(ProviderKind::WoWInterface, e.to_string());
                return Err(e.into());
            }
        };
        if resp.status().is_server_error() {
            global_provider_health().record_failure(
                ProviderKind::WoWInterface,
                format!("HTTP {}", resp.status()),
            );
            return Ok(None);
        }
        if !resp.status().is_success() {
            return Ok(None);
        }
        global_provider_health().record_success(ProviderKind::WoWInterface);
        let list: Vec<WowiDetails> = resp.json().await?;
        Ok(list.into_iter().next())
    }

    pub async fn fetch_update(
        &self,
        id: u32,
        channel: crate::model::ReleaseChannel,
        installed_version: &str,
        via_fallback: bool,
    ) -> Result<Option<AddonUpdate>> {
        let Some(det) = self.get_details(id).await? else {
            return Ok(None);
        };
        let latest_ver = det.version.clone().unwrap_or_default();
        let ver_lc = latest_ver.to_ascii_lowercase();
        if matches!(channel, crate::model::ReleaseChannel::Stable)
            && (ver_lc.contains("alpha") || ver_lc.contains("beta") || ver_lc.contains("-rc"))
        {
            return Ok(None);
        }
        let file_name = det
            .file_name
            .clone()
            .unwrap_or_else(|| format!("wowi-{id}.zip"));
        let is_newer = is_version_different(&latest_ver, installed_version, &file_name);
        let published_at: Option<DateTime<Utc>> = det
            .last_update
            .and_then(|ms| Utc.timestamp_millis_opt(ms).single());

        Ok(Some(AddonUpdate {
            provider: ProviderKind::WoWInterface,
            latest_version: latest_ver,
            latest_file_id: Some(id),
            file_name,
            download_url: det.download_uri,
            manual_download_url: Some(format!("https://www.wowinterface.com/downloads/info{id}.html")),
            published_at,
            changelog: None,
            is_newer,
            via_fallback,
            fallback_note: if via_fallback {
                Some(format!("Resolved via WoWInterface (#{id})"))
            } else {
                None
            },
            target_game_version: None,
        }))
    }

    pub async fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchResult>> {
        if let Err(msg) = global_provider_health().check_allowed(ProviderKind::WoWInterface) {
            bail!("{msg}");
        }
        let resp = match self
            .client
            .get(WOWI_FILELIST)
            .header(
                "User-Agent",
                format!("wowforge/{}", crate::self_update::CURRENT_VERSION),
            )
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                global_provider_health()
                    .record_failure(ProviderKind::WoWInterface, e.to_string());
                return Err(e.into());
            }
        };
        if resp.status().is_server_error() {
            global_provider_health().record_failure(
                ProviderKind::WoWInterface,
                format!("HTTP {}", resp.status()),
            );
            bail!("WoWInterface catalog request failed (HTTP {})", resp.status());
        }
        if !resp.status().is_success() {
            bail!("WoWInterface catalog request failed (HTTP {})", resp.status());
        }
        global_provider_health().record_success(ProviderKind::WoWInterface);
        let items: Vec<WowiListItem> = resp.json().await?;
        let q = query.trim().to_ascii_lowercase();

        let mut filtered: Vec<WowiListItem> = items
            .into_iter()
            .filter(|item| {
                q.is_empty()
                    || item.title.to_ascii_lowercase().contains(&q)
                    || item
                        .author
                        .as_deref()
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .contains(&q)
            })
            .collect();

        filtered.sort_by(|a, b| b.downloads.unwrap_or(0).cmp(&a.downloads.unwrap_or(0)));
        filtered.truncate(limit);

        Ok(filtered
            .into_iter()
            .map(|i| SearchResult {
                provider: ProviderKind::WoWInterface,
                external_id: format!("wowi:{}", i.id),
                name: i.title,
                author: i.author.unwrap_or_default(),
                summary: "WoWInterface addon (open catalog, no API key required)".into(),
                download_count: i.downloads.unwrap_or(0),
                latest_version: i.version.unwrap_or_else(|| "—".into()),
                website_url: i.file_info_uri,
                curseforge_id: None,
                curseforge_slug: None,
                github_repo: None,
                wowi_id: Some(i.id),
                tukui_slug: None,
                allow_distribution: true,
                direct_download_url: None, // fetched from filedetails on install
                file_name: None,
                file_id: Some(i.id),
                required_dependency_cf_ids: Vec::new(),
                funding_links: Vec::new(),
                categories: Vec::new(),
            })
            .collect())
    }
}
