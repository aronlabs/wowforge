pub mod cf_import;
pub mod config;
pub mod fingerprint;
pub mod installer;
pub mod model;
pub mod profile_sync;
pub mod providers;
pub mod self_update;
pub mod toc;
pub mod uri_handler;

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

    /// Check for updates across ALL detected WoW flavors in sequence.
    /// Returns `(flavor, updates_found)` per detected flavor.
    pub async fn check_all_flavors(&mut self) -> Result<Vec<(Flavor, usize)>> {
        let detected = self.detected_flavors();
        let mut results = Vec::with_capacity(detected.len());
        for d in detected {
            let n = self.check_updates(d.flavor).await.unwrap_or(0);
            results.push((d.flavor, n));
        }
        Ok(results)
    }

    /// Install all available direct updates across ALL detected WoW flavors.
    /// Returns `(updated_count, failed_count)`.
    pub async fn update_all_flavors(&mut self) -> Result<(usize, usize)> {
        let detected = self.detected_flavors();
        let mut ok_count = 0usize;
        let mut err_count = 0usize;
        for d in detected {
            let ids: Vec<String> = self
                .state
                .flavors
                .get(&d.flavor)
                .map(|list| {
                    list.iter()
                        .filter(|a| {
                            a.has_update()
                                && a.latest_update
                                    .as_ref()
                                    .and_then(|u| u.download_url.as_ref())
                                    .is_some()
                        })
                        .map(|a| a.id.clone())
                        .collect()
                })
                .unwrap_or_default();
            for id in ids {
                match self.update_addon(d.flavor, &id).await {
                    Ok(_) => ok_count += 1,
                    Err(e) => {
                        tracing::warn!("Update failed for {id} ({}): {e}", d.flavor.label());
                        err_count += 1;
                    }
                }
            }
        }
        Ok((ok_count, err_count))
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

        // 1. Direct `curseforge://install?addonId=...&fileId=...` URI
        if let Some(cf_uri) = uri_handler::parse_curseforge_uri(q) {
            let resolved = self.resolve_curseforge_uri(&cf_uri, flavor).await?;
            return Ok(vec![resolved.item]);
        }

        // 2. Direct WoWInterface URL (`wowinterface.com/downloads/info12345-...`, `fileinfo.php?id=12345`, `wowi:12345`)
        if let Some(wid) = parse_wowi_url_or_id(q) {
            let wowi = WowiClient::new(&self.http);
            if let Some(det) = wowi.get_details(wid).await? {
                return Ok(vec![SearchResult {
                    provider: ProviderKind::WoWInterface,
                    external_id: format!("wowi:{wid}"),
                    name: det.title,
                    author: det.author.unwrap_or_default(),
                    summary: det.description.unwrap_or_default(),
                    download_count: 0,
                    latest_version: det.version.unwrap_or_else(|| "Latest".into()),
                    website_url: Some(format!(
                        "https://www.wowinterface.com/downloads/info{wid}.html"
                    )),
                    curseforge_id: None,
                    curseforge_slug: None,
                    github_repo: None,
                    wowi_id: Some(wid),
                    tukui_slug: None,
                    allow_distribution: true,
                    direct_download_url: det.download_uri,
                    file_name: det.file_name,
                    file_id: Some(wid),
                }]);
            }
            bail!("WoWInterface addon #{wid} was not found.");
        }

        // 3. Direct GitHub `owner/repo` or `https://github.com/owner/repo/...` URL
        if let Some(repo) = parse_direct_github_input(q) {
            let gh = GitHubClient::new(&self.http, &self.config.github_token);
            return Ok(vec![gh.inspect_repo(&repo, flavor).await?]);
        }

        // 4. Direct CurseForge web URL (`https://www.curseforge.com/wow/addons/<slug>...`)
        if let Some(slug) = parse_curseforge_web_slug(q) {
            let cf = CurseForgeClient::new(&self.http, &self.config.curseforge_api_key);
            if cf.is_configured() {
                if let Ok(Some(item)) = cf.search_by_slug(&slug, flavor).await {
                    return Ok(vec![item]);
                }
            }
            // Fall back to searching WoWI/TukUI using the slug words if CF slug search returned 403
            let fallback_query = slug.replace('-', " ");
            let mut results = Vec::new();
            let wowi = WowiClient::new(&self.http);
            let tukui = TukuiClient::new(&self.http);
            if let Ok(w_res) = wowi.search(&fallback_query, 10).await {
                results.extend(w_res);
            }
            if let Ok(t_res) = tukui.search(&fallback_query).await {
                results.extend(t_res);
            }
            if !results.is_empty() {
                return Ok(results);
            }
            bail!(
                "CurseForge restricts URL slug lookup on personal API keys. Click the Install button on CurseForge (opens in WoWForge) or paste cf:<ProjectID> from the addon's About Project sidebar."
            );
        }

        // 5. Direct TukUI URL (`https://www.tukui.org/...` or `tukui:<slug>`)
        if let Some(slug) = parse_tukui_url_or_slug(q) {
            let tukui = TukuiClient::new(&self.http);
            let res = tukui.search(&slug).await?;
            if !res.is_empty() {
                return Ok(res);
            }
        }

        // 6. Direct `.zip` download URL (`https://.../MyAddon.zip`)
        if is_direct_zip_url(q) {
            let raw_name = q
                .split('?')
                .next()
                .unwrap_or(q)
                .rsplit('/')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or("addon.zip")
                .to_string();
            let display_name = raw_name
                .trim_end_matches(".zip")
                .trim_end_matches(".ZIP")
                .to_string();
            return Ok(vec![SearchResult {
                provider: ProviderKind::Local,
                external_id: format!("url:{raw_name}"),
                name: display_name,
                author: "Direct URL".into(),
                summary: format!("Direct archive download: {q}"),
                download_count: 0,
                latest_version: "Direct .zip".into(),
                website_url: Some(q.to_string()),
                curseforge_id: None,
                curseforge_slug: None,
                github_repo: None,
                wowi_id: None,
                tukui_slug: None,
                allow_distribution: true,
                direct_download_url: Some(q.to_string()),
                file_name: Some(raw_name),
                file_id: None,
            }]);
        }

        // 7. Direct CurseForge mod ID lookup (`cf:2382` or pure numeric `2382`) — works even when `/v1/mods/search` is restricted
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

    /// Restore a saved WTF backup zip into `flavor` (creating a pre-restore safety backup first).
    pub fn restore_wtf(&self, flavor: Flavor, backup_zip: &Path) -> Result<Option<PathBuf>> {
        let detected = self
            .detected_flavors()
            .into_iter()
            .find(|d| d.flavor == flavor)
            .with_context(|| format!("No WoW {} directory found", flavor.label()))?;
        installer::restore_wtf_backup(backup_zip, &detected.flavor_dir, flavor.cli_name())
    }

    /// Scan `flavor`'s `WTF/Account/**/SavedVariables` for files not tied to any installed addon.
    pub fn scan_orphaned_saved_variables(&self, flavor: Flavor) -> Vec<installer::OrphanedSavedVar> {
        let Some(detected) = self.detected_flavors().into_iter().find(|d| d.flavor == flavor) else {
            return Vec::new();
        };
        let addons = self
            .state
            .flavors
            .get(&flavor)
            .map(|v| v.as_slice())
            .unwrap_or(&[]);
        installer::scan_orphaned_saved_variables(&detected.flavor_dir, &detected.addons_dir, addons)
    }

    /// Safely remove selected orphaned SavedVariables files after creating a full `WTF/` backup.
    pub fn clean_orphaned_saved_variables(
        &self,
        flavor: Flavor,
        targets: &[PathBuf],
    ) -> Result<(usize, PathBuf)> {
        let detected = self
            .detected_flavors()
            .into_iter()
            .find(|d| d.flavor == flavor)
            .with_context(|| format!("No WoW {} directory found", flavor.label()))?;
        installer::clean_orphaned_saved_variables(&detected.flavor_dir, flavor.cli_name(), targets)
    }

    /// Export a flavor's installed addon list as a portable profile struct.
    pub fn export_flavor_profile(&self, flavor: Flavor) -> profile_sync::AddonProfileExport {
        let addons = self
            .state
            .flavors
            .get(&flavor)
            .map(|v| v.as_slice())
            .unwrap_or(&[]);
        profile_sync::build_profile_export(flavor, addons)
    }

    /// Import a portable addon profile into `target_flavor`, installing all missing addons
    /// and applying saved channel / auto-update / ignore preferences.
    pub async fn import_flavor_profile(
        &mut self,
        target_flavor: Flavor,
        profile: &profile_sync::AddonProfileExport,
    ) -> Result<profile_sync::ProfileImportReport> {
        self.scan_flavor(target_flavor)?;
        let mut report = profile_sync::ProfileImportReport::default();

        let http = self.http.clone();
        let cf_key = self.config.curseforge_api_key.clone();
        let gh_token = self.config.github_token.clone();
        let cf = CurseForgeClient::new(&http, &cf_key);
        let gh = GitHubClient::new(&http, &gh_token);
        let wowi = WowiClient::new(&http);
        let tukui = TukuiClient::new(&http);

        // Batch-fetch all CurseForge IDs referenced in the profile
        let cf_ids: Vec<u32> = profile
            .addons
            .iter()
            .filter_map(|a| a.curseforge_id)
            .collect();
        let cf_mods = if cf.is_configured() && !cf_ids.is_empty() {
            cf.get_mods(&cf_ids).await.unwrap_or_default()
        } else {
            HashMap::new()
        };

        for entry in &profile.addons {
            // Check if already installed in target_flavor
            let already = self
                .state
                .flavors
                .get(&target_flavor)
                .map(|list| {
                    list.iter().any(|existing| {
                        (entry.curseforge_id.is_some()
                            && existing.curseforge_id == entry.curseforge_id)
                            || (entry.github_repo.is_some()
                                && existing.github_repo.as_deref().map(|s| s.to_ascii_lowercase())
                                    == entry.github_repo.as_deref().map(|s| s.to_ascii_lowercase()))
                            || (entry.wowi_id.is_some() && existing.wowi_id == entry.wowi_id)
                            || (entry.tukui_slug.is_some()
                                && existing.tukui_slug.as_deref().map(|s| s.to_ascii_lowercase())
                                    == entry.tukui_slug.as_deref().map(|s| s.to_ascii_lowercase()))
                            || existing.name.eq_ignore_ascii_case(&entry.name)
                    })
                })
                .unwrap_or(false);

            if already {
                report.already_present.push(entry.name.clone());
                continue;
            }

            // Build a SearchResult from the available provider metadata
            let mut candidate: Option<SearchResult> = None;

            if let Some(cf_id) = entry.curseforge_id {
                if let Some(m) = cf_mods.get(&cf_id) {
                    let files = cf
                        .get_mod_files(cf_id, target_flavor)
                        .await
                        .unwrap_or_default();
                    let best = pick_best_cf_file(&files, target_flavor, entry.channel);
                    let allow_dist = m.allow_mod_distribution.unwrap_or(true);
                    let gh_repo = entry.github_repo.clone().or_else(|| {
                        m.links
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
                            })
                    });
                    if best.is_some() || gh_repo.is_some() {
                        candidate = Some(SearchResult {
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
                                .unwrap_or_else(|| "Latest".into()),
                            website_url: m.links.as_ref().and_then(|l| l.website_url.clone()),
                            curseforge_id: Some(cf_id),
                            curseforge_slug: Some(m.slug.clone()),
                            github_repo: gh_repo,
                            wowi_id: entry.wowi_id,
                            tukui_slug: entry.tukui_slug.clone(),
                            allow_distribution: allow_dist,
                            direct_download_url: if allow_dist {
                                best.as_ref().and_then(|f| f.download_url.clone())
                            } else {
                                None
                            },
                            file_name: best.as_ref().map(|f| f.file_name.clone()),
                            file_id: best.as_ref().map(|f| f.id),
                        });
                    }
                }
            }

            if candidate.is_none() {
                if let Some(ref repo) = entry.github_repo {
                    if let Ok(item) = gh.inspect_repo(repo, target_flavor).await {
                        candidate = Some(item);
                    }
                }
            }

            if candidate.is_none() {
                if let Some(wid) = entry.wowi_id {
                    if let Ok(Some(det)) = wowi.get_details(wid).await {
                        candidate = Some(SearchResult {
                            provider: ProviderKind::WoWInterface,
                            external_id: format!("wowi:{wid}"),
                            name: det.title,
                            author: det.author.unwrap_or_default(),
                            summary: det.description.unwrap_or_default(),
                            download_count: 0,
                            latest_version: det.version.unwrap_or_else(|| "Latest".into()),
                            website_url: Some(format!(
                                "https://www.wowinterface.com/downloads/info{wid}.html"
                            )),
                            curseforge_id: None,
                            curseforge_slug: None,
                            github_repo: None,
                            wowi_id: Some(wid),
                            tukui_slug: None,
                            allow_distribution: true,
                            direct_download_url: det.download_uri,
                            file_name: det.file_name,
                            file_id: Some(wid),
                        });
                    }
                }
            }

            if candidate.is_none() {
                if let Some(ref slug) = entry.tukui_slug {
                    if let Ok(res) = tukui.search(slug).await {
                        candidate = res.into_iter().find(|r| {
                            r.tukui_slug
                                .as_deref()
                                .map(|s| s.eq_ignore_ascii_case(slug))
                                .unwrap_or(false)
                        });
                    }
                }
            }

            let Some(item) = candidate else {
                report.skipped_unresolvable.push(entry.name.clone());
                continue;
            };

            match self.install_search_result(target_flavor, &item).await {
                Ok(_) => {
                    // Apply imported per-addon settings
                    if let Some(list) = self.state.flavors.get_mut(&target_flavor) {
                        if let Some(a) = list.iter_mut().find(|a| a.id == item.external_id) {
                            a.channel = entry.channel;
                            a.auto_update_disabled = entry.auto_update_disabled;
                            a.ignored = entry.ignored;
                        }
                    }
                    report.installed.push(entry.name.clone());
                }
                Err(e) => {
                    report.failed.push((entry.name.clone(), e.to_string()));
                }
            }
        }

        let _ = Config::save_state(&self.state);
        Ok(report)
    }

    /// Resolve a `curseforge://install?addonId=<id>&fileId=<id>` browser URI into a ready-to-install
    /// target, automatically detecting the best WoW flavor from the file metadata.
    pub async fn resolve_curseforge_uri(
        &self,
        uri: &uri_handler::CurseForgeUri,
        fallback_flavor: Flavor,
    ) -> Result<uri_handler::ResolvedUriInstall> {
        let cf = CurseForgeClient::new(&self.http, &self.config.curseforge_api_key);
        if !cf.is_configured() {
            bail!(
                "CurseForge API key is required to resolve curseforge:// install links. Add your free key in Settings."
            );
        }

        let mods = cf.get_mods(&[uri.addon_id]).await?;
        let m = mods
            .get(&uri.addon_id)
            .with_context(|| format!("CurseForge addon #{} was not found", uri.addon_id))?;

        let detected_flavors: Vec<Flavor> =
            self.detected_flavors().into_iter().map(|d| d.flavor).collect();

        // 1. If the browser gave an exact `fileId`, fetch that exact file record first
        let mut chosen_file = if let Some(fid) = uri.file_id {
            cf.get_mod_file(uri.addon_id, fid).await.ok()
        } else {
            None
        };

        // 2. Determine which WoW flavors the chosen file supports
        let mut supported_flavors: Vec<Flavor> = Vec::new();
        if let Some(ref f) = chosen_file {
            if let Some(ref svs) = f.sortable_game_versions {
                for sv in svs {
                    if let Some(tid) = sv.game_version_type_id {
                        if let Some(fl) = Flavor::from_curseforge_type_id(tid) {
                            if !supported_flavors.contains(&fl) {
                                supported_flavors.push(fl);
                            }
                        }
                    }
                }
            }
            if supported_flavors.is_empty() {
                if let Some(ref gvs) = f.game_versions {
                    for &fl in Flavor::ALL {
                        if gvs
                            .iter()
                            .any(|v| fl.version_prefixes().iter().any(|p| v.starts_with(p)))
                            && !supported_flavors.contains(&fl)
                        {
                            supported_flavors.push(fl);
                        }
                    }
                }
            }
        }

        // Pick best matching detected flavor
        let recommended_flavor = if supported_flavors.contains(&fallback_flavor) {
            fallback_flavor
        } else if let Some(&fl) = supported_flavors
            .iter()
            .find(|fl| detected_flavors.contains(fl))
        {
            fl
        } else if let Some(&fl) = supported_flavors.first() {
            fl
        } else {
            fallback_flavor
        };

        // 3. If no exact fileId was given (or fetch failed), pick best file for recommended_flavor
        if chosen_file.is_none() {
            let files = cf
                .get_mod_files(uri.addon_id, recommended_flavor)
                .await
                .unwrap_or_default();
            chosen_file = pick_best_cf_file(&files, recommended_flavor, Default::default())
                .or_else(|| {
                    pick_best_cf_file(
                        m.latest_files.as_deref().unwrap_or(&[]),
                        recommended_flavor,
                        Default::default(),
                    )
                });
        }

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
            .or_else(|| providers::known_github_fallback(uri.addon_id).map(|s| s.to_string()));

        let mut direct_url = if allow_dist {
            chosen_file
                .as_ref()
                .and_then(|f| f.download_url.clone())
                .filter(|s| !s.is_empty())
        } else {
            None
        };
        let mut file_name = chosen_file.as_ref().map(|f| f.file_name.clone());
        let mut version_label = chosen_file
            .as_ref()
            .map(|f| {
                f.display_name
                    .clone()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| f.file_name.clone())
            })
            .unwrap_or_else(|| "Latest".into());
        let mut via_github_fallback = false;

        // If CurseForge opted out of 3rd-party API downloads, check GitHub fallback right away
        if direct_url.is_none() && self.config.enable_fallback_sources {
            if let Some(ref repo) = github_repo {
                let gh = GitHubClient::new(&self.http, &self.config.github_token);
                if let Ok(Some(u)) = gh
                    .fetch_latest_update(repo, recommended_flavor, Default::default(), "", true)
                    .await
                {
                    if u.download_url.is_some() {
                        direct_url = u.download_url;
                        file_name = Some(u.file_name);
                        version_label = u.latest_version;
                        via_github_fallback = true;
                    }
                }
            }
        }

        let item = SearchResult {
            provider: if via_github_fallback {
                ProviderKind::GitHub
            } else {
                ProviderKind::CurseForge
            },
            external_id: format!("cf:{}", uri.addon_id),
            name: m.name.clone(),
            author: m
                .authors
                .as_ref()
                .and_then(|a| a.first())
                .map(|a| a.name.clone())
                .unwrap_or_default(),
            summary: m.summary.clone().unwrap_or_default(),
            download_count: m.download_count.unwrap_or(0),
            latest_version: version_label.clone(),
            website_url: m.links.as_ref().and_then(|l| l.website_url.clone()),
            curseforge_id: Some(uri.addon_id),
            curseforge_slug: Some(m.slug.clone()),
            github_repo,
            wowi_id: None,
            tukui_slug: None,
            allow_distribution: allow_dist,
            direct_download_url: direct_url,
            file_name: file_name.clone(),
            file_id: chosen_file.as_ref().map(|f| f.id).or(uri.file_id),
        };

        Ok(uri_handler::ResolvedUriInstall {
            uri: uri.clone(),
            item,
            recommended_flavor,
            supported_flavors,
            file_name,
            version_label,
            via_github_fallback,
        })
    }
}

