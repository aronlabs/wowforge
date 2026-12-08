#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod theme;

use eframe::egui;
use egui::{Align, Color32, CornerRadius, Layout, Margin, RichText, Stroke, Vec2};
use std::collections::HashSet;
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use theme::*;
use wowforge_core::config::Config;
use wowforge_core::installer::{self, OrphanedSavedVar, WtfBackupEntry};
use wowforge_core::model::{
    AddonCategory, AddonVersionEntry, BrowseSort, DetectedFlavor, Flavor, FundingLink,
    InstalledAddon, LocalZipCandidate, PersistedState, ProviderKind, ReleaseChannel, SearchResult,
};
use wowforge_core::profile_sync;
use wowforge_core::providers::curseforge::CurseForgeClient;
use wowforge_core::resilience;
use wowforge_core::self_update::{self, AppReleaseInfo};
use wowforge_core::uri_handler::{self, ResolvedUriInstall};
use wowforge_core::WoWForgeEngine;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Addons,
    Browse,
    Downloads,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AddonFilter {
    All,
    Updates,
    ManualOnly,
    Fallback,
    BrowserOnly,
    Ignored,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AddonSort {
    UpdatesFirst,
    NameAsc,
    RecentlyUpdated,
    Source,
}

impl AddonSort {
    fn label(self) -> &'static str {
        match self {
            AddonSort::UpdatesFirst => "Updates First",
            AddonSort::NameAsc => "Name A-Z",
            AddonSort::RecentlyUpdated => "Recently Updated",
            AddonSort::Source => "Source",
        }
    }

    fn next(self) -> Self {
        match self {
            AddonSort::UpdatesFirst => AddonSort::NameAsc,
            AddonSort::NameAsc => AddonSort::RecentlyUpdated,
            AddonSort::RecentlyUpdated => AddonSort::Source,
            AddonSort::Source => AddonSort::UpdatesFirst,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SearchSourceFilter {
    All,
    CurseForge,
    WoWInterface,
    TukUI,
}

enum BgEvent {
    StateReloaded {
        config: Config,
        state: PersistedState,
        flavors: Vec<DetectedFlavor>,
        downloads: Vec<LocalZipCandidate>,
        toast: Option<(String, bool)>,
    },
    SearchResults(Result<Vec<SearchResult>, String>),
    CategoriesLoaded(Vec<AddonCategory>),
    FundingLoaded {
        flavor: Flavor,
        addon_id: String,
        links: Vec<FundingLink>,
    },
    ChangelogLoaded {
        title: String,
        body: String,
    },
    VersionsLoaded {
        flavor: Flavor,
        addon_id: String,
        addon_name: String,
        res: Result<Vec<AddonVersionEntry>, String>,
    },
    KeyTested(Result<String, String>),
    AppUpdateChecked {
        res: Result<AppReleaseInfo, String>,
        manual: bool,
    },
    AppUpdateInstalled(Result<PathBuf, String>),
    UriResolved(Result<ResolvedUriInstall, String>),
    IncomingUri(String),
    DownloadsRefreshed(Vec<LocalZipCandidate>),
    WtfBackupsLoaded {
        backups: Vec<WtfBackupEntry>,
        toast: Option<(String, bool)>,
    },
    OrphansScanned {
        flavor: Flavor,
        orphans: Vec<OrphanedSavedVar>,
    },
    OrphansCleaned {
        removed_paths: HashSet<PathBuf>,
        backups: Vec<WtfBackupEntry>,
        toast: (String, bool),
    },
    TrayStatus(bool),
    Toast(String, bool),
}

struct WoWForgeApp {
    rt: Arc<tokio::runtime::Runtime>,
    tx: Sender<BgEvent>,
    rx: Receiver<BgEvent>,

    config: Config,
    state: PersistedState,
    flavors: Vec<DetectedFlavor>,
    active_flavor: Flavor,
    active_tab: Tab,
    active_palette: DarkPalette,

    // My Addons state
    search_installed: String,
    addon_filter: AddonFilter,
    addon_sort: AddonSort,
    expanded_addon: Option<String>,
    github_edit_buf: String,
    confirm_remove_id: Option<String>,
    selected_addons: HashSet<String>,
    confirm_bulk_remove: bool,
    funding_requested: HashSet<String>,

    // Browse state
    browse_query: String,
    browse_source: SearchSourceFilter,
    browse_sort: BrowseSort,
    browse_category_id: Option<u32>,
    browse_categories: Vec<AddonCategory>,
    browse_initialized: bool,
    browse_results: Vec<SearchResult>,
    searching: bool,

    // Patch-version mismatch confirmation modal: (flavor, installed_ver, all_ids, safe_ids, mismatched_summary)
    mismatch_modal: Option<(Flavor, String, Vec<String>, Vec<String>, Vec<(String, String)>)>,

    // Downloads state
    download_zips: Vec<LocalZipCandidate>,
    manual_zip_path: String,
    show_all_downloads: bool,

    // Version history modal state
    versions_modal: Option<(Flavor, String, String, Vec<AddonVersionEntry>)>,
    pin_on_rollback: bool,

    // Settings state
    show_cf_key: bool,
    show_gh_token: bool,
    new_wow_root: String,
    tray_running: bool,
    #[allow(dead_code)]
    win_autostart: bool,
    uri_handler_registered: bool,
    profile_import_buf: String,
    wtf_backups: Vec<WtfBackupEntry>,
    confirm_restore_path: Option<PathBuf>,
    orphaned_svs: Vec<OrphanedSavedVar>,
    selected_orphans: HashSet<PathBuf>,
    orphans_scanned_flavor: Option<Flavor>,

    // URI install modal
    uri_install_modal: Option<(ResolvedUriInstall, Flavor)>,

    // Busy / Toast / Modal / Self-Update
    busy_label: Option<String>,
    toast: Option<(String, bool, std::time::Instant)>,
    changelog_modal: Option<(String, String)>,
    app_update: Option<AppReleaseInfo>,
    app_update_dismissed: bool,
}

impl Drop for WoWForgeApp {
    fn drop(&mut self) {
        uri_handler::clear_ui_alive();
    }
}

impl WoWForgeApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        start_tab: Tab,
        palette_override: Option<DarkPalette>,
        initial_uri: Option<String>,
    ) -> Self {
        uri_handler::mark_ui_alive();
        let rt = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("tokio runtime"),
        );
        let (tx, rx) = mpsc::channel();

        let engine = WoWForgeEngine::load().unwrap_or_else(|_| WoWForgeEngine {
            config: Config::default(),
            state: PersistedState::default(),
            http: reqwest::Client::new(),
        });
        let active_palette =
            palette_override.unwrap_or_else(|| DarkPalette::from_id(&engine.config.theme_palette));
        apply_theme(&cc.egui_ctx, active_palette.colors());

        let flavors = engine.detected_flavors();
        let active_flavor = flavors.first().map(|d| d.flavor).unwrap_or(Flavor::Retail);
        let wtf_backups = installer::list_wtf_backups();

        // Background single-instance heartbeat + `curseforge://` URI watcher.
        // Runs off the UI thread so `wowforge-ui` performs 0 GPU repaints while idle
        // (avoids Wayland/NVIDIA EGL swap blocking & Hyprland ANR dialogs).
        {
            let tx_bg = tx.clone();
            let ctx_bg = cc.egui_ctx.clone();
            rt.spawn(async move {
                let mut tick = 0u64;
                loop {
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                    tick = tick.wrapping_add(1);
                    if tick % 4 == 0 {
                        uri_handler::mark_ui_alive();
                    }
                    let pending = uri_handler::take_pending_uris();
                    if !pending.is_empty() {
                        for u in pending {
                            let _ = tx_bg.send(BgEvent::IncomingUri(u));
                        }
                        ctx_bg.request_repaint();
                    }
                }
            });
        }

        let mut app = Self {
            rt,
            tx,
            rx,
            config: engine.config,
            state: engine.state,
            flavors,
            active_flavor,
            active_tab: start_tab,
            active_palette,
            search_installed: String::new(),
            addon_filter: AddonFilter::All,
            addon_sort: AddonSort::UpdatesFirst,
            expanded_addon: None,
            github_edit_buf: String::new(),
            confirm_remove_id: None,
            selected_addons: HashSet::new(),
            confirm_bulk_remove: false,
            funding_requested: HashSet::new(),
            browse_query: String::new(),
            browse_source: SearchSourceFilter::All,
            browse_sort: BrowseSort::Popularity,
            browse_category_id: None,
            browse_categories: Vec::new(),
            browse_initialized: false,
            browse_results: Vec::new(),
            searching: false,
            mismatch_modal: None,
            download_zips: Vec::new(),
            manual_zip_path: String::new(),
            show_all_downloads: false,
            versions_modal: None,
            pin_on_rollback: true,
            show_cf_key: false,
            show_gh_token: false,
            new_wow_root: String::new(),
            tray_running: false,
            win_autostart: is_windows_autostart_enabled(),
            uri_handler_registered: uri_handler::is_curseforge_uri_registered(),
            profile_import_buf: String::new(),
            wtf_backups,
            confirm_restore_path: None,
            orphaned_svs: Vec::new(),
            selected_orphans: HashSet::new(),
            orphans_scanned_flavor: None,
            uri_install_modal: None,
            busy_label: None,
            toast: None,
            changelog_modal: None,
            app_update: None,
            app_update_dismissed: false,
        };

        app.spawn_ensure_tray_on_launch(app.config.auto_start_tray_with_ui, cc.egui_ctx.clone());
        if let Some(uri_raw) = initial_uri {
            app.handle_incoming_uri(&uri_raw, cc.egui_ctx.clone());
        } else if app.state.last_check.is_none() && !app.flavors.is_empty() {
            app.spawn_check_updates(app.active_flavor, cc.egui_ctx.clone());
        } else {
            app.spawn_rescan_disk(cc.egui_ctx.clone(), false);
        }
        if app.config.check_app_updates {
            app.spawn_check_app_update(cc.egui_ctx.clone(), false);
        }
        app
    }

    fn pal(&self) -> Palette {
        self.active_palette.colors()
    }

    fn set_palette(&mut self, next: DarkPalette, ctx: &egui::Context) {
        self.active_palette = next;
        self.config.theme_palette = next.id().to_string();
        apply_theme(ctx, next.colors());
        let _ = self.config.save();
    }

    fn set_toast(&mut self, msg: impl Into<String>, is_err: bool) {
        self.toast = Some((msg.into(), is_err, std::time::Instant::now()));
    }

    fn current_addons(&self) -> &[InstalledAddon] {
        self.state
            .flavors
            .get(&self.active_flavor)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    fn current_game_version(&self, flavor: Flavor) -> Option<&str> {
        self.flavors
            .iter()
            .find(|d| d.flavor == flavor)
            .and_then(|d| d.game_version.as_deref())
    }

    fn current_addons_dir(&self, flavor: Flavor) -> Option<PathBuf> {
        self.flavors
            .iter()
            .find(|d| d.flavor == flavor)
            .map(|d| d.addons_dir.clone())
    }

    fn mismatch_guard_active(&self, flavor: Flavor) -> bool {
        if !self.config.warn_game_version_mismatch {
            return false;
        }
        let Some(inst) = self.current_game_version(flavor) else {
            return false;
        };
        self.config
            .ignored_mismatch_versions
            .get(&flavor)
            .map(|ig| ig != inst)
            .unwrap_or(true)
    }

    /// Gate an update action through the patch-version mismatch modal if any target addon targets
    /// a WoW patch newer than the installed client version.
    fn request_update_addons(&mut self, flavor: Flavor, ids: Vec<String>, ctx: egui::Context) {
        if ids.is_empty() {
            return;
        }
        if self.mismatch_guard_active(flavor) {
            if let Some(inst_ver) = self.current_game_version(flavor).map(str::to_string) {
                let mut mismatched: Vec<(String, String)> = Vec::new();
                let mut safe_ids: Vec<String> = Vec::new();
                if let Some(list) = self.state.flavors.get(&flavor) {
                    for id in &ids {
                        if let Some(a) = list.iter().find(|a| &a.id == id) {
                            if a.has_game_version_mismatch(Some(&inst_ver)) {
                                let target = a
                                    .latest_update
                                    .as_ref()
                                    .and_then(|u| u.target_game_version.clone())
                                    .unwrap_or_else(|| "newer patch".into());
                                mismatched.push((a.name.clone(), target));
                            } else {
                                safe_ids.push(id.clone());
                            }
                        }
                    }
                }
                if !mismatched.is_empty() {
                    self.mismatch_modal = Some((flavor, inst_ver, ids, safe_ids, mismatched));
                    return;
                }
            }
        }
        self.spawn_update_addons(flavor, ids, ctx);
    }

    fn spawn_reinstall_addon(&mut self, flavor: Flavor, addon_id: String, ctx: egui::Context) {
        self.busy_label = Some("Reinstalling addon…".into());
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            let res = async {
                let mut engine = WoWForgeEngine::load()?;
                let msg = engine.reinstall_addon(flavor, &addon_id).await?;
                let flavors = engine.detected_flavors();
                let downloads = engine.scan_downloads(flavor);
                Ok::<_, anyhow::Error>((engine.config, engine.state, flavors, downloads, msg))
            }
            .await;
            match res {
                Ok((config, state, flavors, downloads, msg)) => {
                    let _ = tx.send(BgEvent::StateReloaded {
                        config,
                        state,
                        flavors,
                        downloads,
                        toast: Some((msg, false)),
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgEvent::Toast(format!("Reinstall failed: {e}"), true));
                }
            }
            ctx.request_repaint();
        });
    }

    fn spawn_load_categories(&mut self, ctx: egui::Context) {
        if self.config.curseforge_api_key.trim().is_empty() {
            return;
        }
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            if let Ok(engine) = WoWForgeEngine::load() {
                if let Ok(cats) = engine.browse_categories().await {
                    let _ = tx.send(BgEvent::CategoriesLoaded(cats));
                    ctx.request_repaint();
                }
            }
        });
    }

    fn spawn_fetch_funding(&mut self, flavor: Flavor, addon_id: String, ctx: egui::Context) {
        let key = format!("{}:{}", flavor.cli_name(), addon_id);
        if !self.funding_requested.insert(key) {
            return;
        }
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            if let Ok(mut engine) = WoWForgeEngine::load() {
                let links = engine.fetch_addon_funding_links(flavor, &addon_id).await;
                if !links.is_empty() {
                    let _ = tx.send(BgEvent::FundingLoaded {
                        flavor,
                        addon_id,
                        links,
                    });
                    ctx.request_repaint();
                }
            }
        });
    }

    fn updates_count_for(&self, flavor: Flavor) -> usize {
        self.state
            .flavors
            .get(&flavor)
            .map(|v| v.iter().filter(|a| a.has_update()).count())
            .unwrap_or(0)
    }

    fn total_updates_count(&self) -> usize {
        self.flavors
            .iter()
            .map(|d| self.updates_count_for(d.flavor))
            .sum()
    }

    fn total_direct_updates_count(&self) -> usize {
        self.flavors
            .iter()
            .map(|d| {
                self.state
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
                            .count()
                    })
                    .unwrap_or(0)
            })
            .sum()
    }

    fn spawn_check_all_flavors(&mut self, ctx: egui::Context) {
        self.busy_label = Some("Checking updates across all WoW flavors…".into());
        let tx = self.tx.clone();
        let active_flavor = self.active_flavor;
        self.rt.spawn(async move {
            let res = async {
                let mut engine = WoWForgeEngine::load()?;
                let per_flavor = engine.check_all_flavors().await?;
                let mut auto_updated_total = 0usize;
                if engine.config.auto_update_enabled {
                    for (fl, _) in &per_flavor {
                        if let Ok(names) = engine.auto_update_eligible(*fl).await {
                            auto_updated_total += names.len();
                        }
                    }
                }
                let remaining_total: usize = per_flavor
                    .iter()
                    .map(|(fl, _)| {
                        engine
                            .state
                            .flavors
                            .get(fl)
                            .map(|list| list.iter().filter(|a| a.has_update()).count())
                            .unwrap_or(0)
                    })
                    .sum();
                let checked_count = per_flavor.len();
                let flavors = engine.detected_flavors();
                let downloads = engine.scan_downloads(active_flavor);
                Ok::<_, anyhow::Error>((
                    engine.config,
                    engine.state,
                    flavors,
                    downloads,
                    checked_count,
                    auto_updated_total,
                    remaining_total,
                ))
            }
            .await;

            match res {
                Ok((config, state, flavors, downloads, checked, auto_n, rem)) => {
                    let msg = if auto_n > 0 && rem > 0 {
                        format!(
                            "Checked {checked} flavor(s): auto-updated {auto_n}, {rem} manual/opt-out left"
                        )
                    } else if auto_n > 0 {
                        format!("Checked {checked} flavor(s): auto-updated {auto_n} addon(s)")
                    } else if rem > 0 {
                        format!("Checked {checked} flavor(s): {rem} update(s) available")
                    } else {
                        format!("Checked {checked} flavor(s): everything is up to date")
                    };
                    let _ = tx.send(BgEvent::StateReloaded {
                        config,
                        state,
                        flavors,
                        downloads,
                        toast: Some((msg, false)),
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgEvent::Toast(format!("Check all failed: {e}"), true));
                }
            }
            ctx.request_repaint();
        });
    }

    fn spawn_update_all_flavors(&mut self, ctx: egui::Context) {
        self.busy_label = Some("Updating addons across all WoW flavors…".into());
        let tx = self.tx.clone();
        let active_flavor = self.active_flavor;
        self.rt.spawn(async move {
            let res = async {
                let mut engine = WoWForgeEngine::load()?;
                let (ok_n, err_n) = engine.update_all_flavors().await?;
                let flavors = engine.detected_flavors();
                let downloads = engine.scan_downloads(active_flavor);
                Ok::<_, anyhow::Error>((engine.config, engine.state, flavors, downloads, ok_n, err_n))
            }
            .await;
            match res {
                Ok((config, state, flavors, downloads, ok_n, err_n)) => {
                    let (msg, is_err) = if err_n > 0 {
                        (
                            format!("Updated {ok_n} addon(s) across all flavors ({err_n} failed)"),
                            true,
                        )
                    } else if ok_n > 0 {
                        (format!("Updated {ok_n} addon(s) across all flavors"), false)
                    } else {
                        ("No direct updates available across flavors".into(), false)
                    };
                    let _ = tx.send(BgEvent::StateReloaded {
                        config,
                        state,
                        flavors,
                        downloads,
                        toast: Some((msg, is_err)),
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgEvent::Toast(format!("Update all failed: {e}"), true));
                }
            }
            ctx.request_repaint();
        });
    }

    fn spawn_import_profile(
        &mut self,
        target_flavor: Flavor,
        raw_input: String,
        ctx: egui::Context,
    ) {
        let profile = match profile_sync::parse_profile_import(&raw_input) {
            Ok(p) => p,
            Err(e) => {
                self.set_toast(format!("Invalid profile: {e}"), true);
                return;
            }
        };
        let count = profile.addons.len();
        self.busy_label = Some(format!(
            "Importing {count} addon(s) into {}…",
            target_flavor.label()
        ));
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            let res = async {
                let mut engine = WoWForgeEngine::load()?;
                let report = engine.import_flavor_profile(target_flavor, &profile).await?;
                let flavors = engine.detected_flavors();
                let downloads = engine.scan_downloads(target_flavor);
                Ok::<_, anyhow::Error>((engine.config, engine.state, flavors, downloads, report))
            }
            .await;
            match res {
                Ok((config, state, flavors, downloads, report)) => {
                    let is_err = !report.failed.is_empty() && report.installed.is_empty();
                    let _ = tx.send(BgEvent::StateReloaded {
                        config,
                        state,
                        flavors,
                        downloads,
                        toast: Some((report.summary_line(), is_err)),
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgEvent::Toast(format!("Profile import failed: {e}"), true));
                }
            }
            ctx.request_repaint();
        });
    }

    fn handle_incoming_uri(&mut self, raw: &str, ctx: egui::Context) {
        let Some(parsed) = uri_handler::parse_curseforge_uri(raw) else {
            self.set_toast(format!("Unrecognized CurseForge URI: {raw}"), true);
            return;
        };
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        self.busy_label = Some(format!(
            "Resolving CurseForge addon #{} from browser link…",
            parsed.addon_id
        ));
        let fallback_flavor = self.active_flavor;
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            let out = async {
                let engine = WoWForgeEngine::load()?;
                engine.resolve_curseforge_uri(&parsed, fallback_flavor).await
            }
            .await
            .map_err(|e| e.to_string());
            let _ = tx.send(BgEvent::UriResolved(out));
            ctx.request_repaint();
        });
    }

    fn spawn_check_updates(&mut self, flavor: Flavor, ctx: egui::Context) {
        self.busy_label = Some(if self.config.auto_update_enabled {
            format!("Checking & auto-updating {}…", flavor.label())
        } else {
            format!("Checking {} updates…", flavor.label())
        });
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            let res = async {
                let mut engine = WoWForgeEngine::load()?;
                let n = engine.check_updates(flavor).await?;
                let auto_updated = if engine.config.auto_update_enabled {
                    engine.auto_update_eligible(flavor).await.unwrap_or_default()
                } else {
                    Vec::new()
                };
                let remaining = engine
                    .state
                    .flavors
                    .get(&flavor)
                    .map(|list| list.iter().filter(|a| a.has_update()).count())
                    .unwrap_or(0);
                let flavors = engine.detected_flavors();
                let downloads = engine.scan_downloads(flavor);
                Ok::<_, anyhow::Error>((
                    engine.config,
                    engine.state,
                    flavors,
                    downloads,
                    n,
                    auto_updated,
                    remaining,
                ))
            }
            .await;
            match res {
                Ok((config, state, flavors, downloads, n, auto_updated, remaining)) => {
                    let msg = if !auto_updated.is_empty() && remaining > 0 {
                        format!(
                            "{}: auto-updated {} addon(s); {} manual/opt-out remaining",
                            flavor.label(),
                            auto_updated.len(),
                            remaining
                        )
                    } else if !auto_updated.is_empty() {
                        format!(
                            "{}: auto-updated {} addon(s)",
                            flavor.label(),
                            auto_updated.len()
                        )
                    } else if n > 0 {
                        format!("{}: {} update(s) available", flavor.label(), n)
                    } else {
                        format!("{}: all checked addons are up to date", flavor.label())
                    };
                    let _ = tx.send(BgEvent::StateReloaded {
                        config,
                        state,
                        flavors,
                        downloads,
                        toast: Some((msg, false)),
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgEvent::Toast(format!("Check failed: {e}"), true));
                }
            }
            ctx.request_repaint();
        });
    }

    fn spawn_update_addons(&mut self, flavor: Flavor, ids: Vec<String>, ctx: egui::Context) {
        if ids.is_empty() {
            return;
        }
        self.busy_label = Some(if ids.len() == 1 {
            "Updating addon…".into()
        } else {
            format!("Updating {} addons…", ids.len())
        });
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            let res = async {
                let mut engine = WoWForgeEngine::load()?;
                let mut ok_count = 0usize;
                let mut last_msg = String::new();
                let mut errors = Vec::new();
                for id in ids {
                    match engine.update_addon(flavor, &id).await {
                        Ok(m) => {
                            ok_count += 1;
                            last_msg = m;
                        }
                        Err(e) => errors.push(format!("{id}: {e}")),
                    }
                }
                let flavors = engine.detected_flavors();
                let downloads = engine.scan_downloads(flavor);
                let msg = if errors.is_empty() {
                    if ok_count == 1 {
                        last_msg
                    } else {
                        format!("Updated {ok_count} addons in {}", flavor.label())
                    }
                } else {
                    format!("Updated {ok_count}, {} failed: {}", errors.len(), errors[0])
                };
                Ok::<_, anyhow::Error>((
                    engine.config,
                    engine.state,
                    flavors,
                    downloads,
                    msg,
                    !errors.is_empty(),
                ))
            }
            .await;
            match res {
                Ok((config, state, flavors, downloads, msg, is_err)) => {
                    let _ = tx.send(BgEvent::StateReloaded {
                        config,
                        state,
                        flavors,
                        downloads,
                        toast: Some((msg, is_err)),
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgEvent::Toast(format!("Update failed: {e}"), true));
                }
            }
            ctx.request_repaint();
        });
    }

    fn spawn_search(&mut self, ctx: egui::Context) {
        self.searching = true;
        let query = self.browse_query.clone();
        let flavor = self.active_flavor;
        let category_id = self.browse_category_id;
        let sort = self.browse_sort;
        let src = match self.browse_source {
            SearchSourceFilter::All => None,
            SearchSourceFilter::CurseForge => Some(ProviderKind::CurseForge),
            SearchSourceFilter::WoWInterface => Some(ProviderKind::WoWInterface),
            SearchSourceFilter::TukUI => Some(ProviderKind::TukUI),
        };
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            let out = async {
                let engine = WoWForgeEngine::load()?;
                engine
                    .search_browse(&query, flavor, src, category_id, sort)
                    .await
            }
            .await
            .map_err(|e| e.to_string());
            let _ = tx.send(BgEvent::SearchResults(out));
            ctx.request_repaint();
        });
    }

    fn spawn_install_search(&mut self, item: SearchResult, ctx: egui::Context) {
        let flavor = self.active_flavor;
        self.busy_label = Some(format!("Installing {}…", item.name));
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            let res = async {
                let mut engine = WoWForgeEngine::load()?;
                let msg = engine.install_search_result(flavor, &item).await?;
                let flavors = engine.detected_flavors();
                let downloads = engine.scan_downloads(flavor);
                Ok::<_, anyhow::Error>((engine.config, engine.state, flavors, downloads, msg))
            }
            .await;
            match res {
                Ok((config, state, flavors, downloads, msg)) => {
                    let _ = tx.send(BgEvent::StateReloaded {
                        config,
                        state,
                        flavors,
                        downloads,
                        toast: Some((msg, false)),
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgEvent::Toast(format!("Install failed: {e}"), true));
                }
            }
            ctx.request_repaint();
        });
    }

    fn spawn_changelog(&mut self, addon: InstalledAddon, ctx: egui::Context) {
        let title = format!("{} — Changelog", addon.name);
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            let body = match WoWForgeEngine::load() {
                Ok(engine) => engine.fetch_changelog(&addon).await,
                Err(e) => format!("Failed to load changelog: {e}"),
            };
            let _ = tx.send(BgEvent::ChangelogLoaded { title, body });
            ctx.request_repaint();
        });
    }

    fn spawn_load_versions(&mut self, flavor: Flavor, addon: InstalledAddon, ctx: egui::Context) {
        let addon_id = addon.id.clone();
        let addon_name = addon.name.clone();
        self.busy_label = Some(format!("Loading versions for {addon_name}…"));
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            let res = async {
                let engine = WoWForgeEngine::load()?;
                engine.list_addon_versions(flavor, &addon).await
            }
            .await
            .map_err(|e| e.to_string());
            let _ = tx.send(BgEvent::VersionsLoaded {
                flavor,
                addon_id,
                addon_name,
                res,
            });
            ctx.request_repaint();
        });
    }

    fn spawn_install_version(
        &mut self,
        flavor: Flavor,
        addon_id: String,
        entry: AddonVersionEntry,
        pin_manual: bool,
        ctx: egui::Context,
    ) {
        self.busy_label = Some(format!("Installing {}…", entry.version));
        self.versions_modal = None;
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            let res = async {
                let mut engine = WoWForgeEngine::load()?;
                let msg = engine
                    .install_addon_version(flavor, &addon_id, &entry, pin_manual)
                    .await?;
                let flavors = engine.detected_flavors();
                let downloads = engine.scan_downloads(flavor);
                Ok::<_, anyhow::Error>((engine.config, engine.state, flavors, downloads, msg))
            }
            .await;
            match res {
                Ok((config, state, flavors, downloads, msg)) => {
                    let _ = tx.send(BgEvent::StateReloaded {
                        config,
                        state,
                        flavors,
                        downloads,
                        toast: Some((msg, false)),
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgEvent::Toast(format!("Version install failed: {e}"), true));
                }
            }
            ctx.request_repaint();
        });
    }

    fn spawn_test_cf_key(&mut self, ctx: egui::Context) {
        let key = self.config.curseforge_api_key.trim().to_string();
        let tx = self.tx.clone();
        self.busy_label = Some("Testing CurseForge API key…".into());
        self.rt.spawn(async move {
            let client = reqwest::Client::builder()
                .user_agent(format!("wowforge/{}", self_update::CURRENT_VERSION))
                .timeout(std::time::Duration::from_secs(15))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new());
            let cf = CurseForgeClient::new(&client, &key);
            let res = cf
                .test_key()
                .await
                .map(|_| "CurseForge API key verified and saved!".to_string())
                .map_err(|e| e.to_string());
            let _ = tx.send(BgEvent::KeyTested(res));
            ctx.request_repaint();
        });
    }

    fn spawn_check_app_update(&mut self, ctx: egui::Context, manual: bool) {
        if manual {
            self.busy_label = Some("Checking GitHub for WoWForge updates…".into());
        }
        let token = self.config.github_token.clone();
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            let client = reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(15))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new());
            let res = self_update::check_app_update(&client, &token)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(BgEvent::AppUpdateChecked { res, manual });
            ctx.request_repaint();
        });
    }

    fn spawn_install_app_update(&mut self, info: AppReleaseInfo, ctx: egui::Context) {
        self.busy_label = Some(format!(
            "Downloading & verifying WoWForge v{}…",
            info.latest_version
        ));
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            let client = reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(120))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new());
            let ui_bin = if cfg!(target_os = "windows") {
                "wowforge-ui.exe"
            } else {
                "wowforge-ui"
            };
            let res = self_update::download_and_install_update(&client, &info, ui_bin)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(BgEvent::AppUpdateInstalled(res));
            ctx.request_repaint();
        });
    }

    fn save_config_and_state(&mut self) {
        if let Err(e) = self.config.save() {
            self.set_toast(format!("Failed to save config: {e}"), true);
            return;
        }
        if let Err(e) = Config::save_state(&self.state) {
            self.set_toast(format!("Failed to save state: {e}"), true);
        }
    }

    fn spawn_refresh_downloads(&self, ctx: egui::Context) {
        let dir = self.config.effective_downloads_dir();
        let all_flavors = self.state.flavors.clone();
        let active_flavor = self.active_flavor;
        let tx = self.tx.clone();
        self.rt.spawn_blocking(move || {
            let zips = wowforge_core::installer::scan_downloads_for_addon_zips(
                &dir,
                &all_flavors,
                active_flavor,
            );
            let _ = tx.send(BgEvent::DownloadsRefreshed(zips));
            ctx.request_repaint();
        });
    }

    fn spawn_install_local_zip(
        &mut self,
        flavor: Flavor,
        path: PathBuf,
        target_id: Option<String>,
        delete_if_configured: bool,
        ctx: egui::Context,
    ) {
        let delete_after = delete_if_configured && self.config.delete_zip_after_install;
        self.busy_label = Some(format!(
            "Installing {} into {}…",
            path.file_name().unwrap_or_default().to_string_lossy(),
            flavor.label()
        ));
        let tx = self.tx.clone();
        self.rt.spawn_blocking(move || {
            let res = WoWForgeEngine::load().and_then(|mut engine| {
                let msg = engine.install_local_zip(flavor, &path, target_id.as_deref())?;
                let deleted_note = if delete_after && std::fs::remove_file(&path).is_ok() {
                    " (removed zip from Downloads)"
                } else {
                    ""
                };
                let flavors = engine.detected_flavors();
                let downloads = engine.scan_downloads(flavor);
                Ok((
                    engine.config,
                    engine.state,
                    flavors,
                    downloads,
                    format!("[{}] {msg}{deleted_note}", flavor.label()),
                ))
            });
            match res {
                Ok((config, state, flavors, downloads, msg)) => {
                    let _ = tx.send(BgEvent::StateReloaded {
                        config,
                        state,
                        flavors,
                        downloads,
                        toast: Some((msg, false)),
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgEvent::Toast(format!("Zip install failed: {e}"), true));
                }
            }
            ctx.request_repaint();
        });
    }

    fn spawn_rescan_disk(&mut self, ctx: egui::Context, show_toast: bool) {
        if show_toast {
            self.busy_label = Some("Scanning AddOns folders on disk…".into());
        }
        let active_flavor = self.active_flavor;
        let tx = self.tx.clone();
        self.rt.spawn_blocking(move || {
            let res = WoWForgeEngine::load().map(|mut engine| {
                let detected = engine.detected_flavors();
                for d in &detected {
                    let _ = engine.scan_flavor(d.flavor);
                }
                let downloads = engine.scan_downloads(active_flavor);
                (engine.config, engine.state, detected, downloads)
            });
            match res {
                Ok((config, state, flavors, downloads)) => {
                    let _ = tx.send(BgEvent::StateReloaded {
                        config,
                        state,
                        flavors,
                        downloads,
                        toast: if show_toast {
                            Some(("Re-scanned AddOns folders on disk".into(), false))
                        } else {
                            None
                        },
                    });
                }
                Err(e) if show_toast => {
                    let _ = tx.send(BgEvent::Toast(format!("Scan failed: {e}"), true));
                }
                Err(_) => {}
            }
            ctx.request_repaint();
        });
    }

    fn spawn_import_cf(&mut self, ctx: egui::Context) {
        self.busy_label = Some("Importing tracked addons from CurseForge App…".into());
        let active_flavor = self.active_flavor;
        let tx = self.tx.clone();
        self.rt.spawn_blocking(move || {
            let res = WoWForgeEngine::load().and_then(|mut engine| {
                let n = engine.import_curseforge_instances()?;
                let flavors = engine.detected_flavors();
                let downloads = engine.scan_downloads(active_flavor);
                Ok((engine.config, engine.state, flavors, downloads, n))
            });
            match res {
                Ok((config, state, flavors, downloads, n)) => {
                    let _ = tx.send(BgEvent::StateReloaded {
                        config,
                        state,
                        flavors,
                        downloads,
                        toast: Some((
                            format!("Imported/merged {n} addons from CurseForge App"),
                            false,
                        )),
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgEvent::Toast(format!("Import failed: {e}"), true));
                }
            }
            ctx.request_repaint();
        });
    }

    fn spawn_backup_wtf(&mut self, flavor: Flavor, ctx: egui::Context) {
        self.busy_label = Some(format!("Backing up {} WTF/ folder…", flavor.label()));
        let tx = self.tx.clone();
        self.rt.spawn_blocking(move || {
            let res = WoWForgeEngine::load().and_then(|e| e.backup_wtf(flavor));
            let backups = installer::list_wtf_backups();
            let toast = match res {
                Ok(path) => (format!("Saved WTF backup: {}", path.display()), false),
                Err(e) => (format!("Backup failed: {e}"), true),
            };
            let _ = tx.send(BgEvent::WtfBackupsLoaded {
                backups,
                toast: Some(toast),
            });
            ctx.request_repaint();
        });
    }

    fn spawn_restore_wtf(&mut self, flavor: Flavor, backup_zip: PathBuf, ctx: egui::Context) {
        self.busy_label = Some(format!("Restoring {} WTF/ backup…", flavor.label()));
        let tx = self.tx.clone();
        self.rt.spawn_blocking(move || {
            let res = WoWForgeEngine::load().and_then(|e| e.restore_wtf(flavor, &backup_zip));
            let backups = installer::list_wtf_backups();
            let toast = match res {
                Ok(safety) => {
                    let extra = safety
                        .map(|s| {
                            format!(
                                " (safety backup: {})",
                                s.file_name().unwrap_or_default().to_string_lossy()
                            )
                        })
                        .unwrap_or_default();
                    (format!("Restored {} WTF/{extra}", flavor.label()), false)
                }
                Err(e) => (format!("Restore failed: {e}"), true),
            };
            let _ = tx.send(BgEvent::WtfBackupsLoaded {
                backups,
                toast: Some(toast),
            });
            ctx.request_repaint();
        });
    }

    fn spawn_scan_orphans(&mut self, flavor: Flavor, ctx: egui::Context) {
        self.busy_label = Some(format!("Scanning {} SavedVariables…", flavor.label()));
        let tx = self.tx.clone();
        self.rt.spawn_blocking(move || {
            let orphans = WoWForgeEngine::load()
                .map(|e| e.scan_orphaned_saved_variables(flavor))
                .unwrap_or_default();
            let _ = tx.send(BgEvent::OrphansScanned { flavor, orphans });
            ctx.request_repaint();
        });
    }

    fn spawn_clean_orphans(&mut self, flavor: Flavor, paths: Vec<PathBuf>, ctx: egui::Context) {
        self.busy_label = Some(format!(
            "Backing up {} WTF/ & cleaning {} SavedVariables file(s)…",
            flavor.label(),
            paths.len()
        ));
        let tx = self.tx.clone();
        self.rt.spawn_blocking(move || {
            match WoWForgeEngine::load()
                .and_then(|e| e.clean_orphaned_saved_variables(flavor, &paths))
            {
                Ok((removed, backup)) => {
                    let backups = installer::list_wtf_backups();
                    let removed_paths: HashSet<PathBuf> = paths.into_iter().collect();
                    let _ = tx.send(BgEvent::OrphansCleaned {
                        removed_paths,
                        backups,
                        toast: (
                            format!(
                                "Cleaned {removed} SavedVariables file(s) (backed up to {})",
                                backup.file_name().unwrap_or_default().to_string_lossy()
                            ),
                            false,
                        ),
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgEvent::Toast(format!("Cleanup failed: {e}"), true));
                }
            }
            ctx.request_repaint();
        });
    }

    fn spawn_remove_addons(&mut self, flavor: Flavor, ids: Vec<String>, ctx: egui::Context) {
        if ids.is_empty() {
            return;
        }
        self.busy_label = Some(if ids.len() == 1 {
            "Removing addon…".into()
        } else {
            format!("Removing {} addons…", ids.len())
        });
        let tx = self.tx.clone();
        self.rt.spawn_blocking(move || {
            let res = WoWForgeEngine::load().map(|mut engine| {
                let mut removed = 0usize;
                let mut last_msg = String::new();
                for id in &ids {
                    if let Ok(m) = engine.remove_addon(flavor, id) {
                        removed += 1;
                        last_msg = m;
                    }
                }
                let flavors = engine.detected_flavors();
                let downloads = engine.scan_downloads(flavor);
                let msg = if ids.len() == 1 && removed == 1 {
                    last_msg
                } else {
                    format!("Removed {removed} addon(s) (SavedVariables untouched)")
                };
                (engine.config, engine.state, flavors, downloads, msg)
            });
            match res {
                Ok((config, state, flavors, downloads, msg)) => {
                    let _ = tx.send(BgEvent::StateReloaded {
                        config,
                        state,
                        flavors,
                        downloads,
                        toast: Some((msg, false)),
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgEvent::Toast(format!("Remove failed: {e}"), true));
                }
            }
            ctx.request_repaint();
        });
    }

    fn spawn_ensure_tray_on_launch(&self, auto_start: bool, ctx: egui::Context) {
        let tx = self.tx.clone();
        self.rt.spawn_blocking(move || {
            let mut running = is_tray_service_active();
            if !running && auto_start {
                toggle_tray_service(false);
                std::thread::sleep(std::time::Duration::from_millis(250));
                running = is_tray_service_active();
            }
            let _ = tx.send(BgEvent::TrayStatus(running));
            ctx.request_repaint();
        });
    }

    fn spawn_refresh_tray_status(&self, ctx: egui::Context) {
        let tx = self.tx.clone();
        self.rt.spawn_blocking(move || {
            let running = is_tray_service_active();
            let _ = tx.send(BgEvent::TrayStatus(running));
            ctx.request_repaint();
        });
    }

    fn spawn_toggle_tray_service(&mut self, currently_running: bool, ctx: egui::Context) {
        self.busy_label = Some(if currently_running {
            "Stopping tray service…".into()
        } else {
            "Starting tray service…".into()
        });
        let tx = self.tx.clone();
        self.rt.spawn_blocking(move || {
            toggle_tray_service(currently_running);
            let running = is_tray_service_active();
            let _ = tx.send(BgEvent::TrayStatus(running));
            let _ = tx.send(BgEvent::Toast(
                if running {
                    "WoWForge tray service is running".into()
                } else {
                    "WoWForge tray service stopped".into()
                },
                false,
            ));
            ctx.request_repaint();
        });
    }

    fn zip_matches_flavor(&self, z: &LocalZipCandidate, flavor: Flavor) -> bool {
        if z.matched_flavor == Some(flavor) {
            return true;
        }
        if z.matched_flavor.is_some() {
            // Matched an installed addon in a DIFFERENT flavor — only also show in `flavor`
            // if the zip explicitly declares support for `flavor` too.
            return z.supported_flavors.contains(&flavor);
        }
        if !z.supported_flavors.is_empty() {
            return z.supported_flavors.contains(&flavor);
        }
        true
    }

    fn poll_bg_events(&mut self, ctx: &egui::Context) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                BgEvent::StateReloaded {
                    config,
                    state,
                    flavors,
                    downloads,
                    toast,
                } => {
                    self.config = config;
                    self.state = state;
                    self.flavors = flavors;
                    self.download_zips = downloads;
                    self.busy_label = None;
                    if let Some((msg, is_err)) = toast {
                        self.set_toast(msg, is_err);
                    }
                }
                BgEvent::SearchResults(res) => {
                    self.searching = false;
                    match res {
                        Ok(list) => self.browse_results = list,
                        Err(e) => self.set_toast(format!("Search error: {e}"), true),
                    }
                }
                BgEvent::CategoriesLoaded(cats) => {
                    self.browse_categories = cats;
                }
                BgEvent::FundingLoaded {
                    flavor,
                    addon_id,
                    links,
                } => {
                    if let Some(list) = self.state.flavors.get_mut(&flavor) {
                        if let Some(a) = list.iter_mut().find(|a| a.id == addon_id) {
                            a.funding_links = links;
                        }
                    }
                }
                BgEvent::ChangelogLoaded { title, body } => {
                    self.changelog_modal = Some((title, body));
                }
                BgEvent::VersionsLoaded {
                    flavor,
                    addon_id,
                    addon_name,
                    res,
                } => {
                    self.busy_label = None;
                    match res {
                        Ok(list) if list.is_empty() => {
                            self.set_toast(
                                format!(
                                    "No version history available for {addon_name} (requires CurseForge key or linked GitHub repo)"
                                ),
                                true,
                            );
                        }
                        Ok(list) => {
                            self.versions_modal = Some((flavor, addon_id, addon_name, list));
                        }
                        Err(e) => {
                            self.set_toast(format!("Failed to load versions: {e}"), true);
                        }
                    }
                }
                BgEvent::KeyTested(res) => {
                    self.busy_label = None;
                    match res {
                        Ok(msg) => {
                            let _ = self.config.save();
                            self.set_toast(msg, false);
                        }
                        Err(e) => self.set_toast(e, true),
                    }
                }
                BgEvent::AppUpdateChecked { res, manual } => {
                    if manual {
                        self.busy_label = None;
                    }
                    match res {
                        Ok(info) => {
                            let newer = info.is_newer;
                            let ver = info.latest_version.clone();
                            self.app_update = Some(info);
                            if newer {
                                self.app_update_dismissed = false;
                                if manual {
                                    self.set_toast(format!("WoWForge v{ver} is available!"), false);
                                }
                            } else if manual {
                                self.set_toast(
                                    format!("WoWForge v{} is up to date", self_update::CURRENT_VERSION),
                                    false,
                                );
                            }
                        }
                        Err(e) => {
                            if manual {
                                self.set_toast(format!("App update check failed: {e}"), true);
                            }
                        }
                    }
                }
                BgEvent::AppUpdateInstalled(res) => {
                    self.busy_label = None;
                    match res {
                        Ok(exe_path) => {
                            if let Err(e) = self_update::spawn_relaunched(&exe_path) {
                                self.set_toast(
                                    format!("Updated! Please reopen WoWForge manually ({e})"),
                                    false,
                                );
                            } else {
                                uri_handler::clear_ui_alive();
                                std::process::exit(0);
                            }
                        }
                        Err(e) => self.set_toast(format!("Self-update failed: {e}"), true),
                    }
                }
                BgEvent::UriResolved(res) => {
                    self.busy_label = None;
                    match res {
                        Ok(resolved) => {
                            let target = resolved.recommended_flavor;
                            self.uri_install_modal = Some((resolved, target));
                        }
                        Err(e) => self.set_toast(e, true),
                    }
                }
                BgEvent::IncomingUri(raw) => {
                    self.handle_incoming_uri(&raw, ctx.clone());
                }
                BgEvent::DownloadsRefreshed(zips) => {
                    self.download_zips = zips;
                }
                BgEvent::WtfBackupsLoaded { backups, toast } => {
                    self.busy_label = None;
                    self.wtf_backups = backups;
                    if let Some((msg, is_err)) = toast {
                        self.set_toast(msg, is_err);
                    }
                }
                BgEvent::OrphansScanned { flavor, orphans } => {
                    self.busy_label = None;
                    let empty = orphans.is_empty();
                    self.orphaned_svs = orphans;
                    self.selected_orphans.clear();
                    self.orphans_scanned_flavor = Some(flavor);
                    if empty {
                        self.set_toast(
                            format!("No orphaned SavedVariables found in {}", flavor.label()),
                            false,
                        );
                    }
                }
                BgEvent::OrphansCleaned {
                    removed_paths,
                    backups,
                    toast,
                } => {
                    self.busy_label = None;
                    self.wtf_backups = backups;
                    self.orphaned_svs
                        .retain(|o| !removed_paths.contains(&o.path));
                    self.selected_orphans.clear();
                    self.set_toast(toast.0, toast.1);
                }
                BgEvent::TrayStatus(running) => {
                    self.tray_running = running;
                }
                BgEvent::Toast(msg, is_err) => {
                    self.busy_label = None;
                    self.set_toast(msg, is_err);
                }
            }
        }
        if let Some((_, _, t)) = &self.toast {
            if t.elapsed().as_secs() >= 6 {
                self.toast = None;
            }
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .filter(|p| {
                    p.extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.eq_ignore_ascii_case("zip"))
                        .unwrap_or(false)
                })
                .collect()
        });
        for path in dropped {
            self.spawn_install_local_zip(self.active_flavor, path, None, false, ctx.clone());
        }
    }
}

