pub mod cf_import;
pub mod config;
pub mod fingerprint;
pub mod installer;
pub mod model;
pub mod providers;
pub mod self_update;
pub mod toc;

use anyhow::{bail, Context, Result};
use chrono::Utc;
use config::Config;
use model::{
    AddonUpdate, AddonVersionEntry, DetectedFlavor, Flavor, InstalledAddon, LocalZipCandidate,
    PersistedState, ProviderKind, SearchResult,
};
use providers::curseforge::{build_cf_update, pick_best_cf_file, CurseForgeClient};
use providers::github::GitHubClient;
use providers::tukui::TukuiClient;
use providers::wowi::WowiClient;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

pub struct WoWForgeEngine {
    pub config: Config,
    pub state: PersistedState,
    pub http: reqwest::Client,
}

impl WoWForgeEngine {
    pub fn load() -> Result<Self> {
        let mut config = Config::load()?;
        let mut state = Config::load_state();

        // First-run: auto-import CurseForge App tracking (read-only) if present & state is empty.
        if !config.imported_curseforge_once && state.flavors.is_empty() {
            let imported = cf_import::import_from_curseforge();
            if !imported.is_empty() {
                state.flavors = imported;
                config.imported_curseforge_once = true;
                let _ = config.save();
                let _ = Config::save_state(&state);
            }
        }

        let http = reqwest::Client::builder()
            .user_agent("wowforge/0.1 (+https://github.com/aronlabs/wowforge)")
            .timeout(std::time::Duration::from_secs(25))
            .build()?;

        Ok(Self {
            config,
            state,
            http,
        })
    }

    pub fn save_all(&self) -> Result<()> {
        self.config.save()?;
        Config::save_state(&self.state)?;
        Ok(())
    }

    pub fn detected_flavors(&self) -> Vec<DetectedFlavor> {
        self.config.detect_flavors()
    }

    /// Re-import CurseForge's `AddonGameInstance.json` (read-only) and merge into tracked state
    /// without wiping custom GitHub bindings or ignore flags.
    pub fn import_curseforge_instances(&mut self) -> Result<usize> {
        let imported = cf_import::import_from_curseforge();
        let mut added_or_merged = 0;
        for (flavor, cf_addons) in imported {
            let entry = self.state.flavors.entry(flavor).or_default();
            for cf in cf_addons {
                if let Some(existing) = entry.iter_mut().find(|a| {
                    a.curseforge_id == cf.curseforge_id
                        || a.primary_folder.eq_ignore_ascii_case(&cf.primary_folder)
                }) {
                    existing.curseforge_id = cf.curseforge_id.or(existing.curseforge_id);
                    existing.curseforge_file_id =
                        existing.curseforge_file_id.or(cf.curseforge_file_id);
                    existing.curseforge_slug = cf.curseforge_slug.or(existing.curseforge_slug.clone());
                    existing.allow_cf_distribution = cf.allow_cf_distribution;
                    if existing.github_repo.is_none() {
                        existing.github_repo = cf.github_repo;
                    }
                    if existing.website_url.is_none() {
                        existing.website_url = cf.website_url;
                    }
                    if existing.source_url.is_none() {
                        existing.source_url = cf.source_url;
                    }
                    if existing.folders.len() < cf.folders.len() {
                        existing.folders = cf.folders;
                    }
                } else {
                    entry.push(cf);
                }
                added_or_merged += 1;
            }
            entry.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
        }
        self.config.imported_curseforge_once = true;
        self.save_all()?;
        Ok(added_or_merged)
    }

