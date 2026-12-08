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
use wowforge_core::model::{
    DetectedFlavor, Flavor, InstalledAddon, LocalZipCandidate, PersistedState, ProviderKind,
    ReleaseChannel, SearchResult,
};
use wowforge_core::providers::curseforge::CurseForgeClient;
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
    Fallback,
    BrowserOnly,
    Ignored,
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
    ChangelogLoaded {
        title: String,
        body: String,
    },
    KeyTested(Result<String, String>),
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

    // My Addons state
    search_installed: String,
    addon_filter: AddonFilter,
    expanded_addon: Option<String>,
    github_edit_buf: String,
    confirm_remove_id: Option<String>,

    // Browse state
    browse_query: String,
    browse_source: SearchSourceFilter,
    browse_results: Vec<SearchResult>,
    searching: bool,

    // Downloads state
    download_zips: Vec<LocalZipCandidate>,
    manual_zip_path: String,

    // Settings state
    show_cf_key: bool,
    show_gh_token: bool,
    new_wow_root: String,
    tray_running: bool,

    // Busy / Toast / Modal
    busy_label: Option<String>,
    toast: Option<(String, bool, std::time::Instant)>,
    changelog_modal: Option<(String, String)>,
}

impl WoWForgeApp {
    fn new(cc: &eframe::CreationContext<'_>, start_tab: Tab) -> Self {
        apply_theme(&cc.egui_ctx);
        let rt = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("tokio runtime"),
        );
        let (tx, rx) = mpsc::channel();

        let mut engine = WoWForgeEngine::load().unwrap_or_else(|_| WoWForgeEngine {
            config: Config::default(),
            state: PersistedState::default(),
            http: reqwest::Client::new(),
        });
        let flavors = engine.detected_flavors();
        let active_flavor = flavors
            .first()
            .map(|d| d.flavor)
            .unwrap_or(Flavor::Retail);

        // Quick local disk scan so counts & .toc metadata are fresh on open
        for d in &flavors {
            let _ = engine.scan_flavor(d.flavor);
        }
        let downloads = engine.scan_downloads(active_flavor);

        let mut app = Self {
            rt,
            tx,
            rx,
            config: engine.config,
            state: engine.state,
            flavors,
            active_flavor,
            active_tab: start_tab,
            search_installed: String::new(),
            addon_filter: AddonFilter::All,
            expanded_addon: None,
            github_edit_buf: String::new(),
            confirm_remove_id: None,
            browse_query: String::new(),
            browse_source: SearchSourceFilter::All,
            browse_results: Vec::new(),
            searching: false,
            download_zips: downloads,
            manual_zip_path: String::new(),
            show_cf_key: false,
            show_gh_token: false,
            new_wow_root: String::new(),
            tray_running: is_tray_service_active(),
            busy_label: None,
            toast: None,
            changelog_modal: None,
        };

        // Trigger a silent background check on startup if state hasn't been checked yet
        if app.state.last_check.is_none() && !app.flavors.is_empty() {
            app.spawn_check_updates(app.active_flavor, cc.egui_ctx.clone());
        }
        app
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