impl eframe::App for WoWForgeApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_bg_events(ctx);
        self.handle_dropped_files(ctx);

        // Only request timed repaints while animating a spinner or expiring a toast.
        // Keeping idle repaints at 0 prevents Wayland/NVIDIA EGL swap-buffer stalls on Hyprland.
        if self.busy_label.is_some() || self.searching {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        } else if let Some((_, _, t)) = &self.toast {
            let rem = std::time::Duration::from_secs(6).saturating_sub(t.elapsed());
            ctx.request_repaint_after(rem.max(std::time::Duration::from_millis(250)));
        }

        let p = self.pal();

        // Left navigation sidebar
        egui::SidePanel::left("sidebar")
            .resizable(false)
            .exact_width(214.0)
            .frame(
                egui::Frame::new()
                    .fill(p.bg_sidebar)
                    .stroke(Stroke::new(1.0_f32, p.stroke_subtle))
                    .inner_margin(Margin::same(14)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    paint_brand_mark(ui, p);
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("WoWForge")
                                .size(16.5)
                                .strong()
                                .color(p.text_primary),
                        );
                        ui.label(
                            RichText::new(format!(
                                "Addon Manager · v{}",
                                self_update::CURRENT_VERSION
                            ))
                            .size(11.0)
                            .color(p.text_muted),
                        );
                    });
                });

                ui.add_space(18.0);

                let total_updates = self.total_updates_count();
                if nav_item(
                    ui,
                    p,
                    "My Addons",
                    Some(total_updates),
                    self.active_tab == Tab::Addons,
                    0,
                )
                .clicked()
                {
                    self.active_tab = Tab::Addons;
                }
                if nav_item(
                    ui,
                    p,
                    "Browse & Install",
                    None,
                    self.active_tab == Tab::Browse,
                    1,
                )
                .clicked()
                {
                    self.active_tab = Tab::Browse;
                    if !self.browse_initialized {
                        self.browse_initialized = true;
                        if !self.config.curseforge_api_key.trim().is_empty() {
                            self.spawn_load_categories(ctx.clone());
                            if self.browse_results.is_empty() {
                                self.spawn_search(ctx.clone());
                            }
                        }
                    }
                }
                let dl_count = self
                    .download_zips
                    .iter()
                    .filter(|z| !z.already_installed && self.zip_matches_flavor(z, self.active_flavor))
                    .count();
                if nav_item(
                    ui,
                    p,
                    "Downloads",
                    if dl_count > 0 { Some(dl_count) } else { None },
                    self.active_tab == Tab::Downloads,
                    2,
                )
                .clicked()
                {
                    self.active_tab = Tab::Downloads;
                    self.spawn_refresh_downloads(ctx.clone());
                }
                if nav_item(ui, p, "Settings", None, self.active_tab == Tab::Settings, 3).clicked()
                {
                    self.active_tab = Tab::Settings;
                    self.spawn_refresh_tray_status(ctx.clone());
                    self.uri_handler_registered = uri_handler::is_curseforge_uri_registered();
                    self.wtf_backups = installer::list_wtf_backups();
                }

                let spacer = (ui.available_height() - 122.0).max(16.0);
                ui.add_space(spacer);

                // Quick dark-palette switcher dots right above status card
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Theme").size(11.0).color(p.text_muted));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        for &choice in DarkPalette::ALL.iter().rev() {
                            let c = choice.colors();
                            let selected = self.active_palette == choice;
                            let (r, resp) =
                                ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::click());
                            ui.painter().circle_filled(r.center(), 6.0, c.primary);
                            if selected {
                                ui.painter().circle_stroke(
                                    r.center(),
                                    7.5,
                                    Stroke::new(1.5_f32, p.text_primary),
                                );
                            }
                            if resp.on_hover_text(choice.label()).clicked() {
                                self.set_palette(choice, ctx);
                            }
                        }
                    });
                });
                ui.add_space(6.0);

                // Compact status card at bottom of sidebar
                egui::Frame::new()
                    .fill(p.bg_card)
                    .stroke(Stroke::new(1.0_f32, p.stroke_subtle))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let cf_ok = !self.config.curseforge_api_key.trim().is_empty();
                        ui.horizontal(|ui| {
                            let col = if cf_ok { p.success } else { p.warning };
                            let (dot_r, _) =
                                ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                            ui.painter().circle_filled(dot_r.center(), 4.0, col);
                            ui.label(
                                RichText::new(if cf_ok {
                                    "CurseForge API Active"
                                } else {
                                    "CF Key Not Set"
                                })
                                .size(11.5)
                                .strong()
                                .color(if cf_ok { p.text_primary } else { p.warning }),
                            );
                        });
                        ui.add_space(4.0);
                        let total_addons: usize = self
                            .flavors
                            .iter()
                            .map(|d| {
                                self.state
                                    .flavors
                                    .get(&d.flavor)
                                    .map(|v| v.len())
                                    .unwrap_or(0)
                            })
                            .sum();
                        ui.label(
                            RichText::new(format!(
                                "{} flavor(s) · {} addons",
                                self.flavors.len(),
                                total_addons
                            ))
                            .size(11.0)
                            .color(p.text_muted),
                        );
                        if let Some(ts) = self.state.last_check {
                            ui.label(
                                RichText::new(format!(
                                    "Checked {}",
                                    ts.with_timezone(&chrono::Local).format("%H:%M")
                                ))
                                .size(10.5)
                                .color(p.text_muted),
                            );
                        }
                    });
            });

        let p = self.pal();

        // Main content area
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.bg_base).inner_margin(Margin::same(18)))
            .show(ctx, |ui| {
                // Self-update banner whenever a newer WoWForge release exists on GitHub
                if !self.app_update_dismissed {
                    if let Some(info) = self.app_update.clone().filter(|i| i.is_newer) {
                        let busy = self.busy_label.is_some();
                        egui::Frame::new()
                            .fill(p.primary_bg)
                            .stroke(Stroke::new(1.0_f32, p.primary))
                            .corner_radius(CornerRadius::same(13))
                            .inner_margin(Margin::symmetric(14, 9))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "WoWForge v{} is available (running v{})",
                                            info.latest_version, info.current_version
                                        ))
                                        .size(12.5)
                                        .strong()
                                        .color(p.text_primary),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if tinted_pill_button(
                                            ui,
                                            p,
                                            "Later",
                                            p.text_secondary,
                                            p.bg_card,
                                            true,
                                        )
                                        .clicked()
                                        {
                                            self.app_update_dismissed = true;
                                        }
                                        if info.asset_url.is_some() {
                                            if pill_button(
                                                ui,
                                                p,
                                                "Update & Relaunch",
                                                true,
                                                !busy,
                                            )
                                            .clicked()
                                            {
                                                self.spawn_install_app_update(
                                                    info.clone(),
                                                    ctx.clone(),
                                                );
                                            }
                                        } else if tinted_pill_button(
                                            ui,
                                            p,
                                            "Open Release ↗",
                                            p.primary,
                                            p.bg_card,
                                            true,
                                        )
                                        .clicked()
                                        {
                                            let _ = open::that(&info.html_url);
                                        }
                                        if !info.release_notes.trim().is_empty()
                                            && tinted_pill_button(
                                                ui,
                                                p,
                                                "Notes",
                                                p.text_secondary,
                                                p.bg_card,
                                                true,
                                            )
                                            .clicked()
                                        {
                                            self.changelog_modal = Some((
                                                format!("WoWForge v{} Release Notes", info.latest_version),
                                                info.release_notes.clone(),
                                            ));
                                        }
                                    });
                                });
                            });
                        ui.add_space(10.0);
                    }
                }

                if let Some(ref busy) = self.busy_label {
                    egui::Frame::new()
                        .fill(p.primary_bg)
                        .stroke(Stroke::new(1.0_f32, p.primary))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(RichText::new(busy).color(p.text_primary).strong());
                            });
                        });
                    ui.add_space(10.0);
                } else if let Some((ref msg, is_err, _)) = self.toast {
                    let (fg, bg) = if is_err {
                        (p.danger, p.danger_bg)
                    } else {
                        (p.success, p.success_bg)
                    };
                    egui::Frame::new()
                        .fill(bg)
                        .stroke(Stroke::new(1.0_f32, fg))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(msg).color(fg).strong());
                            });
                        });
                    ui.add_space(10.0);
                }

                match self.active_tab {
                    Tab::Addons => self.render_addons_tab(ui, ctx),
                    Tab::Browse => self.render_browse_tab(ui, ctx),
                    Tab::Downloads => self.render_downloads_tab(ui, ctx),
                    Tab::Settings => self.render_settings_tab(ui, ctx),
                }
            });

        // Floating Changelog Modal
        if let Some((title, body)) = self.changelog_modal.clone() {
            let mut open = true;
            egui::Window::new(title)
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_size(Vec2::new(560.0, 380.0))
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        ui.label(RichText::new(&body).size(12.5).color(p.text_primary));
                    });
                });
            if !open {
                self.changelog_modal = None;
            }
        }

        // Floating Version History / Rollback Modal
        if let Some((ver_flavor, addon_id, addon_name, versions)) = self.versions_modal.clone() {
            let mut open = true;
            let mut install_ver: Option<AddonVersionEntry> = None;
            let busy = self.busy_label.is_some();

            egui::Window::new(format!("{addon_name} — Version History ({})", ver_flavor.label()))
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_size(Vec2::new(660.0, 440.0))
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        capsule_toggle(ui, p, &mut self.pin_on_rollback);
                        ui.label(
                            RichText::new(
                                "Set addon to Manual Only after installing a specific version (prevents auto-update overwrite)",
                            )
                            .size(12.0)
                            .color(p.text_secondary),
                        );
                    });
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(8.0);

                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for v in &versions {
                                compact_card_frame(p).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.vertical(|ui| {
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new(&v.version)
                                                        .size(13.5)
                                                        .strong()
                                                        .color(p.text_primary),
                                                );
                                                let (ch_fg, ch_bg) = match v.channel {
                                                    ReleaseChannel::Stable => (p.success, p.success_bg),
                                                    ReleaseChannel::Beta => (p.warning, p.warning_bg),
                                                    ReleaseChannel::Alpha => (p.danger, p.danger_bg),
                                                };
                                                pill_badge(ui, v.channel.label(), ch_fg, ch_bg);
                                                pill_badge(
                                                    ui,
                                                    v.provider.label(),
                                                    p.secondary,
                                                    p.secondary_bg,
                                                );
                                            });
                                            let date = v
                                                .published_at
                                                .map(|d| d.format("%Y-%m-%d").to_string())
                                                .unwrap_or_else(|| "Unknown date".into());
                                            ui.label(
                                                RichText::new(format!("{date}  ·  {}", v.file_name))
                                                    .size(11.5)
                                                    .color(p.text_muted),
                                            );
                                        });

                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            if v.is_installed {
                                                status_pill(
                                                    ui,
                                                    "Installed",
                                                    p.success,
                                                    p.success_bg,
                                                );
                                            } else if v.download_url.is_some() {
                                                if pill_button(ui, p, "Install", true, !busy)
                                                    .clicked()
                                                {
                                                    install_ver = Some(v.clone());
                                                }
                                            } else if let Some(ref url) = v.manual_download_url {
                                                if tinted_pill_button(
                                                    ui,
                                                    p,
                                                    "Download ↗",
                                                    p.warning,
                                                    p.warning_bg,
                                                    true,
                                                )
                                                .clicked()
                                                {
                                                    let _ = open::that(url);
                                                    self.set_toast(
                                                        "Opened historical release page — install the downloaded .zip from the Downloads tab",
                                                        false,
                                                    );
                                                }
                                            }
                                        });
                                    });
                                });
                                ui.add_space(5.0);
                            }
                        });
                });

            if !open {
                self.versions_modal = None;
            }
            if let Some(entry) = install_ver {
                self.spawn_install_version(
                    ver_flavor,
                    addon_id,
                    entry,
                    self.pin_on_rollback,
                    ctx.clone(),
                );
            }
        }

        // Floating `curseforge://` Browser Install Modal
        if let Some((resolved, mut target_flavor)) = self.uri_install_modal.clone() {
            let mut open = true;
            let mut close_modal = false;
            let mut confirm_install = false;
            let busy = self.busy_label.is_some();

            egui::Window::new("Install from CurseForge Link")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_size(Vec2::new(520.0, 280.0))
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(&resolved.item.name)
                                .size(16.0)
                                .strong()
                                .color(p.text_primary),
                        );
                        if resolved.via_github_fallback {
                            pill_badge(ui, "GitHub Fallback", p.primary, p.primary_bg);
                        } else {
                            pill_badge(ui, "CurseForge", p.secondary, p.secondary_bg);
                        }
                    });
                    if !resolved.item.author.is_empty() {
                        ui.label(
                            RichText::new(format!("by {}", resolved.item.author))
                                .size(12.0)
                                .color(p.text_muted),
                        );
                    }
                    if !resolved.item.summary.is_empty() {
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(&resolved.item.summary)
                                .size(12.5)
                                .color(p.text_secondary),
                        );
                    }
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(format!(
                            "Version: {}  ·  File: {}",
                            resolved.version_label,
                            resolved.file_name.as_deref().unwrap_or("—")
                        ))
                        .size(12.0)
                        .color(p.text_secondary),
                    );
                    if !resolved.supported_flavors.is_empty() {
                        let fl_names: Vec<&str> = resolved
                            .supported_flavors
                            .iter()
                            .map(|f| f.label())
                            .collect();
                        ui.label(
                            RichText::new(format!("Supported flavors: {}", fl_names.join(", ")))
                                .size(11.5)
                                .color(p.text_muted),
                        );
                    }

                    ui.add_space(10.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new("Install into:")
                                .size(12.5)
                                .strong()
                                .color(p.text_primary),
                        );
                        let flavor_choices: Vec<Flavor> = if self.flavors.is_empty() {
                            vec![target_flavor]
                        } else {
                            self.flavors.iter().map(|d| d.flavor).collect()
                        };
                        for fl in flavor_choices {
                            let sel = target_flavor == fl;
                            if tinted_pill_button(
                                ui,
                                p,
                                fl.label(),
                                if sel { p.primary } else { p.text_secondary },
                                if sel { p.primary_bg } else { p.bg_card_alt },
                                true,
                            )
                            .clicked()
                            {
                                target_flavor = fl;
                            }
                        }
                    });

                    ui.add_space(14.0);
                    ui.separator();
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if resolved.item.direct_download_url.is_some() {
                                if pill_button(
                                    ui,
                                    p,
                                    &format!("Install into {}", target_flavor.label()),
                                    true,
                                    !busy,
                                )
                                .clicked()
                                {
                                    confirm_install = true;
                                }
                            } else if let Some(ref url) = resolved.item.website_url {
                                if tinted_pill_button(
                                    ui,
                                    p,
                                    "Open CurseForge Page ↗",
                                    p.warning,
                                    p.warning_bg,
                                    true,
                                )
                                .clicked()
                                {
                                    let _ = open::that(url);
                                    close_modal = true;
                                }
                            }
                            if pill_button(ui, p, "Cancel", false, true).clicked() {
                                close_modal = true;
                            }
                        });
                    });
                });

            if confirm_install {
                self.active_flavor = target_flavor;
                self.spawn_install_search(resolved.item, ctx.clone());
                self.uri_install_modal = None;
            } else if !open || close_modal {
                self.uri_install_modal = None;
            } else {
                self.uri_install_modal = Some((resolved, target_flavor));
            }
        }

        // Floating Patch-Version Mismatch Guard Modal
        if let Some((m_flavor, inst_ver, all_ids, safe_ids, mismatched)) =
            self.mismatch_modal.clone()
        {
            let mut open = true;
            let mut action: Option<u8> = None; // 1=skip, 2=update_all, 3=ignore_ver, 4=cancel

            egui::Window::new("WoW Patch Version Mismatch")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_size(Vec2::new(500.0, 260.0))
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.label(
                        RichText::new(format!(
                            "{} update(s) target a newer WoW patch than your installed {} client ({}).",
                            mismatched.len(),
                            m_flavor.label(),
                            inst_ver
                        ))
                        .size(13.0)
                        .strong()
                        .color(p.warning),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "Updating early during patch week can break addons until your WoW client updates.",
                        )
                        .size(12.0)
                        .color(p.text_muted),
                    );
                    ui.add_space(8.0);
                    egui::ScrollArea::vertical()
                        .max_height(150.0)
                        .show(ui, |ui| {
                            for (name, target) in &mismatched {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(name)
                                            .size(12.5)
                                            .strong()
                                            .color(p.text_primary),
                                    );
                                    pill_badge(
                                        ui,
                                        &format!("Targets WoW {target}"),
                                        p.warning,
                                        p.warning_bg,
                                    );
                                });
                            }
                        });
                    ui.add_space(12.0);
                    ui.separator();
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if tinted_pill_button(
                            ui,
                            p,
                            &format!("Ignore for WoW {inst_ver}"),
                            p.text_secondary,
                            p.bg_card_alt,
                            true,
                        )
                        .clicked()
                        {
                            action = Some(3);
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if pill_button(ui, p, "Update Anyway", true, true).clicked() {
                                action = Some(2);
                            }
                            if !safe_ids.is_empty()
                                && tinted_pill_button(
                                    ui,
                                    p,
                                    &format!("Skip Mismatched ({})", safe_ids.len()),
                                    p.primary,
                                    p.primary_bg,
                                    true,
                                )
                                .clicked()
                            {
                                action = Some(1);
                            }
                            if pill_button(ui, p, "Cancel", false, true).clicked() {
                                action = Some(4);
                            }
                        });
                    });
                });

            if !open || action == Some(4) {
                self.mismatch_modal = None;
            } else if action == Some(1) {
                self.mismatch_modal = None;
                self.spawn_update_addons(m_flavor, safe_ids, ctx.clone());
            } else if action == Some(2) {
                self.mismatch_modal = None;
                self.spawn_update_addons(m_flavor, all_ids, ctx.clone());
            } else if action == Some(3) {
                self.config
                    .ignored_mismatch_versions
                    .insert(m_flavor, inst_ver);
                self.save_config_and_state();
                self.mismatch_modal = None;
                self.spawn_update_addons(m_flavor, all_ids, ctx.clone());
            }
        }
    }
}