    /// Scan local `Interface/AddOns` folders for a flavor, enrich tracked addons with `.toc`
    /// metadata (versions, notes, X-Curse/X-Wago/X-WoWI IDs), prune deleted addons, and group
    /// untracked folders cleanly.
    pub fn scan_flavor(&mut self, flavor: Flavor) -> Result<Vec<InstalledAddon>> {
        let Some(addons_dir) = self.config.addons_dir_for(flavor) else {
            return Ok(self.state.flavors.get(&flavor).cloned().unwrap_or_default());
        };
        let disk_folders = toc::scan_addons_dir(&addons_dir);
        let existing = self.state.flavors.entry(flavor).or_default();

        // Update tracked addons with live disk `.toc` info and remove any whose folders were deleted.
        let mut claimed_folders: HashSet<String> = HashSet::new();
        existing.retain_mut(|addon| {
            let present: Vec<String> = addon
                .folders
                .iter()
                .filter(|f| disk_folders.contains_key(*f))
                .cloned()
                .collect();
            if present.is_empty() && !disk_folders.contains_key(&addon.primary_folder) {
                return false;
            }
            if !present.is_empty() {
                addon.folders = present;
            } else {
                addon.folders = vec![addon.primary_folder.clone()];
            }
            for f in &addon.folders {
                claimed_folders.insert(f.to_ascii_lowercase());
                if let Some(meta) = disk_folders.get(f) {
                    if addon.curseforge_id.is_none() {
                        addon.curseforge_id = meta.curseforge_id;
                    }
                    if addon.wago_id.is_none() {
                        addon.wago_id = meta.wago_id.clone();
                    }
                    if addon.wowi_id.is_none() {
                        addon.wowi_id = meta.wowi_id;
                    }
                    if addon.notes.is_empty() && !meta.notes.is_empty() {
                        addon.notes = meta.notes.clone();
                    }
                    if addon.author.is_empty() && !meta.author.is_empty() {
                        addon.author = meta.author.clone();
                    }
                }
            }
            // Refresh version from primary folder's .toc if missing
            if let Some(primary_meta) = disk_folders
                .get(&addon.primary_folder)
                .or_else(|| addon.folders.first().and_then(|f| disk_folders.get(f)))
            {
                if addon.version.is_empty() && !primary_meta.version.is_empty() {
                    addon.version = primary_meta.version.clone();
                }
                if addon.github_repo.is_none() {
                    if let Some(cf_id) = addon.curseforge_id {
                        addon.github_repo =
                            providers::known_github_fallback(cf_id).map(|s| s.to_string());
                    }
                }
            }
            true
        });

        // Group unclaimed folders by shared X-Curse-Project-ID or parent prefix/dependency.
        let mut unclaimed: Vec<&toc::TocMeta> = disk_folders
            .values()
            .filter(|m| !claimed_folders.contains(&m.folder_name.to_ascii_lowercase()))
            .collect();
        unclaimed.sort_by(|a, b| a.folder_name.cmp(&b.folder_name));

        // Attach obvious sub-modules (`Foo_Options`, `Foo_Core`, or RequiredDeps -> `Foo`) to existing tracked addons
        let mut still_unclaimed: Vec<&toc::TocMeta> = Vec::new();
        for meta in unclaimed {
            let mut attached = false;
            for addon in existing.iter_mut() {
                let same_cf = meta.curseforge_id.is_some() && meta.curseforge_id == addon.curseforge_id;
                let dep_match = meta
                    .dependencies
                    .iter()
                    .any(|d| addon.folders.iter().any(|f| f.eq_ignore_ascii_case(d)));
                let prefix_match = meta
                    .folder_name
                    .starts_with(&format!("{}_", addon.primary_folder));
                if same_cf || dep_match || prefix_match {
                    if !addon.folders.contains(&meta.folder_name) {
                        addon.folders.push(meta.folder_name.clone());
                    }
                    claimed_folders.insert(meta.folder_name.to_ascii_lowercase());
                    attached = true;
                    break;
                }
            }
            if !attached {
                still_unclaimed.push(meta);
            }
        }

        // Create Local / TOC-linked entries for remaining standalone folders
        let mut grouped_by_cf: BTreeMap<u32, Vec<&toc::TocMeta>> = BTreeMap::new();
        let mut standalone: Vec<&toc::TocMeta> = Vec::new();
        for meta in still_unclaimed {
            if let Some(cf_id) = meta.curseforge_id {
                grouped_by_cf.entry(cf_id).or_default().push(meta);
            } else {
                standalone.push(meta);
            }
        }

        for (cf_id, metas) in grouped_by_cf {
            let primary = metas[0];
            let folders: Vec<String> = metas.iter().map(|m| m.folder_name.clone()).collect();
            existing.push(InstalledAddon {
                id: format!("cf:{cf_id}"),
                name: primary.title.clone(),
                author: primary.author.clone(),
                notes: primary.notes.clone(),
                version: primary.version.clone(),
                primary_folder: primary.folder_name.clone(),
                folders,
                provider: ProviderKind::CurseForge,
                curseforge_id: Some(cf_id),
                curseforge_file_id: None,
                curseforge_slug: None,
                github_repo: providers::known_github_fallback(cf_id).map(|s| s.to_string()),
                wowi_id: primary.wowi_id,
                wago_id: primary.wago_id.clone(),
                tukui_slug: None,
                website_url: None,
                source_url: None,
                channel: Default::default(),
                ignored: false,
                auto_update_disabled: false,
                allow_cf_distribution: None,
                installed_at: None,
                file_name_on_disk: None,
                latest_update: None,
            });
        }

        // Group standalone folders with `Foo_Sub` under `Foo` if `Foo` is also standalone
        let standalone_names: HashSet<String> =
            standalone.iter().map(|m| m.folder_name.clone()).collect();
        let mut sub_map: HashMap<String, Vec<String>> = HashMap::new();
        let mut roots: Vec<&toc::TocMeta> = Vec::new();

        for meta in &standalone {
            if let Some((prefix, _)) = meta.folder_name.split_once('_') {
                if standalone_names.contains(prefix) {
                    sub_map
                        .entry(prefix.to_string())
                        .or_default()
                        .push(meta.folder_name.clone());
                    continue;
                }
            }
            roots.push(*meta);
        }

        for meta in roots {
            let mut folders = vec![meta.folder_name.clone()];
            if let Some(subs) = sub_map.remove(&meta.folder_name) {
                folders.extend(subs);
            }
            let provider = if meta.wowi_id.is_some() {
                ProviderKind::WoWInterface
            } else {
                ProviderKind::Local
            };
            let id = if let Some(wid) = meta.wowi_id {
                format!("wowi:{wid}")
            } else {
                format!("local:{}", meta.folder_name)
            };
            existing.push(InstalledAddon {
                id,
                name: meta.title.clone(),
                author: meta.author.clone(),
                notes: meta.notes.clone(),
                version: meta.version.clone(),
                primary_folder: meta.folder_name.clone(),
                folders,
                provider,
                curseforge_id: None,
                curseforge_file_id: None,
                curseforge_slug: None,
                github_repo: None,
                wowi_id: meta.wowi_id,
                wago_id: meta.wago_id.clone(),
                tukui_slug: None,
                website_url: None,
                source_url: None,
                channel: Default::default(),
                ignored: false,
                auto_update_disabled: false,
                allow_cf_distribution: None,
                installed_at: None,
                file_name_on_disk: None,
                latest_update: None,
            });
        }

        existing.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
        let snapshot = existing.clone();
        let _ = Config::save_state(&self.state);
        Ok(snapshot)
    }