    fn spawn_check_updates(&mut self, flavor: Flavor, ctx: egui::Context) {
        self.busy_label = Some(format!("Checking {} updates…", flavor.label()));
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            let res = async {
                let mut engine = WoWForgeEngine::load()?;
                let n = engine.check_updates(flavor).await?;
                let flavors = engine.detected_flavors();
                let downloads = engine.scan_downloads(flavor);
                Ok::<_, anyhow::Error>((engine.config, engine.state, flavors, downloads, n))
            }
            .await;
            match res {
                Ok((config, state, flavors, downloads, n)) => {
                    let msg = if n > 0 {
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
                engine.search(&query, flavor, src).await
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

    fn spawn_test_cf_key(&mut self, ctx: egui::Context) {
        let key = self.config.curseforge_api_key.trim().to_string();
        let tx = self.tx.clone();
        self.busy_label = Some("Testing CurseForge API key…".into());
        self.rt.spawn(async move {
            let client = reqwest::Client::new();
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

    fn save_config_and_state(&mut self) {
        if let Err(e) = self.config.save() {
            self.set_toast(format!("Failed to save config: {e}"), true);
            return;
        }
        if let Err(e) = Config::save_state(&self.state) {
            self.set_toast(format!("Failed to save state: {e}"), true);
        }
    }

    fn refresh_downloads(&mut self) {
        let installed = self.current_addons();
        let dir = self.config.effective_downloads_dir();
        self.download_zips = wowforge_core::installer::scan_downloads_for_addon_zips(&dir, installed);
    }

    fn install_local_zip_now(&mut self, path: PathBuf, target_id: Option<String>) {
        match WoWForgeEngine::load() {
            Ok(mut engine) => {
                match engine.install_local_zip(self.active_flavor, &path, target_id.as_deref()) {
                    Ok(msg) => {
                        self.state = engine.state;
                        self.refresh_downloads();
                        self.set_toast(msg, false);
                    }
                    Err(e) => self.set_toast(format!("Zip install failed: {e}"), true),
                }
            }
            Err(e) => self.set_toast(format!("Engine error: {e}"), true),
        }
    }

    fn poll_bg_events(&mut self) {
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
                BgEvent::ChangelogLoaded { title, body } => {
                    self.changelog_modal = Some((title, body));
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
                BgEvent::Toast(msg, is_err) => {
                    self.busy_label = None;
                    self.set_toast(msg, is_err);
                }
            }
        }
        // Auto-expire toast after 6 seconds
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
            self.install_local_zip_now(path, None);
        }
    }
}

impl eframe::App for WoWForgeApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_bg_events();
        self.handle_dropped_files(ctx);

        // Left navigation sidebar
        egui::SidePanel::left("sidebar")
            .resizable(false)
            .exact_width(214.0)
            .frame(
                egui::Frame::new()
                    .fill(BG_SIDEBAR)
                    .stroke(Stroke::new(1.0_f32, STROKE_SUBTLE))
                    .inner_margin(Margin::same(14)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    paint_brand_mark(ui);
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new("WoWForge").size(16.5).strong().color(TEXT_PRIMARY));
                        ui.label(
                            RichText::new("Native Addon Manager")
                                .size(11.0)
                                .color(TEXT_MUTED),
                        );
                    });
                });

                ui.add_space(18.0);

                let total_updates = self.total_updates_count();
                if nav_item(ui, "My Addons", Some(total_updates), self.active_tab == Tab::Addons, 0)
                    .clicked()
                {
                    self.active_tab = Tab::Addons;
                }
                if nav_item(ui, "Browse & Install", None, self.active_tab == Tab::Browse, 1).clicked()
                {
                    self.active_tab = Tab::Browse;
                }
                let dl_count = self.download_zips.len();
                if nav_item(
                    ui,
                    "Downloads",
                    if dl_count > 0 { Some(dl_count) } else { None },
                    self.active_tab == Tab::Downloads,
                    2,
                )
                .clicked()
                {
                    self.active_tab = Tab::Downloads;
                    self.refresh_downloads();
                }
                if nav_item(ui, "Settings", None, self.active_tab == Tab::Settings, 3).clicked() {
                    self.active_tab = Tab::Settings;
                    self.tray_running = is_tray_service_active();
                }

                let spacer = (ui.available_height() - 88.0).max(16.0);
                ui.add_space(spacer);
                // Compact status card at bottom of sidebar
                egui::Frame::new()
                    .fill(BG_CARD)
                    .stroke(Stroke::new(1.0_f32, STROKE_SUBTLE))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let cf_ok = !self.config.curseforge_api_key.trim().is_empty();
                        ui.horizontal(|ui| {
                            let col = if cf_ok { ACCENT_GREEN } else { ACCENT_AMBER };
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
                                .color(if cf_ok { TEXT_PRIMARY } else { ACCENT_AMBER }),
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
                            .color(TEXT_MUTED),
                        );
                        if let Some(ts) = self.state.last_check {
                            ui.label(
                                RichText::new(format!(
                                    "Checked {}",
                                    ts.with_timezone(&chrono::Local).format("%H:%M")
                                ))
                                .size(10.5)
                                .color(TEXT_MUTED),
                            );
                        }
                    });
            });

        // Main content area
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG_BASE).inner_margin(Margin::same(18)))
            .show(ctx, |ui| {
                // Status / Toast banner if active
                if let Some(ref busy) = self.busy_label {
                    egui::Frame::new()
                        .fill(ACCENT_BLUE_BG)
                        .stroke(Stroke::new(1.0_f32, ACCENT_BLUE))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(RichText::new(busy).color(TEXT_PRIMARY).strong());
                            });
                        });
                    ui.add_space(10.0);
                } else if let Some((ref msg, is_err, _)) = self.toast {
                    let (fg, bg) = if is_err {
                        (ACCENT_RED, ACCENT_RED_BG)
                    } else {
                        (ACCENT_GREEN, ACCENT_GREEN_BG)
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
                    Tab::Downloads => self.render_downloads_tab(ui),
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
                        ui.label(RichText::new(&body).size(12.5).color(TEXT_PRIMARY));
                    });
                });
            if !open {
                self.changelog_modal = None;
            }
        }
    }
}