impl WoWForgeApp {
    fn render_flavor_switcher(&mut self, ui: &mut egui::Ui) {
        let p = self.pal();
        egui::Frame::new()
            .fill(p.bg_card)
            .stroke(Stroke::new(1.0_f32, p.stroke_subtle))
            .corner_radius(CornerRadius::same(99))
            .inner_margin(Margin::symmetric(4, 3))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let list = self.flavors.clone();
                    for d in list {
                        let count = self
                            .state
                            .flavors
                            .get(&d.flavor)
                            .map(|v| v.len())
                            .unwrap_or(0);
                        let upd = self.updates_count_for(d.flavor);
                        let selected = self.active_flavor == d.flavor;
                        let label = if upd > 0 {
                            format!("{} ({}) · {} new", d.flavor.label(), count, upd)
                        } else {
                            format!("{} ({})", d.flavor.label(), count)
                        };
                        let resp = ui.add(
                            egui::Button::new(
                                RichText::new(label)
                                    .size(12.5)
                                    .strong()
                                    .color(if selected {
                                        p.primary_ink
                                    } else {
                                        p.text_secondary
                                    }),
                            )
                            .fill(if selected {
                                p.primary_solid
                            } else {
                                Color32::TRANSPARENT
                            })
                            .stroke(if selected {
                                Stroke::new(1.0_f32, p.primary)
                            } else {
                                Stroke::NONE
                            })
                            .corner_radius(CornerRadius::same(99))
                            .min_size(Vec2::new(0.0, 26.0)),
                        );
                        if resp.clicked() {
                            self.active_flavor = d.flavor;
                            self.expanded_addon = None;
                            self.selected_addons.clear();
                            self.confirm_bulk_remove = false;
                            self.spawn_refresh_downloads(ui.ctx().clone());
                        }
                    }
                });
            });
    }

    fn render_addons_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let p = self.pal();
        let busy = self.busy_label.is_some();

        ui.horizontal(|ui| {
            self.render_flavor_switcher(ui);
            if let Some(gv) = self.current_game_version(self.active_flavor) {
                let short_ver: String = gv.split('.').take(3).collect::<Vec<_>>().join(".");
                pill_badge(ui, &format!("WoW {short_ver}"), p.text_secondary, p.bg_card);
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let direct_ids: Vec<String> = self
                    .current_addons()
                    .iter()
                    .filter(|a| {
                        a.has_update()
                            && a.latest_update
                                .as_ref()
                                .and_then(|u| u.download_url.as_ref())
                                .is_some()
                    })
                    .map(|a| a.id.clone())
                    .collect();

                let total_direct = self.total_direct_updates_count();
                if self.flavors.len() > 1 && total_direct > direct_ids.len() {
                    if tinted_pill_button(
                        ui,
                        p,
                        &format!("Update All Flavors ({total_direct})"),
                        p.primary,
                        p.primary_bg,
                        !busy,
                    )
                    .clicked()
                    {
                        self.spawn_update_all_flavors(ctx.clone());
                    }
                }

                let upd_label = if direct_ids.is_empty() {
                    "Update All".to_string()
                } else {
                    format!("Update All ({})", direct_ids.len())
                };
                if pill_button(ui, p, &upd_label, true, !busy && !direct_ids.is_empty()).clicked() {
                    self.request_update_addons(self.active_flavor, direct_ids, ctx.clone());
                }
                if pill_button(ui, p, "Check Updates", false, !busy).clicked() {
                    self.spawn_check_updates(self.active_flavor, ctx.clone());
                }
                if self.flavors.len() > 1
                    && pill_button(ui, p, "Check All", false, !busy).clicked()
                {
                    self.spawn_check_all_flavors(ctx.clone());
                }
            });
        });

        let provider_warnings = resilience::global_provider_health().active_warnings();
        if !provider_warnings.is_empty() {
            ui.add_space(6.0);
            egui::Frame::new()
                .fill(p.warning_bg)
                .stroke(Stroke::new(1.0_f32, p.warning))
                .corner_radius(CornerRadius::same(11))
                .inner_margin(Margin::symmetric(12, 7))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(format!("Provider notice: {}", provider_warnings.join(" · ")))
                            .size(11.5)
                            .color(p.warning),
                    );
                });
        }

        ui.add_space(10.0);

        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.search_installed)
                    .hint_text("Filter installed addons…")
                    .desired_width(250.0)
                    .margin(Margin::symmetric(12, 7)),
            );

            ui.add_space(6.0);
            for (filt, label) in [
                (AddonFilter::All, "All"),
                (AddonFilter::Updates, "Updates"),
                (AddonFilter::ManualOnly, "Manual Only"),
                (AddonFilter::Fallback, "GitHub Fallback"),
                (AddonFilter::BrowserOnly, "CF Opt-Out"),
                (AddonFilter::Ignored, "Ignored"),
            ] {
                let active = self.addon_filter == filt;
                let resp = ui.add(
                    egui::Button::new(
                        RichText::new(label)
                            .size(11.5)
                            .strong()
                            .color(if active { p.primary } else { p.text_secondary }),
                    )
                    .fill(if active { p.primary_bg } else { p.bg_card })
                    .stroke(Stroke::new(
                        1.0_f32,
                        if active { p.primary } else { p.stroke_subtle },
                    ))
                    .corner_radius(CornerRadius::same(99))
                    .min_size(Vec2::new(0.0, 26.0)),
                );
                if resp.clicked() {
                    self.addon_filter = filt;
                }
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if tinted_pill_button(
                    ui,
                    p,
                    &format!("Sort: {}", self.addon_sort.label()),
                    p.text_secondary,
                    p.bg_card,
                    true,
                )
                .on_hover_text("Click to cycle sort order")
                .clicked()
                {
                    self.addon_sort = self.addon_sort.next();
                }
            });
        });

        ui.add_space(10.0);

        let query_lc = self.search_installed.trim().to_ascii_lowercase();
        let mut addons: Vec<InstalledAddon> = self
            .current_addons()
            .iter()
            .filter(|a| {
                let text_ok = query_lc.is_empty()
                    || a.name.to_ascii_lowercase().contains(&query_lc)
                    || a.author.to_ascii_lowercase().contains(&query_lc)
                    || a.primary_folder.to_ascii_lowercase().contains(&query_lc);
                let filt_ok = match self.addon_filter {
                    AddonFilter::All => true,
                    AddonFilter::Updates => a.has_update(),
                    AddonFilter::ManualOnly => a.auto_update_disabled,
                    AddonFilter::Fallback => a
                        .latest_update
                        .as_ref()
                        .map(|u| u.via_fallback)
                        .unwrap_or(false)
                        || (a.allow_cf_distribution == Some(false) && a.github_repo.is_some()),
                    AddonFilter::BrowserOnly => a.allow_cf_distribution == Some(false),
                    AddonFilter::Ignored => a.ignored,
                };
                text_ok && filt_ok
            })
            .cloned()
            .collect();

        addons.sort_by(|a, b| match self.addon_sort {
            AddonSort::UpdatesFirst => b
                .has_update()
                .cmp(&a.has_update())
                .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase())),
            AddonSort::NameAsc => a
                .name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase()),
            AddonSort::RecentlyUpdated => b
                .installed_at
                .cmp(&a.installed_at)
                .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase())),
            AddonSort::Source => a
                .provider
                .label()
                .cmp(b.provider.label())
                .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase())),
        });

        if addons.is_empty() {
            card_frame(p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    ui.add_space(20.0);
                    ui.label(
                        RichText::new("No matching addons in this view.")
                            .size(14.0)
                            .color(p.text_secondary),
                    );
                    ui.add_space(20.0);
                });
            });
            return;
        }

        // Multi-select bulk actions bar (appears whenever >= 1 addon is checked)
        if !self.selected_addons.is_empty() {
            let sel_count = self.selected_addons.len();
            let mut bulk_ignore: Option<bool> = None;
            let mut bulk_auto: Option<bool> = None;
            let mut bulk_channel: Option<ReleaseChannel> = None;
            let mut bulk_remove = false;
            let mut bulk_clear = false;
            let mut bulk_select_all = false;

            egui::Frame::new()
                .fill(p.bg_card_alt)
                .stroke(Stroke::new(1.0_f32, p.primary))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        pill_badge(
                            ui,
                            &format!("{sel_count} selected"),
                            p.primary,
                            p.primary_bg,
                        );
                        if tinted_pill_button(ui, p, "Select Visible", p.text_secondary, p.bg_card, true)
                            .clicked()
                        {
                            bulk_select_all = true;
                        }
                        if tinted_pill_button(ui, p, "Ignore", p.text_secondary, p.bg_card, true)
                            .clicked()
                        {
                            bulk_ignore = Some(true);
                        }
                        if tinted_pill_button(ui, p, "Resume", p.text_secondary, p.bg_card, true)
                            .clicked()
                        {
                            bulk_ignore = Some(false);
                        }
                        if tinted_pill_button(ui, p, "Auto On", p.success, p.success_bg, true)
                            .clicked()
                        {
                            bulk_auto = Some(true);
                        }
                        if tinted_pill_button(ui, p, "Manual Only", p.warning, p.warning_bg, true)
                            .clicked()
                        {
                            bulk_auto = Some(false);
                        }
                        for ch in [ReleaseChannel::Stable, ReleaseChannel::Beta, ReleaseChannel::Alpha] {
                            if tinted_pill_button(ui, p, ch.label(), p.secondary, p.secondary_bg, true)
                                .clicked()
                            {
                                bulk_channel = Some(ch);
                            }
                        }
                        if tinted_pill_button(
                            ui,
                            p,
                            if self.confirm_bulk_remove {
                                "Confirm Remove Selected"
                            } else {
                                "Remove Selected"
                            },
                            p.danger,
                            p.danger_bg,
                            true,
                        )
                        .clicked()
                        {
                            if self.confirm_bulk_remove {
                                bulk_remove = true;
                                self.confirm_bulk_remove = false;
                            } else {
                                self.confirm_bulk_remove = true;
                            }
                        }
                        if tinted_pill_button(ui, p, "Clear", p.text_muted, p.bg_card, true)
                            .clicked()
                        {
                            bulk_clear = true;
                        }
                    });
                });
            ui.add_space(8.0);

            if bulk_select_all {
                for a in &addons {
                    if !a.externally_managed {
                        self.selected_addons.insert(a.id.clone());
                    }
                }
            }
            if let Some(ig) = bulk_ignore {
                let ids = self.selected_addons.clone();
                if let Some(list) = self.state.flavors.get_mut(&self.active_flavor) {
                    for a in list.iter_mut() {
                        if ids.contains(&a.id) && !a.externally_managed {
                            a.ignored = ig;
                        }
                    }
                }
                self.save_config_and_state();
                self.set_toast(
                    format!(
                        "{} {} addon(s)",
                        if ig { "Ignored" } else { "Resumed" },
                        ids.len()
                    ),
                    false,
                );
            }
            if let Some(auto_on) = bulk_auto {
                let ids = self.selected_addons.clone();
                if let Some(list) = self.state.flavors.get_mut(&self.active_flavor) {
                    for a in list.iter_mut() {
                        if ids.contains(&a.id) && !a.externally_managed {
                            a.auto_update_disabled = !auto_on;
                        }
                    }
                }
                self.save_config_and_state();
                self.set_toast(
                    format!(
                        "Set {} addon(s) to {}",
                        ids.len(),
                        if auto_on { "Auto-Update On" } else { "Manual Only" }
                    ),
                    false,
                );
            }
            if let Some(ch) = bulk_channel {
                let ids = self.selected_addons.clone();
                if let Some(list) = self.state.flavors.get_mut(&self.active_flavor) {
                    for a in list.iter_mut() {
                        if ids.contains(&a.id) && !a.externally_managed {
                            a.channel = ch;
                        }
                    }
                }
                self.save_config_and_state();
                self.set_toast(
                    format!("Switched {} addon(s) to {} channel", ids.len(), ch.label()),
                    false,
                );
            }
            if bulk_remove {
                let ids: Vec<String> = self.selected_addons.iter().cloned().collect();
                self.selected_addons.clear();
                self.expanded_addon = None;
                self.spawn_remove_addons(self.active_flavor, ids, ctx.clone());
            }
            if bulk_clear {
                self.selected_addons.clear();
                self.confirm_bulk_remove = false;
            }
        }

        // Precompute installed folder names (lowercase) for missing-dependency checks
        let installed_folders_lc: HashSet<String> = self
            .current_addons()
            .iter()
            .flat_map(|a| a.folders.iter().map(|f| f.to_ascii_lowercase()))
            .collect();
        let installed_game_ver = self
            .current_game_version(self.active_flavor)
            .map(str::to_string);
        let warn_mismatch = self.mismatch_guard_active(self.active_flavor);
        let active_addons_dir = self.current_addons_dir(self.active_flavor);

        let mut do_update: Option<String> = None;
        let mut do_reinstall: Option<String> = None;
        let mut do_switch_provider: Option<(String, ProviderKind)> = None;
        let mut do_changelog: Option<InstalledAddon> = None;
        let mut do_versions: Option<InstalledAddon> = None;
        let mut do_set_channel: Option<(String, ReleaseChannel)> = None;
        let mut do_toggle_ignore: Option<String> = None;
        let mut do_toggle_auto: Option<String> = None;
        let mut do_save_github: Option<(String, String)> = None;
        let mut do_remove: Option<String> = None;
        let mut do_open_url: Option<(String, bool)> = None;
        let mut do_open_folder: Option<PathBuf> = None;
        let mut do_fetch_funding: Option<String> = None;

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for addon in &addons {
                    let missing_deps = addon.missing_required_deps(&installed_folders_lc);
                    let has_mismatch = warn_mismatch
                        && addon.has_game_version_mismatch(installed_game_ver.as_deref());

                    compact_card_frame(p).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            if !addon.externally_managed {
                                let mut checked = self.selected_addons.contains(&addon.id);
                                if ui.checkbox(&mut checked, "").changed() {
                                    if checked {
                                        self.selected_addons.insert(addon.id.clone());
                                    } else {
                                        self.selected_addons.remove(&addon.id);
                                    }
                                    self.confirm_bulk_remove = false;
                                }
                            }

                            ui.vertical(|ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new(&addon.name)
                                            .size(14.0)
                                            .strong()
                                            .color(if addon.ignored {
                                                p.text_muted
                                            } else {
                                                p.text_primary
                                            }),
                                    );

                                    let (p_label, p_fg, p_bg) = match addon
                                        .latest_update
                                        .as_ref()
                                        .map(|u| (u.provider, u.via_fallback))
                                    {
                                        Some((ProviderKind::GitHub, true)) => {
                                            ("GitHub Fallback", p.primary, p.primary_bg)
                                        }
                                        Some((ProviderKind::WoWInterface, true)) => {
                                            ("WoWI Fallback", p.teal, p.teal_bg)
                                        }
                                        _ => match addon.provider {
                                            ProviderKind::CurseForge => {
                                                ("CurseForge", p.secondary, p.secondary_bg)
                                            }
                                            ProviderKind::GitHub => {
                                                ("GitHub", p.primary, p.primary_bg)
                                            }
                                            ProviderKind::WoWInterface => {
                                                ("WoWI", p.teal, p.teal_bg)
                                            }
                                            ProviderKind::TukUI => {
                                                ("TukUI", p.secondary, p.secondary_bg)
                                            }
                                            ProviderKind::RaiderIO => {
                                                ("Raider.IO Client", p.teal, p.teal_bg)
                                            }
                                            ProviderKind::Local => {
                                                ("Local", p.text_secondary, p.bg_card_alt)
                                            }
                                        },
                                    };
                                    pill_badge(ui, p_label, p_fg, p_bg);

                                    if addon.externally_managed {
                                        pill_badge(ui, "External", p.text_muted, p.bg_card_alt);
                                    } else if addon.ignored {
                                        pill_badge(ui, "Ignored", p.text_muted, p.bg_card_alt);
                                    } else {
                                        if addon.auto_update_disabled {
                                            pill_badge(
                                                ui,
                                                "Manual Only",
                                                p.text_secondary,
                                                p.bg_card_alt,
                                            );
                                        }
                                        if has_mismatch {
                                            let target = addon
                                                .latest_update
                                                .as_ref()
                                                .and_then(|u| u.target_game_version.as_deref())
                                                .unwrap_or("newer");
                                            pill_badge(
                                                ui,
                                                &format!("Patch {target}"),
                                                p.warning,
                                                p.warning_bg,
                                            );
                                        }
                                        if addon.allow_cf_distribution == Some(false)
                                            && addon
                                                .latest_update
                                                .as_ref()
                                                .and_then(|u| u.download_url.as_ref())
                                                .is_none()
                                        {
                                            pill_badge(ui, "CF Opt-Out", p.warning, p.warning_bg);
                                        }
                                    }

                                    if !missing_deps.is_empty() {
                                        let dep_label = if missing_deps.len() == 1 {
                                            format!("Missing Dep: {}", missing_deps[0])
                                        } else {
                                            format!("{} Missing Deps", missing_deps.len())
                                        };
                                        pill_badge(ui, &dep_label, p.danger, p.danger_bg);
                                    }
                                });

                                ui.horizontal(|ui| {
                                    let ver = if addon.version.is_empty() {
                                        "—"
                                    } else {
                                        &addon.version
                                    };
                                    ui.label(
                                        RichText::new(format!(
                                            "{}  ·  {} folder{}",
                                            if addon.author.is_empty() {
                                                "Unknown author"
                                            } else {
                                                &addon.author
                                            },
                                            addon.folders.len(),
                                            if addon.folders.len() == 1 { "" } else { "s" }
                                        ))
                                        .size(11.5)
                                        .color(p.text_muted),
                                    );
                                    ui.label(RichText::new("·").color(p.text_muted));
                                    ui.label(
                                        RichText::new(ver).size(11.5).color(p.text_secondary),
                                    );
                                    if let Some(ref u) = addon.latest_update {
                                        if u.is_newer {
                                            ui.label(
                                                RichText::new(format!("-> {}", u.latest_version))
                                                    .size(11.5)
                                                    .strong()
                                                    .color(p.warning),
                                            );
                                        }
                                    }
                                });
                            });

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let is_expanded =
                                    self.expanded_addon.as_deref() == Some(addon.id.as_str());
                                if tinted_pill_button(
                                    ui,
                                    p,
                                    if is_expanded { "Close" } else { "Options" },
                                    p.text_secondary,
                                    p.bg_card_alt,
                                    true,
                                )
                                .clicked()
                                {
                                    if is_expanded {
                                        self.expanded_addon = None;
                                        self.confirm_remove_id = None;
                                    } else {
                                        self.expanded_addon = Some(addon.id.clone());
                                        self.github_edit_buf =
                                            addon.github_repo.clone().unwrap_or_default();
                                        self.confirm_remove_id = None;
                                        if addon.funding_links.is_empty()
                                            && addon.github_repo.is_some()
                                        {
                                            do_fetch_funding = Some(addon.id.clone());
                                        }
                                    }
                                }

                                if addon.latest_update.is_some() {
                                    if tinted_pill_button(
                                        ui,
                                        p,
                                        "Notes",
                                        p.text_secondary,
                                        p.bg_card_alt,
                                        true,
                                    )
                                    .clicked()
                                    {
                                        do_changelog = Some(addon.clone());
                                    }
                                }

                                if addon.has_update() {
                                    if let Some(ref u) = addon.latest_update {
                                        if u.download_url.is_some() {
                                            if pill_button(ui, p, "Update", true, !busy).clicked() {
                                                do_update = Some(addon.id.clone());
                                            }
                                        } else if let Some(ref url) = u.manual_download_url {
                                            if tinted_pill_button(
                                                ui,
                                                p,
                                                "Download ↗",
                                                p.warning,
                                                p.warning_bg,
                                                true,
                                            )
                                            .clicked()
                                            {
                                                do_open_url = Some((url.clone(), true));
                                            }
                                        }
                                    }
                                } else if addon.latest_update.is_some() && !addon.ignored {
                                    status_pill(ui, "Up to date", p.success, p.success_bg);
                                }
                            });
                        });

                        if self.expanded_addon.as_deref() == Some(addon.id.as_str()) {
                            ui.add_space(8.0);
                            ui.separator();
                            ui.add_space(6.0);

                            if !addon.notes.is_empty() {
                                ui.label(
                                    RichText::new(&addon.notes)
                                        .size(12.0)
                                        .color(p.text_secondary),
                                );
                                ui.add_space(6.0);
                            }

                            if !addon.required_deps.is_empty() {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new("Required Dependencies:")
                                            .size(12.0)
                                            .color(p.text_muted),
                                    );
                                    for dep in &addon.required_deps {
                                        let is_missing = missing_deps
                                            .iter()
                                            .any(|m| m.eq_ignore_ascii_case(dep));
                                        let (fg, bg) = if is_missing {
                                            (p.danger, p.danger_bg)
                                        } else {
                                            (p.success, p.success_bg)
                                        };
                                        let lbl = if is_missing {
                                            format!("{dep} (missing)")
                                        } else {
                                            dep.clone()
                                        };
                                        pill_badge(ui, &lbl, fg, bg);
                                    }
                                });
                                ui.add_space(6.0);
                            }

                            if !addon.externally_managed {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new("Release Channel:")
                                            .size(12.0)
                                            .color(p.text_muted),
                                    );
                                    for ch in [
                                        ReleaseChannel::Stable,
                                        ReleaseChannel::Beta,
                                        ReleaseChannel::Alpha,
                                    ] {
                                        let sel = addon.channel == ch;
                                        if tinted_pill_button(
                                            ui,
                                            p,
                                            ch.label(),
                                            if sel { p.primary } else { p.text_secondary },
                                            if sel { p.primary_bg } else { p.bg_card_alt },
                                            true,
                                        )
                                        .clicked()
                                        {
                                            do_set_channel = Some((addon.id.clone(), ch));
                                        }
                                    }

                                    let avail_providers = addon.available_providers();
                                    if avail_providers.len() > 1 {
                                        ui.add_space(10.0);
                                        ui.label(
                                            RichText::new("Provider:")
                                                .size(12.0)
                                                .color(p.text_muted),
                                        );
                                        for prov in avail_providers {
                                            let sel = addon.provider == prov;
                                            if tinted_pill_button(
                                                ui,
                                                p,
                                                prov.label(),
                                                if sel { p.teal } else { p.text_secondary },
                                                if sel { p.teal_bg } else { p.bg_card_alt },
                                                true,
                                            )
                                            .clicked()
                                                && !sel
                                            {
                                                do_switch_provider =
                                                    Some((addon.id.clone(), prov));
                                            }
                                        }
                                    }

                                    ui.add_space(10.0);
                                    ui.label(
                                        RichText::new("GitHub Repo:")
                                            .size(12.0)
                                            .color(p.text_muted),
                                    );
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.github_edit_buf)
                                            .hint_text("owner/repo")
                                            .desired_width(175.0),
                                    );
                                    if tinted_pill_button(
                                        ui,
                                        p,
                                        "Link",
                                        p.primary,
                                        p.primary_bg,
                                        true,
                                    )
                                    .clicked()
                                    {
                                        do_save_github = Some((
                                            addon.id.clone(),
                                            self.github_edit_buf.clone(),
                                        ));
                                    }
                                });
                                ui.add_space(6.0);
                            }

                            // Folder quick-open row + Support Author funding links
                            ui.horizontal_wrapped(|ui| {
                                if let Some(ref base_dir) = active_addons_dir {
                                    if addon.folders.len() <= 1 {
                                        if tinted_pill_button(
                                            ui,
                                            p,
                                            "Open Folder ↗",
                                            p.text_secondary,
                                            p.bg_card_alt,
                                            true,
                                        )
                                        .clicked()
                                        {
                                            do_open_folder =
                                                Some(base_dir.join(&addon.primary_folder));
                                        }
                                    } else {
                                        ui.label(
                                            RichText::new("Folders:")
                                                .size(12.0)
                                                .color(p.text_muted),
                                        );
                                        for folder in addon.folders.iter().take(6) {
                                            if tinted_pill_button(
                                                ui,
                                                p,
                                                &format!("{folder} ↗"),
                                                p.text_secondary,
                                                p.bg_card_alt,
                                                true,
                                            )
                                            .clicked()
                                            {
                                                do_open_folder = Some(base_dir.join(folder));
                                            }
                                        }
                                        if addon.folders.len() > 6 {
                                            ui.label(
                                                RichText::new(format!(
                                                    "+{} more",
                                                    addon.folders.len() - 6
                                                ))
                                                .size(11.5)
                                                .color(p.text_muted),
                                            );
                                        }
                                    }
                                }

                                if !addon.funding_links.is_empty() {
                                    ui.add_space(8.0);
                                    ui.label(
                                        RichText::new("Support Author:")
                                            .size(12.0)
                                            .color(p.text_muted),
                                    );
                                    for fl in &addon.funding_links {
                                        if tinted_pill_button(
                                            ui,
                                            p,
                                            &format!("{} ↗", fl.platform),
                                            p.success,
                                            p.success_bg,
                                            true,
                                        )
                                        .clicked()
                                        {
                                            do_open_url = Some((fl.url.clone(), false));
                                        }
                                    }
                                }
                            });

                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                if !addon.externally_managed {
                                    let mut auto_on = !addon.auto_update_disabled;
                                    if capsule_toggle(ui, p, &mut auto_on).changed() {
                                        do_toggle_auto = Some(addon.id.clone());
                                    }
                                    ui.label(
                                        RichText::new(if auto_on {
                                            "Auto-Update: On"
                                        } else {
                                            "Auto-Update: Off (Manual Only)"
                                        })
                                        .size(12.0)
                                        .color(if auto_on {
                                            p.text_primary
                                        } else {
                                            p.warning
                                        }),
                                    );

                                    ui.add_space(10.0);
                                    if tinted_pill_button(
                                        ui,
                                        p,
                                        "Reinstall",
                                        p.teal,
                                        p.teal_bg,
                                        !busy && addon.provider != ProviderKind::Local,
                                    )
                                    .clicked()
                                    {
                                        do_reinstall = Some(addon.id.clone());
                                    }

                                    if tinted_pill_button(
                                        ui,
                                        p,
                                        "Versions",
                                        p.primary,
                                        p.primary_bg,
                                        !busy,
                                    )
                                    .clicked()
                                    {
                                        do_versions = Some(addon.clone());
                                    }

                                    if tinted_pill_button(
                                        ui,
                                        p,
                                        if addon.ignored {
                                            "Resume Updates"
                                        } else {
                                            "Ignore Updates"
                                        },
                                        p.text_secondary,
                                        p.bg_card_alt,
                                        true,
                                    )
                                    .clicked()
                                    {
                                        do_toggle_ignore = Some(addon.id.clone());
                                    }
                                }

                                if let Some(ref web) = addon.website_url {
                                    if tinted_pill_button(
                                        ui,
                                        p,
                                        "Open Page ↗",
                                        p.secondary,
                                        p.secondary_bg,
                                        true,
                                    )
                                    .clicked()
                                    {
                                        do_open_url = Some((web.clone(), false));
                                    }
                                }

                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let confirming =
                                        self.confirm_remove_id.as_deref() == Some(addon.id.as_str());
                                    if tinted_pill_button(
                                        ui,
                                        p,
                                        if confirming {
                                            "Confirm Remove"
                                        } else {
                                            "Remove Addon"
                                        },
                                        p.danger,
                                        p.danger_bg,
                                        true,
                                    )
                                    .clicked()
                                    {
                                        if confirming {
                                            do_remove = Some(addon.id.clone());
                                            self.confirm_remove_id = None;
                                        } else {
                                            self.confirm_remove_id = Some(addon.id.clone());
                                        }
                                    }
                                });
                            });
                        }
                    });
                    ui.add_space(6.0);
                }
            });

        if let Some(id) = do_update {
            self.request_update_addons(self.active_flavor, vec![id], ctx.clone());
        }
        if let Some(id) = do_reinstall {
            self.spawn_reinstall_addon(self.active_flavor, id, ctx.clone());
        }
        if let Some((id, next_prov)) = do_switch_provider {
            match WoWForgeEngine::load()
                .and_then(|mut e| e.switch_addon_provider(self.active_flavor, &id, next_prov))
            {
                Ok(msg) => {
                    if let Some(list) = self.state.flavors.get_mut(&self.active_flavor) {
                        if let Some(a) = list.iter_mut().find(|a| a.id == id) {
                            a.provider = next_prov;
                            a.latest_update = None;
                        }
                    }
                    self.set_toast(msg, false);
                }
                Err(e) => self.set_toast(format!("Switch provider failed: {e}"), true),
            }
        }
        if let Some(id) = do_fetch_funding {
            self.spawn_fetch_funding(self.active_flavor, id, ctx.clone());
        }
        if let Some(folder_path) = do_open_folder {
            if let Err(e) = open::that(&folder_path) {
                self.set_toast(format!("Failed to open {}: {e}", folder_path.display()), true);
            }
        }
        if let Some(addon) = do_changelog {
            self.spawn_changelog(addon, ctx.clone());
        }
        if let Some(addon) = do_versions {
            self.spawn_load_versions(self.active_flavor, addon, ctx.clone());
        }
        if let Some((id, ch)) = do_set_channel {
            if let Some(list) = self.state.flavors.get_mut(&self.active_flavor) {
                if let Some(a) = list.iter_mut().find(|a| a.id == id) {
                    a.channel = ch;
                }
            }
            self.save_config_and_state();
        }
        if let Some(id) = do_toggle_ignore {
            if let Some(list) = self.state.flavors.get_mut(&self.active_flavor) {
                if let Some(a) = list.iter_mut().find(|a| a.id == id) {
                    a.ignored = !a.ignored;
                }
            }
            self.save_config_and_state();
        }
        if let Some(id) = do_toggle_auto {
            let mut toast_msg = None;
            if let Some(list) = self.state.flavors.get_mut(&self.active_flavor) {
                if let Some(a) = list.iter_mut().find(|a| a.id == id) {
                    a.auto_update_disabled = !a.auto_update_disabled;
                    toast_msg = Some(format!(
                        "{}: auto-update {}",
                        a.name,
                        if a.auto_update_disabled {
                            "turned OFF (Manual Only)"
                        } else {
                            "turned ON"
                        }
                    ));
                }
            }
            self.save_config_and_state();
            if let Some(m) = toast_msg {
                self.set_toast(m, false);
            }
        }
        if let Some((id, repo)) = do_save_github {
            let trimmed = repo.trim().to_string();
            let parsed = if trimmed.is_empty() {
                None
            } else if trimmed.contains("github.com/") {
                wowforge_core::providers::extract_github_repo(&trimmed)
            } else {
                Some(trimmed)
            };
            if let Some(list) = self.state.flavors.get_mut(&self.active_flavor) {
                if let Some(a) = list.iter_mut().find(|a| a.id == id) {
                    a.github_repo = parsed.clone();
                }
            }
            self.save_config_and_state();
            self.set_toast(
                match parsed {
                    Some(r) => format!("Linked GitHub repo {r} — click Check Updates to fetch"),
                    None => "Cleared GitHub repo link".into(),
                },
                false,
            );
        }
        if let Some(id) = do_remove {
            self.expanded_addon = None;
            self.spawn_remove_addons(self.active_flavor, vec![id], ctx.clone());
        }
        if let Some((url, is_dl)) = do_open_url {
            let _ = open::that(&url);
            if is_dl {
                self.set_toast(
                    "Opened CurseForge download page — once saved to Downloads, open the Downloads tab to install!",
                    false,
                );
            }
        }
    }

    fn render_browse_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let p = self.pal();
        ui.horizontal(|ui| {
            self.render_flavor_switcher(ui);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("Installing into {}", self.active_flavor.label()))
                        .size(12.0)
                        .color(p.text_muted),
                );
            });
        });

        ui.add_space(10.0);

        if self.config.curseforge_api_key.trim().is_empty() {
            egui::Frame::new()
                .fill(p.warning_bg)
                .stroke(Stroke::new(1.0_f32, p.warning))
                .corner_radius(CornerRadius::same(13))
                .inner_margin(Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let text_w = (ui.available_width() - 130.0).max(200.0);
                        ui.vertical(|ui| {
                            ui.set_max_width(text_w);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(
                                        "CurseForge API key not set yet — WoWInterface, TukUI, and direct GitHub owner/repo installs work right now. Paste a free key in Settings to unlock CurseForge lookups.",
                                    )
                                    .size(12.0)
                                    .color(p.warning),
                                )
                                .wrap(),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if tinted_pill_button(ui, p, "Open Settings", p.warning, p.bg_card, true)
                                .clicked()
                            {
                                self.active_tab = Tab::Settings;
                            }
                        });
                    });
                });
            ui.add_space(10.0);
        }

        let mut trigger_search = false;
        // Row 1: Search / direct URL input
        ui.horizontal(|ui| {
            let input_w = (ui.available_width() - 150.0).clamp(280.0, 620.0);
            let resp = ui.add(
                egui::TextEdit::singleline(&mut self.browse_query)
                    .hint_text("Search or paste URL (GitHub, WoWI, CF, curseforge://, .zip) or cf:<id>…")
                    .desired_width(input_w)
                    .margin(Margin::symmetric(12, 7)),
            );
            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                trigger_search = true;
            }
            if pill_button(
                ui,
                p,
                if self.browse_query.trim().is_empty() {
                    "Browse Popular"
                } else {
                    "Search"
                },
                true,
                !self.searching,
            )
            .clicked()
            {
                trigger_search = true;
            }
            if self.searching {
                ui.spinner();
            }
        });

        ui.add_space(8.0);

        // Row 2: Source filter pills + Category dropdown + Sort dropdown
        ui.horizontal(|ui| {
            for (src, label) in [
                (SearchSourceFilter::All, "All"),
                (SearchSourceFilter::CurseForge, "CurseForge"),
                (SearchSourceFilter::WoWInterface, "WoWI"),
                (SearchSourceFilter::TukUI, "TukUI"),
            ] {
                let sel = self.browse_source == src;
                if tinted_pill_button(
                    ui,
                    p,
                    label,
                    if sel { p.primary } else { p.text_secondary },
                    if sel { p.primary_bg } else { p.bg_card },
                    true,
                )
                .clicked()
                {
                    self.browse_source = src;
                    if matches!(src, SearchSourceFilter::WoWInterface | SearchSourceFilter::TukUI) {
                        self.browse_category_id = None;
                    }
                    trigger_search = true;
                }
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                // Sort dropdown
                egui::ComboBox::from_id_salt("browse_sort_combo")
                    .selected_text(format!("Sort: {}", self.browse_sort.label()))
                    .width(155.0)
                    .show_ui(ui, |ui| {
                        for sort_opt in [
                            BrowseSort::Popularity,
                            BrowseSort::TotalDownloads,
                            BrowseSort::LastUpdated,
                        ] {
                            if ui
                                .selectable_value(&mut self.browse_sort, sort_opt, sort_opt.label())
                                .changed()
                            {
                                trigger_search = true;
                            }
                        }
                    });

                // Category dropdown (CurseForge WoW addon categories)
                if !self.browse_categories.is_empty() {
                    ui.add_space(6.0);
                    let selected_cat_label = self
                        .browse_category_id
                        .and_then(|cid| {
                            self.browse_categories
                                .iter()
                                .find(|c| c.id == cid)
                                .map(|c| c.name.clone())
                        })
                        .unwrap_or_else(|| "All Categories".into());

                    let cats = self.browse_categories.clone();
                    egui::ComboBox::from_id_salt("browse_category_combo")
                        .selected_text(format!("Category: {selected_cat_label}"))
                        .width(210.0)
                        .height(320.0)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(self.browse_category_id.is_none(), "All Categories")
                                .clicked()
                            {
                                if self.browse_category_id.is_some() {
                                    self.browse_category_id = None;
                                    trigger_search = true;
                                }
                            }
                            ui.separator();
                            for cat in cats {
                                let is_sel = self.browse_category_id == Some(cat.id);
                                if ui.selectable_label(is_sel, &cat.name).clicked() {
                                    self.browse_category_id = Some(cat.id);
                                    self.browse_source = SearchSourceFilter::CurseForge;
                                    trigger_search = true;
                                }
                            }
                        });
                }
            });
        });

        if trigger_search {
            self.spawn_search(ctx.clone());
        }

        ui.add_space(12.0);

        let installed_ids: HashSet<String> = self
            .current_addons()
            .iter()
            .map(|a| a.id.clone())
            .collect();

        let results = self.browse_results.clone();
        if results.is_empty() {
            card_frame(p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    ui.add_space(28.0);
                    ui.label(
                        RichText::new("Search CurseForge, WoWInterface, TukUI — or paste any direct URL, cf:<id>, or GitHub owner/repo.")
                            .size(13.5)
                            .color(p.text_secondary),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new("Examples: cf:2382  ·  moody/dejunk  ·  https://github.com/BigWigsMods/BigWigs  ·  https://www.wowinterface.com/downloads/info12995  ·  https://.../addon.zip")
                            .size(11.5)
                            .color(p.text_muted),
                    );
                    ui.add_space(28.0);
                });
            });
            return;
        }

        let busy = self.busy_label.is_some();
        let mut to_install: Option<SearchResult> = None;

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for item in &results {
                    let already = installed_ids.contains(&item.external_id);
                    compact_card_frame(p).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(&item.name)
                                            .size(14.0)
                                            .strong()
                                            .color(p.text_primary),
                                    );
                                    let (fg, bg) = match item.provider {
                                        ProviderKind::CurseForge => (p.secondary, p.secondary_bg),
                                        ProviderKind::GitHub => (p.primary, p.primary_bg),
                                        ProviderKind::WoWInterface => (p.teal, p.teal_bg),
                                        ProviderKind::TukUI => (p.secondary, p.secondary_bg),
                                        ProviderKind::RaiderIO => (p.teal, p.teal_bg),
                                        ProviderKind::Local => (p.text_secondary, p.bg_card_alt),
                                    };
                                    pill_badge(ui, item.provider.label(), fg, bg);
                                    if !item.allow_distribution && item.github_repo.is_none() {
                                        pill_badge(ui, "CF Opt-Out", p.warning, p.warning_bg);
                                    }
                                    if !item.required_dependency_cf_ids.is_empty() {
                                        let n = item.required_dependency_cf_ids.len();
                                        pill_badge(
                                            ui,
                                            &format!(
                                                "+{n} req. dep{}",
                                                if n == 1 { "" } else { "s" }
                                            ),
                                            p.teal,
                                            p.teal_bg,
                                        );
                                    }
                                    if let Some(cat) = item.categories.first() {
                                        pill_badge(ui, cat, p.text_muted, p.bg_card_alt);
                                    }
                                });
                                ui.label(
                                    RichText::new(&item.summary)
                                        .size(12.0)
                                        .color(p.text_secondary),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "by {}  ·  {}  ·  {} downloads",
                                        item.author,
                                        item.latest_version,
                                        format_downloads(item.download_count)
                                    ))
                                    .size(11.0)
                                    .color(p.text_muted),
                                );
                            });

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if already {
                                    status_pill(ui, "Installed", p.success, p.success_bg);
                                } else if item.allow_distribution
                                    || item.github_repo.is_some()
                                    || item.provider != ProviderKind::CurseForge
                                {
                                    if pill_button(ui, p, "Install", true, !busy).clicked() {
                                        to_install = Some(item.clone());
                                    }
                                } else if let Some(ref web) = item.website_url {
                                    if tinted_pill_button(
                                        ui,
                                        p,
                                        "Open CF ↗",
                                        p.warning,
                                        p.warning_bg,
                                        true,
                                    )
                                    .clicked()
                                    {
                                        let _ = open::that(web);
                                    }
                                }
                            });
                        });
                    });
                    ui.add_space(6.0);
                }
            });

        if let Some(item) = to_install {
            self.spawn_install_search(item, ctx.clone());
        }
    }

    fn render_downloads_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let p = self.pal();
        ui.horizontal(|ui| {
            self.render_flavor_switcher(ui);
            ui.add_space(8.0);
            let only_sel = !self.show_all_downloads;
            if tinted_pill_button(
                ui,
                p,
                &format!("Matching {}", self.active_flavor.label()),
                if only_sel { p.primary } else { p.text_secondary },
                if only_sel { p.primary_bg } else { p.bg_card },
                true,
            )
            .clicked()
            {
                self.show_all_downloads = false;
            }
            if tinted_pill_button(
                ui,
                p,
                "All Flavors",
                if !only_sel { p.primary } else { p.text_secondary },
                if !only_sel { p.primary_bg } else { p.bg_card },
                true,
            )
            .clicked()
            {
                self.show_all_downloads = true;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if pill_button(ui, p, "Refresh Downloads", false, true).clicked() {
                    self.spawn_refresh_downloads(ctx.clone());
                }
            });
        });

        ui.add_space(10.0);

        card_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("Drop-In & CurseForge Opt-Out Installer")
                    .size(14.5)
                    .strong()
                    .color(p.text_primary),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new(format!(
                    "Drag and drop any WoW addon .zip onto this window, or install recent downloads detected in {}. Zips are automatically matched by .toc Interface version across all installed flavors.",
                    self.config.effective_downloads_dir().display(),
                ))
                .size(12.0)
                .color(p.text_secondary),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.manual_zip_path)
                        .hint_text("Path to Addon-1.2.3.zip")
                        .desired_width(420.0)
                        .margin(Margin::symmetric(10, 6)),
                );
                if pill_button(
                    ui,
                    p,
                    &format!("Install to {}", self.active_flavor.label()),
                    true,
                    !self.manual_zip_path.trim().is_empty(),
                )
                .clicked()
                {
                    let path = PathBuf::from(self.manual_zip_path.trim());
                    self.spawn_install_local_zip(self.active_flavor, path, None, false, ctx.clone());
                    self.manual_zip_path.clear();
                }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if capsule_toggle(ui, p, &mut self.config.delete_zip_after_install).changed() {
                    self.save_config_and_state();
                }
                ui.label(
                    RichText::new("Delete .zip from Downloads automatically after installing")
                        .size(12.0)
                        .color(p.text_secondary),
                );
            });
        });

        ui.add_space(12.0);

        let total_zips = self.download_zips.len();
        let zips: Vec<LocalZipCandidate> = self
            .download_zips
            .iter()
            .filter(|z| self.show_all_downloads || self.zip_matches_flavor(z, self.active_flavor))
            .cloned()
            .collect();

        if zips.is_empty() {
            card_frame(p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    ui.add_space(20.0);
                    let empty_msg = if total_zips > 0 && !self.show_all_downloads {
                        format!(
                            "No {} addon .zip files in Downloads ({total_zips} zip(s) for other flavors — switch flavor or click All Flavors).",
                            self.active_flavor.label()
                        )
                    } else {
                        "No WoW addon .zip files currently found in Downloads.".into()
                    };
                    ui.label(RichText::new(empty_msg).size(13.0).color(p.text_muted));
                    ui.add_space(20.0);
                });
            });
            return;
        }

        let mut install_req: Option<(Flavor, PathBuf, Option<String>)> = None;
        let mut delete_req: Option<PathBuf> = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for z in &zips {
                    let target_flavor = if z.supported_flavors.is_empty()
                        || z.supported_flavors.contains(&self.active_flavor)
                    {
                        if z.matched_flavor == Some(self.active_flavor) {
                            self.active_flavor
                        } else {
                            z.recommended_flavor.unwrap_or(self.active_flavor)
                        }
                    } else {
                        z.recommended_flavor.unwrap_or(self.active_flavor)
                    };

                    compact_card_frame(p).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(&z.file_name)
                                            .size(13.5)
                                            .strong()
                                            .color(p.text_primary),
                                    );
                                    for &fl in &z.supported_flavors {
                                        pill_badge(ui, fl.label(), p.secondary, p.secondary_bg);
                                    }
                                    if z.already_installed {
                                        pill_badge(
                                            ui,
                                            "Already Installed",
                                            p.success,
                                            p.success_bg,
                                        );
                                    } else if let Some(ref mname) = z.matched_addon_name {
                                        let m_fl = z
                                            .matched_flavor
                                            .map(|f| format!(" ({})", f.label()))
                                            .unwrap_or_default();
                                        pill_badge(
                                            ui,
                                            &format!("Matches: {mname}{m_fl}"),
                                            p.success,
                                            p.success_bg,
                                        );
                                    }
                                });
                                ui.label(
                                    RichText::new(format!(
                                        "Folders: {}  ·  {:.1} KB",
                                        z.detected_folders.join(", "),
                                        z.size_bytes as f64 / 1024.0
                                    ))
                                    .size(11.5)
                                    .color(p.text_muted),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if tinted_pill_button(
                                    ui,
                                    p,
                                    "Delete Zip",
                                    p.danger,
                                    p.danger_bg,
                                    true,
                                )
                                .clicked()
                                {
                                    delete_req = Some(z.path.clone());
                                }
                                let same_match = z.matched_flavor == Some(target_flavor);
                                let label = if z.already_installed {
                                    format!("Reinstall in {}", target_flavor.label())
                                } else if same_match && z.matched_addon_id.is_some() {
                                    format!("Update in {}", target_flavor.label())
                                } else {
                                    format!("Install to {}", target_flavor.label())
                                };
                                if pill_button(ui, p, &label, !z.already_installed, true).clicked()
                                {
                                    let aid = if same_match {
                                        z.matched_addon_id.clone()
                                    } else {
                                        None
                                    };
                                    install_req = Some((target_flavor, z.path.clone(), aid));
                                }
                            });
                        });
                    });
                    ui.add_space(6.0);
                }
            });

        if let Some((fl, path, target)) = install_req {
            self.spawn_install_local_zip(fl, path, target, true, ctx.clone());
        }
        if let Some(path) = delete_req {
            let fname = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            match std::fs::remove_file(&path) {
                Ok(()) => {
                    self.spawn_refresh_downloads(ctx.clone());
                    self.set_toast(format!("Deleted {fname} from Downloads"), false);
                }
                Err(e) => self.set_toast(format!("Failed to delete {fname}: {e}"), true),
            }
        }
    }

    fn render_settings_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let p = self.pal();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // 0. Appearance (Dark Mode Palettes)
                card_frame(p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Appearance")
                                .size(15.0)
                                .strong()
                                .color(p.text_primary),
                        );
                        pill_badge(ui, "Dark Mode", p.primary, p.primary_bg);
                    });
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "Pick your dark accent palette — applies immediately and saves automatically.",
                        )
                        .size(12.0)
                        .color(p.text_muted),
                    );
                    ui.add_space(10.0);

                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);
                        for &choice in DarkPalette::ALL {
                            let selected = self.active_palette == choice;
                            if palette_swatch_button(ui, p, choice, selected).clicked() {
                                self.set_palette(choice, ctx);
                            }
                        }
                    });
                });

                ui.add_space(12.0);

                // 1. API Keys & Providers
                card_frame(p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("API Keys & Fallback Providers")
                            .size(15.0)
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!(
                            "Keys are stored locally in {} and never leave your machine except to authenticate API requests.",
                            Config::config_path().display()
                        ))
                        .size(12.0)
                        .color(p.text_muted),
                    );
                    ui.add_space(10.0);

                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("CurseForge API Key:")
                                .size(12.5)
                                .color(p.text_secondary),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut self.config.curseforge_api_key)
                                .password(!self.show_cf_key)
                                .hint_text("Paste x-api-key from console.curseforge.com")
                                .desired_width(320.0)
                                .margin(Margin::symmetric(10, 6)),
                        );
                        if tinted_pill_button(
                            ui,
                            p,
                            if self.show_cf_key { "Hide" } else { "Show" },
                            p.text_secondary,
                            p.bg_card_alt,
                            true,
                        )
                        .clicked()
                        {
                            self.show_cf_key = !self.show_cf_key;
                        }
                        if pill_button(
                            ui,
                            p,
                            "Save & Test",
                            true,
                            self.busy_label.is_none()
                                && !self.config.curseforge_api_key.trim().is_empty(),
                        )
                        .clicked()
                        {
                            let _ = self.config.save();
                            self.spawn_test_cf_key(ctx.clone());
                        }
                        if tinted_pill_button(
                            ui,
                            p,
                            "Get Key ↗",
                            p.secondary,
                            p.secondary_bg,
                            true,
                        )
                        .clicked()
                        {
                            let _ = open::that("https://console.curseforge.com/");
                        }
                    });

                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("GitHub Token (opt.):")
                                .size(12.5)
                                .color(p.text_secondary),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut self.config.github_token)
                                .password(!self.show_gh_token)
                                .hint_text("Optional PAT (raises rate limit 60 -> 5000/hr)")
                                .desired_width(320.0)
                                .margin(Margin::symmetric(10, 6)),
                        );
                        if tinted_pill_button(
                            ui,
                            p,
                            if self.show_gh_token { "Hide" } else { "Show" },
                            p.text_secondary,
                            p.bg_card_alt,
                            true,
                        )
                        .clicked()
                        {
                            self.show_gh_token = !self.show_gh_token;
                        }
                        if pill_button(ui, p, "Save", false, true).clicked() {
                            self.save_config_and_state();
                            self.set_toast("Saved GitHub token", false);
                        }
                    });

                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if capsule_toggle(ui, p, &mut self.config.enable_fallback_sources).changed()
                        {
                            self.save_config_and_state();
                        }
                        ui.label(
                            RichText::new(
                                "Automatically resolve CurseForge opt-out addons via GitHub Releases & WoWInterface",
                            )
                            .size(12.5)
                            .color(p.text_primary),
                        );
                    });
                });

                ui.add_space(12.0);

                // 2. WoW Installations & Migration
                card_frame(p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("World of Warcraft Installations")
                            .size(15.0)
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.add_space(8.0);

                    for d in &self.flavors {
                        ui.horizontal(|ui| {
                            pill_badge(ui, d.flavor.label(), p.secondary, p.secondary_bg);
                            if let Some(ref gv) = d.game_version {
                                pill_badge(ui, &format!("v{gv}"), p.teal, p.teal_bg);
                            }
                            ui.label(
                                RichText::new(d.addons_dir.display().to_string())
                                    .size(12.0)
                                    .color(p.text_secondary),
                            );
                        });
                    }

                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.new_wow_root)
                                .hint_text("Add custom World of Warcraft root directory…")
                                .desired_width(360.0)
                                .margin(Margin::symmetric(10, 6)),
                        );
                        if pill_button(
                            ui,
                            p,
                            "Add Path",
                            false,
                            !self.new_wow_root.trim().is_empty(),
                        )
                        .clicked()
                        {
                            let path = PathBuf::from(self.new_wow_root.trim());
                            if path.is_dir() {
                                self.config.wow_roots.push(path);
                                self.flavors = self.config.detect_flavors();
                                self.save_config_and_state();
                                self.new_wow_root.clear();
                                self.set_toast("Added WoW directory", false);
                            } else {
                                self.set_toast("Directory does not exist", true);
                            }
                        }
                    });

                    ui.add_space(10.0);
                    let busy = self.busy_label.is_some();
                    ui.horizontal(|ui| {
                        if pill_button(ui, p, "Re-scan Disk", false, !busy).clicked() {
                            self.spawn_rescan_disk(ctx.clone(), true);
                        }
                        if pill_button(ui, p, "Import from CurseForge App", false, !busy).clicked()
                        {
                            self.spawn_import_cf(ctx.clone());
                        }
                        if tinted_pill_button(
                            ui,
                            p,
                            &format!("Backup {} WTF/", self.active_flavor.label()),
                            p.success,
                            p.success_bg,
                            !busy,
                        )
                        .clicked()
                        {
                            self.spawn_backup_wtf(self.active_flavor, ctx.clone());
                        }
                    });
                });

                ui.add_space(12.0);

                // 2b. Browser `curseforge://` Protocol Handler
                card_frame(p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("CurseForge Website Install Links (curseforge://)")
                                .size(15.0)
                                .strong()
                                .color(p.text_primary),
                        );
                        if self.uri_handler_registered {
                            pill_badge(ui, "Registered", p.success, p.success_bg);
                        } else {
                            pill_badge(ui, "Not Registered", p.text_muted, p.bg_card_alt);
                        }
                    });
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "When enabled, clicking Install on curseforge.com opens directly in WoWForge so you can pick the target WoW flavor and install in one click.",
                        )
                        .size(12.0)
                        .color(p.text_muted),
                    );
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let btn_label = if self.uri_handler_registered {
                            "Unregister curseforge:// Handler"
                        } else {
                            "Register WoWForge for curseforge:// Links"
                        };
                        if pill_button(ui, p, btn_label, !self.uri_handler_registered, true)
                            .clicked()
                        {
                            let next = !self.uri_handler_registered;
                            match uri_handler::set_curseforge_uri_registered(next) {
                                Ok(msg) => {
                                    self.uri_handler_registered =
                                        uri_handler::is_curseforge_uri_registered();
                                    self.set_toast(msg, false);
                                }
                                Err(e) => self.set_toast(format!("{e}"), true),
                            }
                        }
                    });
                });

                ui.add_space(12.0);

                // 2c. Export / Import Addon List (Sync & Share)
                card_frame(p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "Sync & Share Addon List ({})",
                                self.active_flavor.label()
                            ))
                            .size(15.0)
                            .strong()
                            .color(p.text_primary),
                        );
                        pill_badge(
                            ui,
                            &format!("{} addons", self.current_addons().len()),
                            p.secondary,
                            p.secondary_bg,
                        );
                    });
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "Copy a compact WF1 share code or export JSON to replicate your addon list on another PC or share it with friends.",
                        )
                        .size(12.0)
                        .color(p.text_muted),
                    );
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if pill_button(ui, p, "Copy Share Code (WF1)", true, true).clicked() {
                            let prof = profile_sync::build_profile_export(
                                self.active_flavor,
                                self.current_addons(),
                            );
                            match profile_sync::encode_share_code(&prof) {
                                Ok(code) => {
                                    ctx.copy_text(code);
                                    self.set_toast(
                                        format!(
                                            "Copied {} ({} addons) share code to clipboard",
                                            self.active_flavor.label(),
                                            prof.addons.len()
                                        ),
                                        false,
                                    );
                                }
                                Err(e) => self.set_toast(format!("Export failed: {e}"), true),
                            }
                        }
                        if pill_button(ui, p, "Export JSON File", false, true).clicked() {
                            let prof = profile_sync::build_profile_export(
                                self.active_flavor,
                                self.current_addons(),
                            );
                            match profile_sync::export_profile_json(&prof) {
                                Ok(json) => {
                                    let dir = self.config.effective_downloads_dir();
                                    let _ = std::fs::create_dir_all(&dir);
                                    let stamp = chrono::Utc::now().format("%Y%m%d");
                                    let dest = dir.join(format!(
                                        "wowforge-{}-addons-{stamp}.json",
                                        self.active_flavor.cli_name()
                                    ));
                                    match std::fs::write(&dest, json) {
                                        Ok(()) => self.set_toast(
                                            format!("Saved addon list to {}", dest.display()),
                                            false,
                                        ),
                                        Err(e) => {
                                            self.set_toast(format!("Write failed: {e}"), true)
                                        }
                                    }
                                }
                                Err(e) => self.set_toast(format!("Export failed: {e}"), true),
                            }
                        }
                    });
                    ui.add_space(8.0);
                    let busy = self.busy_label.is_some();
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.profile_import_buf)
                                .hint_text("Paste WF1:... share code or profile JSON to import into active flavor…")
                                .desired_width(430.0)
                                .margin(Margin::symmetric(10, 6)),
                        );
                        if pill_button(
                            ui,
                            p,
                            "Import & Install Missing",
                            false,
                            !busy && !self.profile_import_buf.trim().is_empty(),
                        )
                        .clicked()
                        {
                            let raw = self.profile_import_buf.clone();
                            self.profile_import_buf.clear();
                            self.spawn_import_profile(self.active_flavor, raw, ctx.clone());
                        }
                    });
                });

                ui.add_space(12.0);

                // 2d. WTF Backups & Orphaned SavedVariables Manager
                card_frame(p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("WTF Backups & Orphaned SavedVariables")
                                .size(15.0)
                                .strong()
                                .color(p.text_primary),
                        );
                        pill_badge(
                            ui,
                            &format!("{} backup(s)", self.wtf_backups.len()),
                            p.secondary,
                            p.secondary_bg,
                        );
                    });
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "Restoring a backup or cleaning orphaned SavedVariables always creates an automatic safety backup of your current WTF/ folder first.",
                        )
                        .size(12.0)
                        .color(p.text_muted),
                    );
                    ui.add_space(8.0);

                    if self.wtf_backups.is_empty() {
                        ui.label(
                            RichText::new("No WTF backups yet — use 'Backup WTF/' above to create one.")
                                .size(12.0)
                                .color(p.text_muted),
                        );
                    } else {
                        let mut do_restore: Option<PathBuf> = None;
                        let mut do_delete: Option<PathBuf> = None;
                        let backups_snapshot = self.wtf_backups.clone();
                        for b in backups_snapshot.iter().take(8) {
                            let is_confirming = self.confirm_restore_path.as_ref() == Some(&b.path);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(&b.file_name)
                                        .size(12.0)
                                        .strong()
                                        .color(p.text_primary),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "{:.1} MB · {}",
                                        b.size_bytes as f64 / (1024.0 * 1024.0),
                                        b.created_at
                                            .with_timezone(&chrono::Local)
                                            .format("%Y-%m-%d %H:%M")
                                    ))
                                    .size(11.5)
                                    .color(p.text_muted),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if tinted_pill_button(
                                        ui,
                                        p,
                                        "Delete",
                                        p.danger,
                                        p.danger_bg,
                                        true,
                                    )
                                    .clicked()
                                    {
                                        do_delete = Some(b.path.clone());
                                    }
                                    if is_confirming {
                                        if tinted_pill_button(
                                            ui,
                                            p,
                                            &format!(
                                                "Confirm Restore -> {}",
                                                self.active_flavor.label()
                                            ),
                                            p.warning,
                                            p.warning_bg,
                                            true,
                                        )
                                        .clicked()
                                        {
                                            do_restore = Some(b.path.clone());
                                            self.confirm_restore_path = None;
                                        }
                                    } else if tinted_pill_button(
                                        ui,
                                        p,
                                        "Restore",
                                        p.primary,
                                        p.primary_bg,
                                        true,
                                    )
                                    .clicked()
                                    {
                                        self.confirm_restore_path = Some(b.path.clone());
                                    }
                                });
                            });
                            ui.add_space(3.0);
                        }
                        if let Some(path) = do_delete {
                            match installer::delete_wtf_backup(&path) {
                                Ok(()) => {
                                    self.wtf_backups = installer::list_wtf_backups();
                                    self.set_toast("Deleted WTF backup archive", false);
                                }
                                Err(e) => self.set_toast(format!("Delete failed: {e}"), true),
                            }
                        }
                        if let Some(path) = do_restore {
                            self.spawn_restore_wtf(self.active_flavor, path, ctx.clone());
                        }
                    }

                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if pill_button(
                            ui,
                            p,
                            &format!("Scan {} Orphaned SavedVariables", self.active_flavor.label()),
                            false,
                            self.busy_label.is_none(),
                        )
                        .clicked()
                        {
                            self.spawn_scan_orphans(self.active_flavor, ctx.clone());
                        }
                        if !self.orphaned_svs.is_empty() {
                            if tinted_pill_button(
                                ui,
                                p,
                                "Select All",
                                p.text_secondary,
                                p.bg_card_alt,
                                true,
                            )
                            .clicked()
                            {
                                for o in &self.orphaned_svs {
                                    self.selected_orphans.insert(o.path.clone());
                                }
                            }
                            if !self.selected_orphans.is_empty()
                                && tinted_pill_button(
                                    ui,
                                    p,
                                    &format!(
                                        "Backup WTF & Clean ({})",
                                        self.selected_orphans.len()
                                    ),
                                    p.danger,
                                    p.danger_bg,
                                    self.busy_label.is_none(),
                                )
                                .clicked()
                            {
                                let target_fl =
                                    self.orphans_scanned_flavor.unwrap_or(self.active_flavor);
                                let paths: Vec<PathBuf> =
                                    self.selected_orphans.iter().cloned().collect();
                                self.spawn_clean_orphans(target_fl, paths, ctx.clone());
                            }
                        }
                    });

                    if !self.orphaned_svs.is_empty() {
                        ui.add_space(6.0);
                        let snapshot = self.orphaned_svs.clone();
                        for o in snapshot.iter().take(20) {
                            let mut checked = self.selected_orphans.contains(&o.path);
                            ui.horizontal(|ui| {
                                if ui.checkbox(&mut checked, "").changed() {
                                    if checked {
                                        self.selected_orphans.insert(o.path.clone());
                                    } else {
                                        self.selected_orphans.remove(&o.path);
                                    }
                                }
                                ui.label(
                                    RichText::new(&o.base_name)
                                        .size(12.0)
                                        .strong()
                                        .color(p.text_primary),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "{} · {:.1} KB",
                                        o.rel_path,
                                        o.size_bytes as f64 / 1024.0
                                    ))
                                    .size(11.0)
                                    .color(p.text_muted),
                                );
                            });
                        }
                        if snapshot.len() > 20 {
                            ui.label(
                                RichText::new(format!("…and {} more orphaned files", snapshot.len() - 20))
                                    .size(11.0)
                                    .color(p.text_muted),
                            );
                        }
                    }
                });

                ui.add_space(12.0);

                // 3. Auto-Updates & Background Tray Daemon
                card_frame(p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Auto-Updates & Background System Tray")
                                .size(15.0)
                                .strong()
                                .color(p.text_primary),
                        );
                        if self.tray_running {
                            pill_badge(ui, "Tray Running (~10 MB)", p.success, p.success_bg);
                        } else {
                            pill_badge(ui, "Tray Stopped (0 MB)", p.text_muted, p.bg_card_alt);
                        }
                    });
                    ui.add_space(10.0);

                    ui.horizontal(|ui| {
                        if capsule_toggle(ui, p, &mut self.config.auto_update_enabled).changed() {
                            self.save_config_and_state();
                            let msg = if self.config.auto_update_enabled {
                                "Auto-update enabled — eligible addons will update automatically"
                            } else {
                                "Auto-update disabled — updates will wait for manual confirmation"
                            };
                            self.set_toast(msg, false);
                        }
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new("Automatically install eligible addon updates")
                                    .size(12.5)
                                    .strong()
                                    .color(p.text_primary),
                            );
                            ui.label(
                                RichText::new(
                                    "Applies during background tray checks and when clicking Check Updates. Turn off individually per addon under My Addons -> Options.",
                                )
                                .size(11.5)
                                .color(p.text_muted),
                            );
                        });
                    });

                    ui.add_space(10.0);

                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Check Interval:")
                                .size(12.5)
                                .color(p.text_secondary),
                        );
                        for (mins, label) in [(30, "30m"), (60, "60m"), (120, "2h"), (240, "4h")] {
                            let sel = self.config.tray_check_interval_mins == mins;
                            if tinted_pill_button(
                                ui,
                                p,
                                label,
                                if sel { p.primary } else { p.text_secondary },
                                if sel { p.primary_bg } else { p.bg_card_alt },
                                true,
                            )
                            .clicked()
                            {
                                self.config.tray_check_interval_mins = mins;
                                self.save_config_and_state();
                            }
                        }
                    });

                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if capsule_toggle(ui, p, &mut self.config.auto_start_tray_with_ui).changed()
                        {
                            self.save_config_and_state();
                        }
                        ui.label(
                            RichText::new("Start system tray automatically when opening WoWForge")
                                .size(12.5)
                                .color(p.text_primary),
                        );
                    });

                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if capsule_toggle(ui, p, &mut self.config.tray_notifications).changed() {
                            self.save_config_and_state();
                        }
                        ui.label(
                            RichText::new("Send desktop notifications when updates are found")
                                .size(12.5)
                                .color(p.text_primary),
                        );
                    });

                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if capsule_toggle(ui, p, &mut self.config.enable_companion_addon).changed()
                        {
                            self.save_config_and_state();
                            if let Ok(engine) = WoWForgeEngine::load() {
                                let n = engine.sync_companion_for_all_flavors();
                                let msg = if self.config.enable_companion_addon {
                                    format!(
                                        "Enabled WoWForge_Companion in-game alert addon across {n} flavor(s) — type /wowforge in-game"
                                    )
                                } else {
                                    format!("Removed WoWForge_Companion from {n} flavor(s)")
                                };
                                self.set_toast(msg, false);
                            }
                        }
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(
                                    "In-game Companion Addon (WoWForge_Companion) for login update alerts",
                                )
                                .size(12.5)
                                .strong()
                                .color(p.text_primary),
                            );
                            ui.label(
                                RichText::new(
                                    "Writes a tiny generated data addon into Interface/AddOns/ so WoW prints pending updates in chat on login (or via /wowforge).",
                                )
                                .size(11.5)
                                .color(p.text_muted),
                            );
                        });
                    });

                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if capsule_toggle(ui, p, &mut self.config.warn_game_version_mismatch)
                            .changed()
                        {
                            self.save_config_and_state();
                        }
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(
                                    "Patch-version mismatch guard (warn before updating for newer WoW patches)",
                                )
                                .size(12.5)
                                .strong()
                                .color(p.text_primary),
                            );
                            ui.label(
                                RichText::new(
                                    "Uses Battle.net product.db / .build.info to hold early patch-week addon updates until your WoW client matches.",
                                )
                                .size(11.5)
                                .color(p.text_muted),
                            );
                        });
                        if !self.config.ignored_mismatch_versions.is_empty() {
                            if tinted_pill_button(
                                ui,
                                p,
                                "Reset Silenced",
                                p.text_secondary,
                                p.bg_card_alt,
                                true,
                            )
                            .clicked()
                            {
                                self.config.ignored_mismatch_versions.clear();
                                self.save_config_and_state();
                                self.set_toast("Cleared ignored patch-mismatch versions", false);
                            }
                        }
                    });

                    #[cfg(target_os = "windows")]
                    {
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if capsule_toggle(ui, p, &mut self.win_autostart).changed() {
                                set_windows_autostart(self.win_autostart);
                            }
                            ui.label(
                                RichText::new("Start WoWForge Tray automatically on Windows sign-in")
                                    .size(12.5)
                                    .color(p.text_primary),
                            );
                        });
                    }

                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if pill_button(
                            ui,
                            p,
                            if self.tray_running {
                                "Stop Tray Service"
                            } else {
                                "Start Tray Service"
                            },
                            false,
                            true,
                        )
                        .clicked()
                        {
                            self.spawn_toggle_tray_service(self.tray_running, ctx.clone());
                        }
                    });
                });

                ui.add_space(12.0);

                // 4. WoWForge App Self-Updater
                card_frame(p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("WoWForge App Updates")
                                .size(15.0)
                                .strong()
                                .color(p.text_primary),
                        );
                        pill_badge(
                            ui,
                            &format!("v{}", self_update::CURRENT_VERSION),
                            p.secondary,
                            p.secondary_bg,
                        );
                        if let Some(ref info) = self.app_update {
                            if info.is_newer {
                                pill_badge(
                                    ui,
                                    &format!("v{} ready", info.latest_version),
                                    p.warning,
                                    p.warning_bg,
                                );
                            } else {
                                pill_badge(ui, "Up to date", p.success, p.success_bg);
                            }
                        }
                    });
                    ui.add_space(8.0);

                    ui.horizontal(|ui| {
                        if capsule_toggle(ui, p, &mut self.config.check_app_updates).changed() {
                            self.save_config_and_state();
                        }
                        ui.label(
                            RichText::new(
                                "Check GitHub Releases automatically on startup for new WoWForge versions",
                            )
                            .size(12.5)
                            .color(p.text_primary),
                        );
                    });

                    ui.add_space(10.0);
                    let busy = self.busy_label.is_some();
                    ui.horizontal(|ui| {
                        if pill_button(ui, p, "Check for App Update", false, !busy).clicked() {
                            self.spawn_check_app_update(ctx.clone(), true);
                        }
                        if let Some(info) = self.app_update.clone().filter(|i| i.is_newer) {
                            if info.asset_url.is_some()
                                && pill_button(
                                    ui,
                                    p,
                                    &format!("Update to v{} & Relaunch", info.latest_version),
                                    true,
                                    !busy,
                                )
                                .clicked()
                            {
                                self.spawn_install_app_update(info, ctx.clone());
                            }
                        }
                    });
                });
            });
    }
}