    /// Check for updates across all addons in `flavor` using CurseForge + automatic fallback
    /// to GitHub Releases / WoWInterface / TukUI.
    pub async fn check_updates(&mut self, flavor: Flavor) -> Result<usize> {
        // Ensure disk state is fresh first
        self.scan_flavor(flavor)?;

        let cf_key = self.config.curseforge_api_key.clone();
        let gh_token = self.config.github_token.clone();
        let use_fallback = self.config.enable_fallback_sources;
        let cf = CurseForgeClient::new(&self.http, &cf_key);
        let gh = GitHubClient::new(&self.http, &gh_token);
        let wowi = WowiClient::new(&self.http);
        let tukui = TukuiClient::new(&self.http);

        let addons = self.state.flavors.entry(flavor).or_default();

        // 1. Batch fetch all CurseForge mods in one API call if CF key is configured
        let cf_ids: Vec<u32> = addons.iter().filter_map(|a| a.curseforge_id).collect();
        let cf_mods = if cf.is_configured() && !cf_ids.is_empty() {
            match cf.get_mods(&cf_ids).await {
                Ok(m) => m,
                Err(e) => {
                    tracing::warn!("CurseForge batch fetch failed: {e}");
                    HashMap::new()
                }
            }
        } else {
            HashMap::new()
        };

        // 2. For each addon, resolve primary + fallback updates
        let mut updates_found = 0usize;

        for addon in addons.iter_mut() {
            if addon.ignored {
                continue;
            }

            let mut resolved: Option<AddonUpdate> = None;

            // A) CurseForge lookup
            if let Some(cf_id) = addon.curseforge_id {
                if let Some(cf_mod) = cf_mods.get(&cf_id) {
                    addon.allow_cf_distribution = cf_mod.allow_mod_distribution;
                    addon.curseforge_slug = Some(cf_mod.slug.clone());
                    if let Some(links) = &cf_mod.links {
                        if addon.website_url.is_none() {
                            addon.website_url = links.website_url.clone();
                        }
                        if addon.github_repo.is_none() {
                            addon.github_repo = links
                                .source_url
                                .as_deref()
                                .and_then(providers::extract_github_repo)
                                .or_else(|| {
                                    links
                                        .issues_url
                                        .as_deref()
                                        .and_then(providers::extract_github_repo)
                                });
                        }
                    }

                    // Try `latestFiles` first; if flavor isn't in `latestFiles`, query `/v1/mods/{id}/files`
                    let mut best = pick_best_cf_file(
                        cf_mod.latest_files.as_deref().unwrap_or(&[]),
                        flavor,
                        addon.channel,
                    );
                    if best.is_none() && cf.is_configured() {
                        if let Ok(files) = cf.get_mod_files(cf_id, flavor).await {
                            best = pick_best_cf_file(&files, flavor, addon.channel);
                        }
                    }

                    if let Some(file) = best {
                        resolved = Some(build_cf_update(
                            cf_mod,
                            &file,
                            addon.curseforge_file_id,
                            &addon.version,
                        ));
                    }
                }
            }

            // B) Only call GitHub / WoWInterface fallback when:
            //    1. CurseForge wasn't matched at all (no key or non-CF addon), OR
            //    2. CurseForge matched the addon and reported a newer update whose author
            //       opted out of 3rd-party API downloads (`download_url == None`).
            //    If CurseForge matched the addon (`cf_found`) and it simply has no file for
            //    this WoW flavor, do NOT fall back to unrelated GitHub monorepo releases.
            let cf_found = addon
                .curseforge_id
                .map(|id| cf_mods.contains_key(&id))
                .unwrap_or(false);
            let needs_direct = match &resolved {
                None => !cf_found,
                Some(u) => u.is_newer && u.download_url.is_none(),
            };

            if needs_direct {
                let via_fallback = addon.provider == ProviderKind::CurseForge;
                let allow_try = !via_fallback || use_fallback;

                if allow_try {
                    if let Some(repo) = addon.github_repo.clone() {
                        if let Ok(Some(gh_upd)) = gh
                            .fetch_latest_update(
                                &repo,
                                flavor,
                                addon.channel,
                                &addon.version,
                                via_fallback,
                            )
                            .await
                        {
                            // Preserve CurseForge manual URL if needed, but prefer GitHub direct download
                            resolved = Some(gh_upd);
                        }
                    }
                }

                if allow_try && resolved.as_ref().and_then(|u| u.download_url.as_ref()).is_none() {
                    if let Some(wid) = addon.wowi_id {
                        if let Ok(Some(w_upd)) = wowi
                            .fetch_update(wid, addon.channel, &addon.version, via_fallback)
                            .await
                        {
                            resolved = Some(w_upd);
                        }
                    }
                }

                if let Some(slug) = addon.tukui_slug.clone() {
                    if let Ok(Some(t_upd)) = tukui.fetch_update(&slug, &addon.version).await {
                        resolved = Some(t_upd);
                    }
                }
            }

            if let Some(ref u) = resolved {
                if u.is_newer {
                    updates_found += 1;
                }
            }
            addon.latest_update = resolved;
        }

        self.state.last_check = Some(Utc::now());
        let _ = Config::save_state(&self.state);
        Ok(updates_found)
    }