impl WoWForgeApp {
    fn render_flavor_switcher(&mut self, ui: &mut egui::Ui) {
        egui::Frame::new()
            .fill(BG_CARD)
            .stroke(Stroke::new(1.0_f32, STROKE_SUBTLE))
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
                                        Color32::from_rgb(10, 18, 28)
                                    } else {
                                        TEXT_SECONDARY
                                    }),
                            )
                            .fill(if selected {
                                ACCENT_BLUE
                            } else {
                                Color32::TRANSPARENT
                            })
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(99))
                            .min_size(Vec2::new(0.0, 26.0)),
                        );
                        if resp.clicked() {
                            self.active_flavor = d.flavor;
                            self.expanded_addon = None;
                            self.refresh_downloads();
                        }
                    }
                });
            });
    }

    fn render_addons_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let busy = self.busy_label.is_some();

        // Header row: Flavor selector left, Check + Update All right
        ui.horizontal(|ui| {
            self.render_flavor_switcher(ui);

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

                let upd_label = if direct_ids.is_empty() {
                    "Update All".to_string()
                } else {
                    format!("Update All ({})", direct_ids.len())
                };
                if pill_button(ui, &upd_label, true, !busy && !direct_ids.is_empty()).clicked() {
                    self.spawn_update_addons(self.active_flavor, direct_ids, ctx.clone());
                }
                if pill_button(ui, "Check Updates", false, !busy).clicked() {
                    self.spawn_check_updates(self.active_flavor, ctx.clone());
                }
            });
        });

        ui.add_space(10.0);

        // Search & Filter bar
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
                            .color(if active { ACCENT_BLUE } else { TEXT_SECONDARY }),
                    )
                    .fill(if active { ACCENT_BLUE_BG } else { BG_CARD })
                    .stroke(Stroke::new(
                        1.0_f32,
                        if active { ACCENT_BLUE } else { STROKE_SUBTLE },
                    ))
                    .corner_radius(CornerRadius::same(99))
                    .min_size(Vec2::new(0.0, 26.0)),
                );
                if resp.clicked() {
                    self.addon_filter = filt;
                }
            }
        });

        ui.add_space(10.0);

        // Addon list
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

        // Float addons with available updates to the top, then alphabetical
        addons.sort_by(|a, b| {
            b.has_update()
                .cmp(&a.has_update())
                .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
        });

        if addons.is_empty() {
            card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    ui.add_space(20.0);
                    ui.label(
                        RichText::new("No matching addons in this view.")
                            .size(14.0)
                            .color(TEXT_SECONDARY),
                    );
                    ui.add_space(20.0);
                });
            });
            return;
        }

        // Actions deferred until after iterating so we don't fight borrows
        let mut do_update: Option<String> = None;
        let mut do_changelog: Option<InstalledAddon> = None;
        let mut do_set_channel: Option<(String, ReleaseChannel)> = None;
        let mut do_toggle_ignore: Option<String> = None;
        let mut do_save_github: Option<(String, String)> = None;
        let mut do_remove: Option<String> = None;
        let mut do_open_url: Option<(String, bool)> = None;

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for addon in &addons {
                    compact_card_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            // Left: Title, badges, author, version
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(&addon.name)
                                            .size(14.0)
                                            .strong()
                                            .color(if addon.ignored {
                                                TEXT_MUTED
                                            } else {
                                                TEXT_PRIMARY
                                            }),
                                    );

                                    // Provider badge
                                    let (p_label, p_fg, p_bg) = match addon
                                        .latest_update
                                        .as_ref()
                                        .map(|u| (u.provider, u.via_fallback))
                                    {
                                        Some((ProviderKind::GitHub, true)) => {
                                            ("GitHub Fallback", ACCENT_PURPLE, ACCENT_PURPLE_BG)
                                        }
                                        Some((ProviderKind::WoWInterface, true)) => {
                                            ("WoWI Fallback", ACCENT_TEAL, ACCENT_TEAL_BG)
                                        }
                                        _ => match addon.provider {
                                            ProviderKind::CurseForge => {
                                                ("CurseForge", ACCENT_BLUE, ACCENT_BLUE_BG)
                                            }
                                            ProviderKind::GitHub => {
                                                ("GitHub", ACCENT_PURPLE, ACCENT_PURPLE_BG)
                                            }
                                            ProviderKind::WoWInterface => {
                                                ("WoWI", ACCENT_TEAL, ACCENT_TEAL_BG)
                                            }
                                            ProviderKind::TukUI => {
                                                ("TukUI", ACCENT_BLUE, ACCENT_BLUE_BG)
                                            }
                                            ProviderKind::Local => {
                                                ("Local", TEXT_SECONDARY, BG_CARD_ALT)
                                            }
                                        },
                                    };
                                    pill_badge(ui, p_label, p_fg, p_bg);

                                    if addon.ignored {
                                        pill_badge(ui, "Ignored", TEXT_MUTED, BG_CARD_ALT);
                                    } else if addon.allow_cf_distribution == Some(false)
                                        && addon
                                            .latest_update
                                            .as_ref()
                                            .and_then(|u| u.download_url.as_ref())
                                            .is_none()
                                    {
                                        pill_badge(ui, "CF Opt-Out", ACCENT_AMBER, ACCENT_AMBER_BG);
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
                                        .color(TEXT_MUTED),
                                    );
                                    ui.label(RichText::new("·").color(TEXT_MUTED));
                                    ui.label(
                                        RichText::new(ver).size(11.5).color(TEXT_SECONDARY),
                                    );
                                    if let Some(ref u) = addon.latest_update {
                                        if u.is_newer {
                                            ui.label(
                                                RichText::new(format!("-> {}", u.latest_version))
                                                    .size(11.5)
                                                    .strong()
                                                    .color(ACCENT_AMBER),
                                            );
                                        }
                                    }
                                });
                            });

                            // Right: Action buttons
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let is_expanded =
                                    self.expanded_addon.as_deref() == Some(addon.id.as_str());
                                if tinted_pill_button(
                                    ui,
                                    if is_expanded { "Close" } else { "Options" },
                                    TEXT_SECONDARY,
                                    BG_CARD_ALT,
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
                                    }
                                }

                                if addon.latest_update.is_some() {
                                    if tinted_pill_button(
                                        ui,
                                        "Notes",
                                        TEXT_SECONDARY,
                                        BG_CARD_ALT,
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
                                            if pill_button(ui, "Update", true, !busy).clicked() {
                                                do_update = Some(addon.id.clone());
                                            }
                                        } else if let Some(ref url) = u.manual_download_url {
                                            if tinted_pill_button(
                                                ui,
                                                "Download ↗",
                                                ACCENT_AMBER,
                                                ACCENT_AMBER_BG,
                                                true,
                                            )
                                            .clicked()
                                            {
                                                do_open_url = Some((url.clone(), true));
                                            }
                                        }
                                    }
                                } else if addon.latest_update.is_some() && !addon.ignored {
                                    status_pill(ui, "Up to date", ACCENT_GREEN, ACCENT_GREEN_BG);
                                }
                            });
                        });

                        // Expanded inline drawer
                        if self.expanded_addon.as_deref() == Some(addon.id.as_str()) {
                            ui.add_space(8.0);
                            ui.separator();
                            ui.add_space(6.0);

                            if !addon.notes.is_empty() {
                                ui.label(
                                    RichText::new(&addon.notes)
                                        .size(12.0)
                                        .color(TEXT_SECONDARY),
                                );
                                ui.add_space(6.0);
                            }

                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Release Channel:").size(12.0).color(TEXT_MUTED));
                                for ch in [
                                    ReleaseChannel::Stable,
                                    ReleaseChannel::Beta,
                                    ReleaseChannel::Alpha,
                                ] {
                                    let sel = addon.channel == ch;
                                    if tinted_pill_button(
                                        ui,
                                        ch.label(),
                                        if sel { ACCENT_BLUE } else { TEXT_SECONDARY },
                                        if sel { ACCENT_BLUE_BG } else { BG_CARD_ALT },
                                        true,
                                    )
                                    .clicked()
                                    {
                                        do_set_channel = Some((addon.id.clone(), ch));
                                    }
                                }

                                ui.add_space(12.0);
                                ui.label(RichText::new("GitHub Repo:").size(12.0).color(TEXT_MUTED));
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.github_edit_buf)
                                        .hint_text("owner/repo")
                                        .desired_width(180.0),
                                );
                                if tinted_pill_button(
                                    ui,
                                    "Link",
                                    ACCENT_PURPLE,
                                    ACCENT_PURPLE_BG,
                                    true,
                                )
                                .clicked()
                                {
                                    do_save_github =
                                        Some((addon.id.clone(), self.github_edit_buf.clone()));
                                }
                            });

                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                if tinted_pill_button(
                                    ui,
                                    if addon.ignored {
                                        "Resume Updates"
                                    } else {
                                        "Ignore Updates"
                                    },
                                    TEXT_SECONDARY,
                                    BG_CARD_ALT,
                                    true,
                                )
                                .clicked()
                                {
                                    do_toggle_ignore = Some(addon.id.clone());
                                }

                                if let Some(ref web) = addon.website_url {
                                    if tinted_pill_button(
                                        ui,
                                        "Open Page ↗",
                                        ACCENT_BLUE,
                                        ACCENT_BLUE_BG,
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
                                        if confirming {
                                            "Confirm Remove"
                                        } else {
                                            "Remove Addon"
                                        },
                                        ACCENT_RED,
                                        ACCENT_RED_BG,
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

        // Apply deferred actions
        if let Some(id) = do_update {
            self.spawn_update_addons(self.active_flavor, vec![id], ctx.clone());
        }
        if let Some(addon) = do_changelog {
            self.spawn_changelog(addon, ctx.clone());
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
            match WoWForgeEngine::load().and_then(|mut e| e.remove_addon(self.active_flavor, &id)) {
                Ok(msg) => {
                    if let Some(list) = self.state.flavors.get_mut(&self.active_flavor) {
                        list.retain(|a| a.id != id);
                    }
                    self.expanded_addon = None;
                    self.set_toast(msg, false);
                }
                Err(e) => self.set_toast(format!("Remove failed: {e}"), true),
            }
        }
        if let Some((url, is_dl)) = do_open_url {
            let _ = open::that(&url);
            if is_dl {
                self.set_toast(
                    "Opened CurseForge download page — once saved to ~/Downloads, click Downloads tab to install!",
                    false,
                );
            }
        }
    }

    fn render_browse_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal(|ui| {
            self.render_flavor_switcher(ui);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("Installing into {}", self.active_flavor.label()))
                        .size(12.0)
                        .color(TEXT_MUTED),
                );
            });
        });

        ui.add_space(10.0);

        if self.config.curseforge_api_key.trim().is_empty() {
            egui::Frame::new()
                .fill(ACCENT_AMBER_BG)
                .stroke(Stroke::new(1.0_f32, ACCENT_AMBER))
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
                                        "CurseForge API key not set yet — WoWInterface, TukUI, and direct GitHub owner/repo installs work right now. Paste a free key in Settings to unlock CurseForge search.",
                                    )
                                    .size(12.0)
                                    .color(ACCENT_AMBER),
                                )
                                .wrap(),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if tinted_pill_button(
                                ui,
                                "Open Settings",
                                ACCENT_AMBER,
                                BG_CARD,
                                true,
                            )
                            .clicked()
                            {
                                self.active_tab = Tab::Settings;
                            }
                        });
                    });
                });
            ui.add_space(10.0);
        }

        // Search input row
        let mut trigger_search = false;
        ui.horizontal(|ui| {
            let resp = ui.add(
                egui::TextEdit::singleline(&mut self.browse_query)
                    .hint_text("Search WoWI/TukUI/CF, paste cf:<id> (e.g. 2382), or GitHub owner/repo…")
                    .desired_width(420.0)
                    .margin(Margin::symmetric(12, 7)),
            );
            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                trigger_search = true;
            }
            if pill_button(ui, "Search", true, !self.searching).clicked() {
                trigger_search = true;
            }
            if self.searching {
                ui.spinner();
            }

            ui.add_space(8.0);
            for (src, label) in [
                (SearchSourceFilter::All, "All"),
                (SearchSourceFilter::CurseForge, "CurseForge"),
                (SearchSourceFilter::WoWInterface, "WoWI"),
                (SearchSourceFilter::TukUI, "TukUI"),
            ] {
                let sel = self.browse_source == src;
                if tinted_pill_button(
                    ui,
                    label,
                    if sel { ACCENT_BLUE } else { TEXT_SECONDARY },
                    if sel { ACCENT_BLUE_BG } else { BG_CARD },
                    true,
                )
                .clicked()
                {
                    self.browse_source = src;
                }
            }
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
            card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    ui.add_space(28.0);
                    ui.label(
                        RichText::new("Search CurseForge, WoWInterface, TukUI, or paste any GitHub owner/repo above.")
                            .size(13.5)
                            .color(TEXT_SECONDARY),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new("Example: moody/dejunk  ·  ollidiemaus/AutoPotion  ·  elvui")
                            .size(12.0)
                            .color(TEXT_MUTED),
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
                    compact_card_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(&item.name)
                                            .size(14.0)
                                            .strong()
                                            .color(TEXT_PRIMARY),
                                    );
                                    let (fg, bg) = match item.provider {
                                        ProviderKind::CurseForge => (ACCENT_BLUE, ACCENT_BLUE_BG),
                                        ProviderKind::GitHub => (ACCENT_PURPLE, ACCENT_PURPLE_BG),
                                        ProviderKind::WoWInterface => (ACCENT_TEAL, ACCENT_TEAL_BG),
                                        ProviderKind::TukUI => (ACCENT_BLUE, ACCENT_BLUE_BG),
                                        ProviderKind::Local => (TEXT_SECONDARY, BG_CARD_ALT),
                                    };
                                    pill_badge(ui, item.provider.label(), fg, bg);
                                    if !item.allow_distribution && item.github_repo.is_none() {
                                        pill_badge(ui, "CF Opt-Out", ACCENT_AMBER, ACCENT_AMBER_BG);
                                    }
                                });
                                ui.label(
                                    RichText::new(&item.summary)
                                        .size(12.0)
                                        .color(TEXT_SECONDARY),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "by {}  ·  {}  ·  {} downloads",
                                        item.author,
                                        item.latest_version,
                                        format_downloads(item.download_count)
                                    ))
                                    .size(11.0)
                                    .color(TEXT_MUTED),
                                );
                            });

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if already {
                                    status_pill(ui, "Installed", ACCENT_GREEN, ACCENT_GREEN_BG);
                                } else if item.allow_distribution
                                    || item.github_repo.is_some()
                                    || item.provider != ProviderKind::CurseForge
                                {
                                    if pill_button(ui, "Install", true, !busy).clicked() {
                                        to_install = Some(item.clone());
                                    }
                                } else if let Some(ref web) = item.website_url {
                                    if tinted_pill_button(
                                        ui,
                                        "Open CF ↗",
                                        ACCENT_AMBER,
                                        ACCENT_AMBER_BG,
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

    fn render_downloads_tab(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            self.render_flavor_switcher(ui);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if pill_button(ui, "Refresh Downloads", false, true).clicked() {
                    self.refresh_downloads();
                }
            });
        });

        ui.add_space(10.0);

        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("Drop-In & CurseForge Opt-Out Installer")
                    .size(14.5)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new(format!(
                    "Drag and drop any WoW addon .zip onto this window, or install recent downloads detected in {} into {}.",
                    self.config.effective_downloads_dir().display(),
                    self.active_flavor.label()
                ))
                .size(12.0)
                .color(TEXT_SECONDARY),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.manual_zip_path)
                        .hint_text("/path/to/Addon-1.2.3.zip")
                        .desired_width(420.0)
                        .margin(Margin::symmetric(10, 6)),
                );
                if pill_button(ui, "Install Zip", true, !self.manual_zip_path.trim().is_empty())
                    .clicked()
                {
                    let p = PathBuf::from(self.manual_zip_path.trim());
                    self.install_local_zip_now(p, None);
                    self.manual_zip_path.clear();
                }
            });
        });

        ui.add_space(12.0);

        let zips = self.download_zips.clone();
        if zips.is_empty() {
            card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    ui.add_space(20.0);
                    ui.label(
                        RichText::new("No WoW addon .zip files currently found in Downloads.")
                            .size(13.0)
                            .color(TEXT_MUTED),
                    );
                    ui.add_space(20.0);
                });
            });
            return;
        }

        let mut install_req: Option<(PathBuf, Option<String>)> = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for z in &zips {
                    compact_card_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(&z.file_name)
                                            .size(13.5)
                                            .strong()
                                            .color(TEXT_PRIMARY),
                                    );
                                    if let Some(ref mname) = z.matched_addon_name {
                                        pill_badge(
                                            ui,
                                            &format!("Matches: {mname}"),
                                            ACCENT_GREEN,
                                            ACCENT_GREEN_BG,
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
                                    .color(TEXT_MUTED),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let label = if z.matched_addon_id.is_some() {
                                    format!("Update in {}", self.active_flavor.label())
                                } else {
                                    format!("Install to {}", self.active_flavor.label())
                                };
                                if pill_button(ui, &label, true, true).clicked() {
                                    install_req = Some((z.path.clone(), z.matched_addon_id.clone()));
                                }
                            });
                        });
                    });
                    ui.add_space(6.0);
                }
            });

        if let Some((path, target)) = install_req {
            self.install_local_zip_now(path, target);
        }
    }

    fn render_settings_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // 1. API Keys & Providers
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("API Keys & Fallback Providers")
                            .size(15.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "Keys are stored locally in ~/.config/wowforge/config.toml and never leave your machine except to authenticate API requests.",
                        )
                        .size(12.0)
                        .color(TEXT_MUTED),
                    );
                    ui.add_space(10.0);

                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("CurseForge API Key:")
                                .size(12.5)
                                .color(TEXT_SECONDARY),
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
                            if self.show_cf_key { "Hide" } else { "Show" },
                            TEXT_SECONDARY,
                            BG_CARD_ALT,
                            true,
                        )
                        .clicked()
                        {
                            self.show_cf_key = !self.show_cf_key;
                        }
                        if pill_button(
                            ui,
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
                            "Get Key ↗",
                            ACCENT_BLUE,
                            ACCENT_BLUE_BG,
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
                                .color(TEXT_SECONDARY),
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
                            if self.show_gh_token { "Hide" } else { "Show" },
                            TEXT_SECONDARY,
                            BG_CARD_ALT,
                            true,
                        )
                        .clicked()
                        {
                            self.show_gh_token = !self.show_gh_token;
                        }
                        if pill_button(ui, "Save", false, true).clicked() {
                            self.save_config_and_state();
                            self.set_toast("Saved GitHub token", false);
                        }
                    });

                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if capsule_toggle(ui, &mut self.config.enable_fallback_sources).changed() {
                            self.save_config_and_state();
                        }
                        ui.label(
                            RichText::new(
                                "Automatically resolve CurseForge opt-out addons via GitHub Releases & WoWInterface",
                            )
                            .size(12.5)
                            .color(TEXT_PRIMARY),
                        );
                    });
                });

                ui.add_space(12.0);

                // 2. WoW Installations & Migration
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("World of Warcraft Installations")
                            .size(15.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(8.0);

                    for d in &self.flavors {
                        ui.horizontal(|ui| {
                            pill_badge(ui, d.flavor.label(), ACCENT_BLUE, ACCENT_BLUE_BG);
                            ui.label(
                                RichText::new(d.addons_dir.display().to_string())
                                    .size(12.0)
                                    .color(TEXT_SECONDARY),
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
                        if pill_button(ui, "Add Path", false, !self.new_wow_root.trim().is_empty())
                            .clicked()
                        {
                            let p = PathBuf::from(self.new_wow_root.trim());
                            if p.is_dir() {
                                self.config.wow_roots.push(p);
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
                    ui.horizontal(|ui| {
                        if pill_button(ui, "Re-scan Disk", false, true).clicked() {
                            if let Ok(mut engine) = WoWForgeEngine::load() {
                                for d in engine.detected_flavors() {
                                    let _ = engine.scan_flavor(d.flavor);
                                }
                                self.flavors = engine.detected_flavors();
                                self.state = engine.state;
                                self.set_toast("Re-scanned AddOns folders on disk", false);
                            }
                        }
                        if pill_button(ui, "Import from CurseForge App", false, true).clicked() {
                            match WoWForgeEngine::load()
                                .and_then(|mut e| {
                                    let n = e.import_curseforge_instances()?;
                                    Ok((n, e.state))
                                }) {
                                Ok((n, st)) => {
                                    self.state = st;
                                    self.set_toast(
                                        format!("Imported/merged {n} addons from CurseForge App"),
                                        false,
                                    );
                                }
                                Err(e) => self.set_toast(format!("Import failed: {e}"), true),
                            }
                        }
                        if tinted_pill_button(
                            ui,
                            &format!("Backup {} WTF/", self.active_flavor.label()),
                            ACCENT_GREEN,
                            ACCENT_GREEN_BG,
                            true,
                        )
                        .clicked()
                        {
                            match WoWForgeEngine::load()
                                .and_then(|e| e.backup_wtf(self.active_flavor))
                            {
                                Ok(p) => self.set_toast(
                                    format!("Saved WTF backup: {}", p.display()),
                                    false,
                                ),
                                Err(e) => self.set_toast(format!("Backup failed: {e}"), true),
                            }
                        }
                    });
                });

                ui.add_space(12.0);

                // 3. Background Tray Daemon
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Background System Tray")
                                .size(15.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        if self.tray_running {
                            pill_badge(ui, "Running (~6 MB)", ACCENT_GREEN, ACCENT_GREEN_BG);
                        } else {
                            pill_badge(ui, "Stopped (0 MB)", TEXT_MUTED, BG_CARD_ALT);
                        }
                    });
                    ui.add_space(8.0);

                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Check Interval:")
                                .size(12.5)
                                .color(TEXT_SECONDARY),
                        );
                        for (mins, label) in [(30, "30m"), (60, "60m"), (120, "2h"), (240, "4h")] {
                            let sel = self.config.tray_check_interval_mins == mins;
                            if tinted_pill_button(
                                ui,
                                label,
                                if sel { ACCENT_BLUE } else { TEXT_SECONDARY },
                                if sel { ACCENT_BLUE_BG } else { BG_CARD_ALT },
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
                        if capsule_toggle(ui, &mut self.config.tray_notifications).changed() {
                            self.save_config_and_state();
                        }
                        ui.label(
                            RichText::new("Send desktop notifications when updates are found")
                                .size(12.5)
                                .color(TEXT_PRIMARY),
                        );
                    });

                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if pill_button(
                            ui,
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
                            let action = if self.tray_running { "stop" } else { "start" };
                            let _ = Command::new("systemctl")
                                .args(["--user", action, "wowforge-tray.service"])
                                .status();
                            self.tray_running = is_tray_service_active();
                        }
                    });
                });
            });
    }
}

fn is_tray_service_active() -> bool {
    Command::new("systemctl")
        .args(["--user", "is-active", "--quiet", "wowforge-tray.service"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn main() -> eframe::Result<()> {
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

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("WoWForge")
            .with_inner_size([1120.0, 740.0])
            .with_min_inner_size([880.0, 560.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };

    eframe::run_native(
        "WoWForge",
        options,
        Box::new(move |cc| Ok(Box::new(WoWForgeApp::new(cc, start_tab)))),
    )
}