fn is_tray_service_active() -> bool {
    #[cfg(target_os = "linux")]
    {
        Command::new("systemctl")
            .args(["--user", "is-active", "--quiet", "wowforge-tray.service"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("pgrep")
            .args(["-x", "wowforge-tray"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        Command::new("tasklist")
            .args(["/FI", "IMAGENAME eq wowforge-tray.exe", "/NH"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .to_ascii_lowercase()
                    .contains("wowforge-tray.exe")
            })
            .unwrap_or(false)
    }
}

fn toggle_tray_service(currently_running: bool) {
    #[cfg(target_os = "linux")]
    {
        let action = if currently_running { "stop" } else { "start" };
        let _ = Command::new("systemctl")
            .args(["--user", action, "wowforge-tray.service"])
            .status();
    }
    #[cfg(target_os = "macos")]
    {
        if currently_running {
            let _ = Command::new("pkill").args(["-x", "wowforge-tray"]).status();
        } else {
            let exe = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.join("wowforge-tray")))
                .filter(|p| p.is_file())
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| "wowforge-tray".into());
            let _ = Command::new(exe).spawn();
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        if currently_running {
            let _ = Command::new("taskkill")
                .args(["/IM", "wowforge-tray.exe", "/F"])
                .creation_flags(CREATE_NO_WINDOW)
                .status();
        } else {
            let exe = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.join("wowforge-tray.exe")))
                .filter(|p| p.is_file())
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| "wowforge-tray.exe".into());
            let _ = Command::new(exe).spawn();
        }
    }
}