    /// Install all eligible direct updates in `flavor`, skipping ignored addons and
    /// any addon with `auto_update_disabled = true`. Returns updated addon names.
    pub async fn auto_update_eligible(&mut self, flavor: Flavor) -> Result<Vec<String>> {
        let targets: Vec<(String, String)> = self
            .state
            .flavors
            .get(&flavor)
            .map(|list| {
                list.iter()
                    .filter(|a| a.is_auto_update_eligible())
                    .map(|a| (a.id.clone(), a.name.clone()))
                    .collect()
            })
            .unwrap_or_default();

        let mut updated = Vec::new();
        for (id, name) in targets {
            match self.update_addon(flavor, &id).await {
                Ok(_) => updated.push(name),
                Err(e) => tracing::warn!("Auto-update failed for {name}: {e}"),
            }
        }
        Ok(updated)
    }

    /// Download and atomically install an update for `addon_id` in `flavor`.
    pub async fn update_addon(&mut self, flavor: Flavor, addon_id: &str) -> Result<String> {
        let addons_dir = self
            .config
            .addons_dir_for(flavor)
            .with_context(|| format!("No WoW {} directory configured", flavor.label()))?;

        let (download_url, file_name, old_folders, latest_version, latest_file_id, name) = {
            let list = self.state.flavors.get(&flavor).context("Flavor not found")?;
            let addon = list
                .iter()
                .find(|a| a.id == addon_id)
                .context("Addon not found")?;
            let upd = addon
                .latest_update
                .as_ref()
                .context("No update metadata available — run Check Updates first")?;
            let url = upd.download_url.clone().context(
                "This addon opted out of 3rd-party API downloads. Use Open Download Page + Downloads tab.",
            )?;
            (
                url,
                upd.file_name.clone(),
                addon.folders.clone(),
                upd.latest_version.clone(),
                upd.latest_file_id,
                addon.name.clone(),
            )
        };

        let tmp_zip = installer::download_to_temp(&self.http, &download_url, &file_name).await?;
        let install_res = installer::install_zip_to_addons_dir(&tmp_zip, &addons_dir, &old_folders);
        let _ = std::fs::remove_file(&tmp_zip);
        let new_folders = install_res?;

        if let Some(list) = self.state.flavors.get_mut(&flavor) {
            if let Some(addon) = list.iter_mut().find(|a| a.id == addon_id) {
                addon.folders = new_folders;
                addon.version = latest_version.clone();
                if let Some(fid) = latest_file_id {
                    addon.curseforge_file_id = Some(fid);
                }
                addon.file_name_on_disk = Some(file_name);
                addon.installed_at = Some(Utc::now());
                if let Some(ref mut u) = addon.latest_update {
                    u.is_newer = false;
                }
            }
        }
        let _ = Config::save_state(&self.state);
        Ok(format!("Updated {name} to {latest_version}"))
    }