fn parse_direct_github_input(q: &str) -> Option<String> {
    let trimmed = q.trim();
    if trimmed.contains("github.com/") {
        return providers::extract_github_repo(trimmed);
    }
    if let Some(rest) = trimmed.strip_prefix("gh:") {
        return parse_direct_github_input(rest);
    }
    if trimmed.contains('/')
        && !trimmed.contains(' ')
        && !trimmed.contains("://")
        && trimmed.split('/').count() == 2
    {
        let (a, b) = trimmed.split_once('/')?;
        let b = b.trim_end_matches(".git");
        if !a.is_empty() && !b.is_empty() {
            return Some(format!("{a}/{b}"));
        }
    }
    None
}

fn parse_wowi_url_or_id(q: &str) -> Option<u32> {
    let trimmed = q.trim();
    if let Some(rest) = trimmed.strip_prefix("wowi:") {
        return rest.trim().parse::<u32>().ok();
    }
    let lower = trimmed.to_ascii_lowercase();
    if !lower.contains("wowinterface.com") {
        return None;
    }
    // `.../downloads/info12345-AddonName.html`, `.../downloads/download12345-...`, `fileinfo.php?id=12345`
    if let Some(idx) = lower.find("id=") {
        let digits: String = trimmed[idx + 3..]
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if let Ok(n) = digits.parse::<u32>() {
            return Some(n);
        }
    }
    for prefix in ["info", "download", "fileinfo"] {
        if let Some(idx) = lower.find(&format!("/{prefix}")) {
            let start = idx + 1 + prefix.len();
            let digits: String = trimmed[start..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let Ok(n) = digits.parse::<u32>() {
                return Some(n);
            }
        }
    }
    None
}

fn parse_curseforge_web_slug(q: &str) -> Option<String> {
    let lower = q.trim().to_ascii_lowercase();
    let idx = lower.find("curseforge.com/wow/addons/")?;
    let rest = &q.trim()[idx + "curseforge.com/wow/addons/".len()..];
    let slug = rest.split(['/', '?', '#']).next()?.trim();
    if slug.is_empty() {
        None
    } else {
        Some(slug.to_string())
    }
}

fn parse_tukui_url_or_slug(q: &str) -> Option<String> {
    let trimmed = q.trim();
    if let Some(rest) = trimmed.strip_prefix("tukui:") {
        let s = rest.trim();
        return if s.is_empty() { None } else { Some(s.to_string()) };
    }
    let lower = trimmed.to_ascii_lowercase();
    if !lower.contains("tukui.org") {
        return None;
    }
    if lower.contains("elvui") {
        return Some("elvui".into());
    }
    if lower.contains("tukui") {
        return Some("tukui".into());
    }
    None
}

fn is_direct_zip_url(q: &str) -> bool {
    let lower = q.trim().to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return false;
    }
    let path_only = lower.split(['?', '#']).next().unwrap_or("");
    path_only.ends_with(".zip")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_direct_browse_urls() {
        assert_eq!(
            parse_direct_github_input("https://github.com/BigWigsMods/BigWigs/releases"),
            Some("BigWigsMods/BigWigs".into())
        );
        assert_eq!(
            parse_direct_github_input("gh:Tercioo/Details-Damage-Meter"),
            Some("Tercioo/Details-Damage-Meter".into())
        );
        assert_eq!(
            parse_wowi_url_or_id("https://www.wowinterface.com/downloads/info12995-Bagnon.html"),
            Some(12995)
        );
        assert_eq!(
            parse_wowi_url_or_id("https://www.wowinterface.com/downloads/fileinfo.php?id=25687"),
            Some(25687)
        );
        assert_eq!(
            parse_wowi_url_or_id("wowi:12995"),
            Some(12995)
        );
        assert_eq!(
            parse_curseforge_web_slug("https://www.curseforge.com/wow/addons/deadly-boss-mods/files/12345"),
            Some("deadly-boss-mods".into())
        );
        assert_eq!(
            parse_tukui_url_or_slug("https://www.tukui.org/download.php?ui=elvui"),
            Some("elvui".into())
        );
        assert!(is_direct_zip_url("https://example.com/files/MyAddon-1.2.3.zip?dl=1"));
        assert!(!is_direct_zip_url("https://github.com/BigWigsMods/BigWigs"));
    }
}