fn is_windows_autostart_enabled() -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        Command::new("reg")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "WoWForgeTray",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(target_os = "windows")]
fn set_windows_autostart(enable: bool) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    if enable {
        let exe = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("wowforge-tray.exe")))
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| "wowforge-tray.exe".into());
        let _ = Command::new("reg")
            .args([
                "add",
                key,
                "/v",
                "WoWForgeTray",
                "/t",
                "REG_SZ",
                "/d",
                &format!("\"{exe}\""),
                "/f",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    } else {
        let _ = Command::new("reg")
            .args(["delete", key, "/v", "WoWForgeTray", "/f"])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
}

fn build_window_icon() -> egui::IconData {
    const W: usize = 64;
    const H: usize = 64;
    let mut rgba = vec![0u8; W * H * 4];
    for y in 0..H {
        for x in 0..W {
            let idx = (y * W + x) * 4;
            let fx = x as f32 - 31.5;
            let fy = y as f32 - 31.5;
            let qx = fx.abs() - 16.0;
            let qy = fy.abs() - 16.0;
            let dist = (qx.max(0.0).hypot(qy.max(0.0))) + qx.max(qy).min(0.0) - 12.0;
            if dist <= 0.5 {
                let alpha = ((0.5 - dist).clamp(0.0, 1.0) * 255.0) as u8;
                let (r, g, b) = if dist > -3.0 {
                    (180u8, 142u8, 232u8) // Obsidian Plum border
                } else {
                    (23u8, 20u8, 33u8)
                };
                rgba[idx] = r;
                rgba[idx + 1] = g;
                rgba[idx + 2] = b;
                rgba[idx + 3] = alpha;
            }
        }
    }
    let draw_seg = |buf: &mut [u8], x0: f32, y0: f32, x1: f32, y1: f32| {
        for s in 0..=80 {
            let t = s as f32 / 80.0;
            let px = x0 + (x1 - x0) * t;
            let py = y0 + (y1 - y0) * t;
            for dy in -2..=2 {
                for dx in -2..=2 {
                    let ix = px.round() as i32 + dx;
                    let iy = py.round() as i32 + dy;
                    if ix >= 0 && ix < W as i32 && iy >= 0 && iy < H as i32 {
                        if (ix as f32 - px).hypot(iy as f32 - py) <= 2.3 {
                            let idx = (iy as usize * W + ix as usize) * 4;
                            buf[idx] = 243;
                            buf[idx + 1] = 240;
                            buf[idx + 2] = 249;
                            buf[idx + 3] = 255;
                        }
                    }
                }
            }
        }
    };
    draw_seg(&mut rgba, 16.0, 20.0, 24.0, 44.0);
    draw_seg(&mut rgba, 24.0, 44.0, 32.0, 28.0);
    draw_seg(&mut rgba, 32.0, 28.0, 40.0, 44.0);
    draw_seg(&mut rgba, 40.0, 44.0, 48.0, 20.0);

    egui::IconData {
        rgba,
        width: W as u32,
        height: H as u32,
    }
}

fn main() -> eframe::Result<()> {
    self_update::cleanup_old_binaries();

    let incoming_uri = std::env::args()
        .skip(1)
        .find(|arg| arg.trim().to_ascii_lowercase().starts_with("curseforge://"));

    // If a WoWForge UI window is already open, hand the `curseforge://` link off to it and exit
    if let Some(ref uri) = incoming_uri {
        if uri_handler::is_other_ui_alive() {
            if uri_handler::enqueue_pending_uri(uri).is_ok() {
                return Ok(());
            }
        }
    }

    let start_tab = std::env::args()
        .skip(1)
        .find_map(|arg| match arg.as_str() {
            "--tab=addons" => Some(Tab::Addons),
            "--tab=browse" => Some(Tab::Browse),
            "--tab=downloads" => Some(Tab::Downloads),
            "--tab=settings" => Some(Tab::Settings),
            _ => None,
        })
        .unwrap_or(Tab::Addons);

    let palette_override = std::env::args().skip(1).find_map(|arg| {
        arg.strip_prefix("--palette=")
            .map(DarkPalette::from_id)
    });

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("WoWForge")
            .with_app_id("WoWForge")
            .with_icon(Arc::new(build_window_icon()))
            .with_inner_size([1120.0, 740.0])
            .with_min_inner_size([880.0, 560.0])
            .with_drag_and_drop(true),
        // Wayland compositors (Hyprland/Sway/GNOME) handle tear-free presentation; disabling
        // EGL swap-interval blocking avoids main-thread freezes & ANR dialogs when occluded.
        vsync: !cfg!(target_os = "linux"),
        ..Default::default()
    };

    eframe::run_native(
        "WoWForge",
        options,
        Box::new(move |cc| {
            Ok(Box::new(WoWForgeApp::new(
                cc,
                start_tab,
                palette_override,
                incoming_uri,
            )))
        }),
    )
}