    /// Install a brand-new addon from a `SearchResult` into `flavor`.
    pub async fn install_search_result(
        &mut self,
        flavor: Flavor,
        item: &SearchResult,
    ) -> Result<String> {
        let addons_dir = self
            .config
            .addons_dir_for(flavor)
            .with_context(|| format!("No WoW {} directory configured", flavor.label()))?;

        let mut download_url = item.direct_download_url.clone();
        let mut file_name = item
            .file_name
            .clone()
            .unwrap_or_else(|| format!("{}.zip", item.name));
        let mut version = item.latest_version.clone();
        let mut provider = item.provider;

        // If CurseForge opt-out, try GitHub fallback automatically
        if download_url.is_none() {
            if let Some(ref repo) = item.github_repo {
                let gh = GitHubClient::new(&self.http, &self.config.github_token);
                if let Ok(Some(u)) = gh
                    .fetch_latest_update(repo, flavor, Default::default(), "", true)
                    .await
                {
                    download_url = u.download_url;
                    file_name = u.file_name;
                    version = u.latest_version;
                    provider = ProviderKind::GitHub;
                }
            }
        }

        // If WoWInterface, resolve actual download URI via filedetails
        if download_url.is_none() {
            if let Some(wid) = item.wowi_id {
                let wowi = WowiClient::new(&self.http);
                if let Ok(Some(u)) = wowi.fetch_update(wid, Default::default(), "", false).await {
                    download_url = u.download_url;
                    file_name = u.file_name;
                    version = u.latest_version;
                }
            }
        }

        let Some(url) = download_url else {
            bail!(
                "{} opted out of direct 3rd-party downloads. Open its website to download the .zip manually.",
                item.name
            );
        };

        let tmp_zip = installer::download_to_temp(&self.http, &url, &file_name).await?;
        let install_res = installer::install_zip_to_addons_dir(&tmp_zip, &addons_dir, &[]);
        let _ = std::fs::remove_file(&tmp_zip);
        let folders = install_res?;

        let primary_folder = folders
            .first()
            .cloned()
            .unwrap_or_else(|| item.name.clone());

        let new_addon = InstalledAddon {
            id: item.external_id.clone(),
            name: item.name.clone(),
            author: item.author.clone(),
            notes: item.summary.clone(),
            version: version.clone(),
            primary_folder,
            folders,
            provider,
            curseforge_id: item.curseforge_id,
            curseforge_file_id: item.file_id,
            curseforge_slug: item.curseforge_slug.clone(),
            github_repo: item.github_repo.clone(),
            wowi_id: item.wowi_id,
            wago_id: None,
            tukui_slug: item.tukui_slug.clone(),
            website_url: item.website_url.clone(),
            source_url: None,
            channel: Default::default(),
            ignored: false,
            auto_update_disabled: false,
            allow_cf_distribution: Some(item.allow_distribution),
            installed_at: Some(Utc::now()),
            file_name_on_disk: Some(file_name),
            latest_update: None,
        };

        let list = self.state.flavors.entry(flavor).or_default();
        list.retain(|a| a.id != new_addon.id);
        list.push(new_addon);
        list.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
        let _ = Config::save_state(&self.state);

        Ok(format!("Installed {} ({version})", item.name))
    }

    /// Install or update an addon from a local `.zip` file (e.g. from `~/Downloads`).
    pub fn install_local_zip(
        &mut self,
        flavor: Flavor,
        zip_path: &Path,
        target_addon_id: Option<&str>,
    ) -> Result<String> {
        let addons_dir = self
            .config
            .addons_dir_for(flavor)
            .with_context(|| format!("No WoW {} directory configured", flavor.label()))?;

        let old_folders: Vec<String> = target_addon_id
            .and_then(|id| {
                self.state
                    .flavors
                    .get(&flavor)?
                    .iter()
                    .find(|a| a.id == id)
                    .map(|a| a.folders.clone())
            })
            .unwrap_or_default();

        let new_folders = installer::install_zip_to_addons_dir(zip_path, &addons_dir, &old_folders)?;
        let fname = zip_path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();

        if let Some(id) = target_addon_id {
            if let Some(list) = self.state.flavors.get_mut(&flavor) {
                if let Some(addon) = list.iter_mut().find(|a| a.id == id) {
                    addon.folders = new_folders.clone();
                    addon.file_name_on_disk = Some(fname.clone());
                    addon.installed_at = Some(Utc::now());
                    if let Some(ref mut upd) = addon.latest_update {
                        addon.version = upd.latest_version.clone();
                        if let Some(fid) = upd.latest_file_id {
                            addon.curseforge_file_id = Some(fid);
                        }
                        upd.is_newer = false;
                    }
                    let name = addon.name.clone();
                    let _ = Config::save_state(&self.state);
                    return Ok(format!("Updated {name} from {fname}"));
                }
            }
        }

        // Re-scan so newly added folder(s) appear immediately with .toc info
        self.scan_flavor(flavor)?;
        Ok(format!(
            "Installed {} folder(s) from {fname}",
            new_folders.len()
        ))
    }

    /// Remove an installed addon's folders and untrack it.
    pub fn remove_addon(&mut self, flavor: Flavor, addon_id: &str) -> Result<String> {
        let addons_dir = self
            .config
            .addons_dir_for(flavor)
            .with_context(|| format!("No WoW {} directory configured", flavor.label()))?;

        let list = self.state.flavors.entry(flavor).or_default();
        let idx = list
            .iter()
            .position(|a| a.id == addon_id)
            .context("Addon not found")?;
        let addon = list.remove(idx);
        let removed = installer::remove_addon_folders(&addons_dir, &addon.folders)?;
        let _ = Config::save_state(&self.state);
        Ok(format!(
            "Removed {} ({removed} folder(s) deleted; SavedVariables untouched)",
            addon.name
        ))
    }

    /// Search across CurseForge (if key set), WoWInterface, and TukUI, or inspect a direct `owner/repo` GitHub slug.
    pub async fn search(
        &self,
        query: &str,
        flavor: Flavor,
        source: Option<ProviderKind>,
    ) -> Result<Vec<SearchResult>> {
        let q = query.trim();

        // Direct CurseForge mod ID lookup (`cf:2382` or pure numeric `2382`) — works even when `/v1/mods/search` is restricted
        if let Some(cf_id) = q
            .strip_prefix("cf:")
            .unwrap_or(q)
            .parse::<u32>()
            .ok()
        {
            let cf = CurseForgeClient::new(&self.http, &self.config.curseforge_api_key);
            if cf.is_configured() {
                if let Ok(mods) = cf.get_mods(&[cf_id]).await {
                    if let Some(m) = mods.get(&cf_id) {
                        let files = cf.get_mod_files(cf_id, flavor).await.unwrap_or_default();
                        let best = pick_best_cf_file(&files, flavor, Default::default());
                        let allow_dist = m.allow_mod_distribution.unwrap_or(true);
                        let github_repo = m
                            .links
                            .as_ref()
                            .and_then(|l| {
                                l.source_url
                                    .as_deref()
                                    .and_then(providers::extract_github_repo)
                                    .or_else(|| {
                                        l.issues_url
                                            .as_deref()
                                            .and_then(providers::extract_github_repo)
                                    })
                            })
                            .or_else(|| {
                                providers::known_github_fallback(cf_id).map(|s| s.to_string())
                            });
                        return Ok(vec![SearchResult {
                            provider: ProviderKind::CurseForge,
                            external_id: format!("cf:{cf_id}"),
                            name: m.name.clone(),
                            author: m
                                .authors
                                .as_ref()
                                .and_then(|a| a.first())
                                .map(|a| a.name.clone())
                                .unwrap_or_default(),
                            summary: m.summary.clone().unwrap_or_default(),
                            download_count: m.download_count.unwrap_or(0),
                            latest_version: best
                                .as_ref()
                                .map(|f| {
                                    f.display_name
                                        .clone()
                                        .unwrap_or_else(|| f.file_name.clone())
                                })
                                .unwrap_or_else(|| "—".into()),
                            website_url: m.links.as_ref().and_then(|l| l.website_url.clone()),
                            curseforge_id: Some(cf_id),
                            curseforge_slug: Some(m.slug.clone()),
                            github_repo,
                            wowi_id: None,
                            tukui_slug: None,
                            allow_distribution: allow_dist,
                            direct_download_url: if allow_dist {
                                best.as_ref().and_then(|f| f.download_url.clone())
                            } else {
                                None
                            },
                            file_name: best.as_ref().map(|f| f.file_name.clone()),
                            file_id: best.as_ref().map(|f| f.id),
                        }]);
                    }
                }
            }
        }

        // Direct GitHub `owner/repo` or `https://github.com/owner/repo` lookup
        if let Some(repo) = parse_direct_github_input(q) {
            let gh = GitHubClient::new(&self.http, &self.config.github_token);
            return Ok(vec![gh.inspect_repo(&repo, flavor).await?]);
        }

        let mut results = Vec::new();
        let cf = CurseForgeClient::new(&self.http, &self.config.curseforge_api_key);
        let wowi = WowiClient::new(&self.http);
        let tukui = TukuiClient::new(&self.http);

        if matches!(source, None | Some(ProviderKind::CurseForge)) && cf.is_configured() {
            if let Ok(cf_res) = cf.search(q, flavor, 30).await {
                results.extend(cf_res);
            }
        }
        if matches!(source, None | Some(ProviderKind::WoWInterface)) {
            if let Ok(w_res) = wowi.search(q, 20).await {
                results.extend(w_res);
            }
        }
        if matches!(source, None | Some(ProviderKind::TukUI)) {
            if let Ok(t_res) = tukui.search(q).await {
                results.extend(t_res);
            }
        }

        Ok(results)
    }

    pub fn scan_downloads(&self, flavor: Flavor) -> Vec<LocalZipCandidate> {
        let dir = self.config.effective_downloads_dir();
        installer::scan_downloads_for_addon_zips(&dir, &self.state.flavors, flavor)
    }

    /// Fetch available historical/alternate versions for `addon` in `flavor`
    /// (CurseForge files and/or GitHub Releases) so the user can revert or pick a beta/older build.
    pub async fn list_addon_versions(
        &self,
        flavor: Flavor,
        addon: &InstalledAddon,
    ) -> Result<Vec<AddonVersionEntry>> {
        let cf = CurseForgeClient::new(&self.http, &self.config.curseforge_api_key);
        let gh = GitHubClient::new(&self.http, &self.config.github_token);

        let mut versions = Vec::new();
        let allow_dist = addon.allow_cf_distribution.unwrap_or(true);

        if let Some(cf_id) = addon.curseforge_id {
            if cf.is_configured() {
                if let Ok(cf_vers) = cf
                    .list_versions(
                        cf_id,
                        addon.curseforge_slug.as_deref(),
                        flavor,
                        allow_dist,
                        addon.curseforge_file_id,
                        &addon.version,
                    )
                    .await
                {
                    versions.extend(cf_vers);
                }
            }
        }

        // If no direct downloadable CF versions (e.g. opt-out, no CF key, or GitHub addon),
        // also pull GitHub Releases when a repo is linked.
        let has_direct_cf = versions.iter().any(|v| v.download_url.is_some());
        if !has_direct_cf {
            if let Some(ref repo) = addon.github_repo {
                if let Ok(gh_vers) = gh.list_versions(repo, flavor, &addon.version).await {
                    if !gh_vers.is_empty() {
                        // Prefer direct GitHub versions when CurseForge opted out
                        versions = gh_vers;
                    }
                }
            }
        }

        Ok(versions)
    }

    /// Download and install a specific chosen version (e.g. rollback to an older release).
    /// Optionally switches the addon to `Manual Only` (`auto_update_disabled = true`) so
    /// automatic updates do not immediately overwrite the pinned version.
    pub async fn install_addon_version(
        &mut self,
        flavor: Flavor,
        addon_id: &str,
        entry: &AddonVersionEntry,
        pin_manual_only: bool,
    ) -> Result<String> {
        let addons_dir = self
            .config
            .addons_dir_for(flavor)
            .with_context(|| format!("No WoW {} directory configured", flavor.label()))?;

        let download_url = entry.download_url.as_deref().context(
            "This release has no direct download URL (CurseForge opt-out). Use Download in Browser instead.",
        )?;

        let (old_folders, name) = {
            let list = self.state.flavors.get(&flavor).context("Flavor not found")?;
            let addon = list
                .iter()
                .find(|a| a.id == addon_id)
                .context("Addon not found")?;
            (addon.folders.clone(), addon.name.clone())
        };

        let tmp_zip = installer::download_to_temp(&self.http, download_url, &entry.file_name).await?;
        let install_res = installer::install_zip_to_addons_dir(&tmp_zip, &addons_dir, &old_folders);
        let _ = std::fs::remove_file(&tmp_zip);
        let new_folders = install_res?;

        if let Some(list) = self.state.flavors.get_mut(&flavor) {
            if let Some(addon) = list.iter_mut().find(|a| a.id == addon_id) {
                addon.folders = new_folders;
                addon.version = entry.version.clone();
                if let Some(fid) = entry.file_id {
                    addon.curseforge_file_id = Some(fid);
                }
                addon.file_name_on_disk = Some(entry.file_name.clone());
                addon.installed_at = Some(Utc::now());
                if pin_manual_only {
                    addon.auto_update_disabled = true;
                }
                // Clear stale update flag until next check (or keep accurate)
                addon.latest_update = None;
            }
        }
        let _ = Config::save_state(&self.state);
        Ok(if pin_manual_only {
            format!(
                "Installed {} {} (set to Manual Only to keep this version)",
                name, entry.version
            )
        } else {
            format!("Installed {} {}", name, entry.version)
        })
    }

    pub async fn fetch_changelog(&self, addon: &InstalledAddon) -> String {
        if let Some(ref u) = addon.latest_update {
            if let Some(ref cl) = u.changelog {
                if !cl.trim().is_empty() {
                    return cl.clone();
                }
            }
            if let (Some(cf_id), Some(file_id)) = (addon.curseforge_id, u.latest_file_id) {
                let cf = CurseForgeClient::new(&self.http, &self.config.curseforge_api_key);
                if let Ok(text) = cf.get_changelog(cf_id, file_id).await {
                    if !text.trim().is_empty() {
                        return text;
                    }
                }
            }
        }
        "No changelog notes available for this release.".into()
    }

    pub fn backup_wtf(&self, flavor: Flavor) -> Result<PathBuf> {
        let detected = self
            .detected_flavors()
            .into_iter()
            .find(|d| d.flavor == flavor)
            .with_context(|| format!("No WoW {} directory found", flavor.label()))?;
        installer::backup_wtf_dir(&detected.flavor_dir, flavor.cli_name())
    }
}

fn parse_direct_github_input(q: &str) -> Option<String> {
    if q.contains("github.com/") {
        return providers::extract_github_repo(q);
    }
    if q.contains('/') && !q.contains(' ') && q.split('/').count() == 2 {
        let (a, b) = q.split_once('/')?;
        if !a.is_empty() && !b.is_empty() {
            return Some(format!("{a}/{b}"));
        }
    }
    None
}
