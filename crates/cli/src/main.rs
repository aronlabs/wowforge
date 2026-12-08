use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use wowforge_core::model::{BrowseSort, Flavor, ProviderKind};
use wowforge_core::providers::curseforge::{required_cf_dep_ids, CurseForgeClient};
use wowforge_core::providers::github::GitHubClient;
use wowforge_core::providers::tukui::TukuiClient;
use wowforge_core::providers::wowi::WowiClient;
use wowforge_core::WoWForgeEngine;

#[derive(Parser)]
#[command(name = "wowforge-cli", version, about = "Fast native Rust World of Warcraft addon manager")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Show detected WoW installations, addon counts, and API status
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Scan WoW AddOns folders and refresh local metadata
    Scan {
        #[arg(long)]
        flavor: Option<String>,
    },
    /// Import tracked addons (read-only) from CurseForge App's AddonGameInstance.json
    ImportCf,
    /// Check for addon updates across CurseForge + GitHub/WoWI/TukUI
    Check {
        #[arg(long)]
        flavor: Option<String>,
    },
    /// Install available updates for one addon or all addons
    Update {
        #[arg(long)]
        flavor: Option<String>,
        /// Specific addon name or id (omit to update all)
        addon: Option<String>,
        /// Update even when an addon targets a newer WoW patch than installed
        #[arg(long)]
        force: bool,
    },
    /// Cleanly reinstall an installed addon without touching WTF/SavedVariables
    Reinstall {
        addon: String,
        #[arg(long, default_value = "retail")]
        flavor: String,
    },
    /// Switch an addon's primary update provider (curseforge, github, wowi, tukui)
    SwitchProvider {
        addon: String,
        provider: String,
        #[arg(long, default_value = "retail")]
        flavor: String,
    },
    /// Enable or disable the in-game WoWForge_Companion update-alert addon (on|off)
    Companion {
        /// "on" or "off"
        mode: String,
    },
    /// List CurseForge WoW addon categories (for use with `search --category <id>`)
    Categories,
    /// Search addons across CurseForge, WoWInterface, TukUI, browse popular/categories, or inspect a GitHub owner/repo
    Search {
        /// Optional search query or URL (omit to browse popular addons)
        query: Option<String>,
        #[arg(long, default_value = "retail")]
        flavor: String,
        #[arg(long)]
        source: Option<String>,
        /// Optional CurseForge category ID
        #[arg(long)]
        category: Option<u32>,
    },
    /// Install an addon by `cf:<id>`, `gh:<owner/repo>`, `wowi:<id>`, `tukui:<slug>`, URL, `curseforge://` URI, or local `.zip`
    Install {
        target: String,
        #[arg(long, default_value = "retail")]
        flavor: String,
    },
    /// Remove an installed addon's folders (never touches WTF/SavedVariables)
    Remove {
        addon: String,
        #[arg(long, default_value = "retail")]
        flavor: String,
    },
    /// Save CurseForge API key and verify connectivity
    SetKey { key: String },
    /// Save optional GitHub personal access token
    SetGithubToken { token: String },
    /// Enable or disable global automatic updates (on|off)
    AutoUpdate {
        /// "on" or "off"
        mode: String,
    },
    /// Exclude or include a specific addon from automatic updates
    AutoUpdateAddon {
        addon: String,
        /// "on" or "off"
        mode: String,
        #[arg(long, default_value = "retail")]
        flavor: String,
    },
    /// Check for or install a new WoWForge release from GitHub
    SelfUpdate {
        /// Only check without downloading/installing
        #[arg(long)]
        check: bool,
    },
    /// List recent available versions for an installed addon (for browsing/rollback)
    Versions {
        addon: String,
        #[arg(long, default_value = "retail")]
        flavor: String,
    },
    /// Create a timestamped backup zip of a flavor's WTF directory
    BackupWtf {
        #[arg(long, default_value = "retail")]
        flavor: String,
    },
    /// Restore a saved WTF backup zip (creates an automatic pre-restore safety backup first)
    RestoreWtf {
        backup: PathBuf,
        #[arg(long, default_value = "retail")]
        flavor: String,
    },
    /// Scan (and optionally back up + clean) orphaned SavedVariables files in WTF/
    CleanSavedVars {
        #[arg(long, default_value = "retail")]
        flavor: String,
        /// Actually delete detected orphaned files (after creating a full WTF backup)
        #[arg(long)]
        apply: bool,
    },
    /// Export a flavor's installed addon list as a compact WF1 share code or JSON file
    Export {
        #[arg(long, default_value = "retail")]
        flavor: String,
        /// Output a compact WF1:... share code instead of pretty JSON
        #[arg(long)]
        code: bool,
        /// Optional output file path (defaults to stdout)
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Import an addon list from a WF1:... share code or exported JSON file and install missing addons
    Import {
        /// WF1:... share code or path to an exported JSON file
        source: String,
        #[arg(long, default_value = "retail")]
        flavor: String,
    },
    /// Register (or unregister) WoWForge as the OS handler for curseforge:// browser install links
    RegisterUri {
        /// Unregister instead of registering
        #[arg(long)]
        disable: bool,
    },
}

fn resolve_flavors(engine: &WoWForgeEngine, opt: Option<&str>) -> Result<Vec<Flavor>> {
    if let Some(s) = opt {
        let f = Flavor::from_cli_str(s).with_context(|| format!("Unknown flavor: {s}"))?;
        return Ok(vec![f]);
    }
    let detected: Vec<Flavor> = engine.detected_flavors().into_iter().map(|d| d.flavor).collect();
    if detected.is_empty() {
        bail!("No World of Warcraft installations found. Add a path in ~/.config/wowforge/config.toml");
    }
    Ok(detected)
}

#[tokio::main]
async fn main() -> Result<()> {
    wowforge_core::self_update::cleanup_old_binaries();
    let cli = Cli::parse();
    let mut engine = WoWForgeEngine::load()?;

    match cli.cmd {
        Cmd::Status { json } => {
            let detected = engine.detected_flavors();
            if json {
                let payload = serde_json::json!({
                    "wow_roots": engine.config.wow_roots,
                    "curseforge_key_configured": !engine.config.curseforge_api_key.trim().is_empty(),
                    "github_token_configured": !engine.config.github_token.trim().is_empty(),
                    "last_check": engine.state.last_check,
                    "flavors": detected.iter().map(|d| {
                        let list = engine.state.flavors.get(&d.flavor).map(|v| v.as_slice()).unwrap_or(&[]);
                        let updates = list.iter().filter(|a| a.has_update()).count();
                        serde_json::json!({
                            "flavor": d.flavor.cli_name(),
                            "label": d.flavor.label(),
                            "game_version": d.game_version,
                            "path": d.addons_dir,
                            "addons": list.len(),
                            "updates": updates,
                        })
                    }).collect::<Vec<_>>(),
                });
                println!("{}", serde_json::to_string_pretty(&payload)?);
            } else {
                println!(
                    "CurseForge API key: {}",
                    if engine.config.curseforge_api_key.trim().is_empty() {
                        "not set (using GitHub/WoWI/TukUI + fallback)"
                    } else {
                        "configured"
                    }
                );
                for d in detected {
                    let list = engine.state.flavors.get(&d.flavor).map(|v| v.as_slice()).unwrap_or(&[]);
                    let updates = list.iter().filter(|a| a.has_update()).count();
                    let opt_out = list
                        .iter()
                        .filter(|a| a.allow_cf_distribution == Some(false))
                        .count();
                    let ver_tag = d
                        .game_version
                        .as_deref()
                        .map(|v| format!(" (WoW {v})"))
                        .unwrap_or_default();
                    println!(
                        "  {:12} | {:3} addons ({} updates, {} CF opt-out){} | {}",
                        d.flavor.label(),
                        list.len(),
                        updates,
                        opt_out,
                        ver_tag,
                        d.addons_dir.display()
                    );
                }
            }
        }
        Cmd::Scan { flavor } => {
            for f in resolve_flavors(&engine, flavor.as_deref())? {
                let list = engine.scan_flavor(f)?;
                println!("{}: {} addons scanned", f.label(), list.len());
            }
        }
        Cmd::ImportCf => {
            let n = engine.import_curseforge_instances()?;
            println!("Imported/merged {n} addon entries from CurseForge App.");
        }
        Cmd::Check { flavor } => {
            for f in resolve_flavors(&engine, flavor.as_deref())? {
                let count = engine.check_updates(f).await?;
                let inst_ver = engine.installed_game_version_for(f);
                println!("=== {} ({count} updates) ===", f.label());
                if let Some(list) = engine.state.flavors.get(&f) {
                    for a in list.iter().filter(|a| a.has_update()) {
                        let u = a.latest_update.as_ref().unwrap();
                        let mode = if u.download_url.is_some() {
                            if u.via_fallback {
                                format!("DIRECT via {}", u.provider.label())
                            } else {
                                format!("DIRECT ({})", u.provider.label())
                            }
                        } else {
                            "BROWSER (CF opt-out)".into()
                        };
                        let mismatch_tag = if a.has_game_version_mismatch(inst_ver.as_deref()) {
                            format!(
                                " [PATCH MISMATCH: targets {}]",
                                u.target_game_version.as_deref().unwrap_or("newer")
                            )
                        } else {
                            String::new()
                        };
                        println!(
                            "  {:32} {} -> {}  [{}]{}",
                            a.name, a.version, u.latest_version, mode, mismatch_tag
                        );
                    }
                }
            }
            for warn in wowforge_core::resilience::global_provider_health().active_warnings() {
                eprintln!("  [WARN] {warn}");
            }
        }
        Cmd::Update {
            flavor,
            addon,
            force,
        } => {
            for f in resolve_flavors(&engine, flavor.as_deref())? {
                engine.check_updates(f).await?;
                let guard = !force && engine.should_warn_mismatch(f);
                let inst_ver = engine.installed_game_version_for(f);
                let mut skipped_mismatch = 0usize;
                let targets: Vec<String> = engine
                    .state
                    .flavors
                    .get(&f)
                    .map(|list| {
                        list.iter()
                            .filter(|a| {
                                let eligible = a.has_update()
                                    && a.latest_update
                                        .as_ref()
                                        .and_then(|u| u.download_url.as_ref())
                                        .is_some()
                                    && match &addon {
                                        Some(q) => {
                                            a.id.eq_ignore_ascii_case(q)
                                                || a.name.eq_ignore_ascii_case(q)
                                                || a.primary_folder.eq_ignore_ascii_case(q)
                                        }
                                        None => true,
                                    };
                                if eligible && guard && a.has_game_version_mismatch(inst_ver.as_deref()) {
                                    skipped_mismatch += 1;
                                    return false;
                                }
                                eligible
                            })
                            .map(|a| a.id.clone())
                            .collect()
                    })
                    .unwrap_or_default();

                if skipped_mismatch > 0 {
                    eprintln!(
                        "{}: skipped {skipped_mismatch} addon(s) targeting a newer WoW patch (pass --force to update anyway).",
                        f.label()
                    );
                }
                if targets.is_empty() {
                    println!("{}: no direct updates to install.", f.label());
                    continue;
                }
                for id in targets {
                    match engine.update_addon(f, &id).await {
                        Ok(msg) => println!("  [OK] {msg}"),
                        Err(e) => eprintln!("  [ERR] {id}: {e}"),
                    }
                }
            }
        }
        Cmd::Reinstall { addon, flavor } => {
            let f = Flavor::from_cli_str(&flavor).context("Invalid flavor")?;
            let target_id = engine
                .state
                .flavors
                .get(&f)
                .and_then(|list| {
                    list.iter().find(|a| {
                        a.id.eq_ignore_ascii_case(&addon)
                            || a.name.eq_ignore_ascii_case(&addon)
                            || a.primary_folder.eq_ignore_ascii_case(&addon)
                    })
                })
                .map(|a| a.id.clone())
                .with_context(|| format!("Addon '{addon}' not found in {}", f.label()))?;
            let msg = engine.reinstall_addon(f, &target_id).await?;
            println!("{msg}");
        }
        Cmd::SwitchProvider {
            addon,
            provider,
            flavor,
        } => {
            let f = Flavor::from_cli_str(&flavor).context("Invalid flavor")?;
            let next = match provider.to_ascii_lowercase().as_str() {
                "cf" | "curseforge" => ProviderKind::CurseForge,
                "gh" | "github" => ProviderKind::GitHub,
                "wowi" | "wowinterface" => ProviderKind::WoWInterface,
                "tukui" | "elvui" => ProviderKind::TukUI,
                _ => bail!("Unknown provider '{provider}' (use curseforge, github, wowi, or tukui)"),
            };
            let target_id = engine
                .state
                .flavors
                .get(&f)
                .and_then(|list| {
                    list.iter().find(|a| {
                        a.id.eq_ignore_ascii_case(&addon)
                            || a.name.eq_ignore_ascii_case(&addon)
                            || a.primary_folder.eq_ignore_ascii_case(&addon)
                    })
                })
                .map(|a| a.id.clone())
                .with_context(|| format!("Addon '{addon}' not found in {}", f.label()))?;
            let msg = engine.switch_addon_provider(f, &target_id, next)?;
            println!("{msg}");
        }
        Cmd::Companion { mode } => {
            let enable = match mode.to_ascii_lowercase().as_str() {
                "on" | "true" | "1" | "enable" => true,
                "off" | "false" | "0" | "disable" => false,
                _ => bail!("Expected 'on' or 'off'"),
            };
            engine.config.enable_companion_addon = enable;
            engine.config.save()?;
            let n = engine.sync_companion_for_all_flavors();
            if enable {
                println!(
                    "Enabled WoWForge_Companion across {n} flavor(s). Type /wowforge in-game to see pending updates."
                );
            } else {
                println!("Removed WoWForge_Companion from {n} flavor(s).");
            }
        }
        Cmd::Categories => {
            let cats = engine.browse_categories().await?;
            if cats.is_empty() {
                println!("No categories returned (is your CurseForge API key configured?).");
            } else {
                for c in cats {
                    println!("  {:5} | {}", c.id, c.name);
                }
            }
        }
        Cmd::Search {
            query,
            flavor,
            source,
            category,
        } => {
            let f = Flavor::from_cli_str(&flavor).context("Invalid flavor")?;
            let src = match source.as_deref().map(|s| s.to_ascii_lowercase()).as_deref() {
                Some("cf" | "curseforge") => Some(ProviderKind::CurseForge),
                Some("wowi" | "wowinterface") => Some(ProviderKind::WoWInterface),
                Some("tukui" | "elvui") => Some(ProviderKind::TukUI),
                _ => None,
            };
            let q = query.unwrap_or_default();
            let results = engine
                .search_browse(&q, f, src, category, BrowseSort::Popularity)
                .await?;
            if results.is_empty() {
                println!("No results found.");
            } else {
                for r in results.iter().take(25) {
                    println!(
                        "{:24} | {:32} | {:14} | {} ({})",
                        r.external_id, r.name, r.latest_version, r.author, r.provider.label()
                    );
                }
            }
        }
        Cmd::Install { target, flavor } => {
            let f = Flavor::from_cli_str(&flavor).context("Invalid flavor")?;
            let path = PathBuf::from(&target);
            if path.is_file() && target.to_ascii_lowercase().ends_with(".zip") {
                let msg = engine.install_local_zip(f, &path, None)?;
                println!("{msg}");
                return Ok(());
            }
            if let Some(cf_uri) = wowforge_core::uri_handler::parse_curseforge_uri(&target) {
                let resolved = engine.resolve_curseforge_uri(&cf_uri, f).await?;
                let target_f = resolved.recommended_flavor;
                let msg = engine.install_search_result(target_f, &resolved.item).await?;
                println!("{msg} ({})", target_f.label());
                return Ok(());
            }
            if target.starts_with("http://") || target.starts_with("https://") {
                let results = engine.search(&target, f, None).await?;
                let item = results
                    .into_iter()
                    .next()
                    .context("No installable addon resolved from URL")?;
                let msg = engine.install_search_result(f, &item).await?;
                println!("{msg}");
                return Ok(());
            }
            if let Some(repo) = target.strip_prefix("gh:") {
                let gh = GitHubClient::new(&engine.http, &engine.config.github_token);
                let item = gh.inspect_repo(repo, f).await?;
                let msg = engine.install_search_result(f, &item).await?;
                println!("{msg}");
            } else if let Some(wid_s) = target.strip_prefix("wowi:") {
                let wid: u32 = wid_s.parse().context("Invalid WoWI numeric ID")?;
                let wowi = WowiClient::new(&engine.http);
                let det = wowi.get_details(wid).await?.context("WoWI addon not found")?;
                let item = wowforge_core::model::SearchResult {
                    provider: ProviderKind::WoWInterface,
                    external_id: format!("wowi:{wid}"),
                    name: det.title,
                    author: det.author.unwrap_or_default(),
                    summary: det.description.unwrap_or_default(),
                    download_count: 0,
                    latest_version: det.version.unwrap_or_default(),
                    website_url: Some(format!("https://www.wowinterface.com/downloads/info{wid}.html")),
                    curseforge_id: None,
                    curseforge_slug: None,
                    github_repo: None,
                    wowi_id: Some(wid),
                    tukui_slug: None,
                    allow_distribution: true,
                    direct_download_url: det.download_uri,
                    file_name: det.file_name,
                    file_id: Some(wid),
                    required_dependency_cf_ids: Vec::new(),
                    funding_links: Vec::new(),
                    categories: Vec::new(),
                };
                let msg = engine.install_search_result(f, &item).await?;
                println!("{msg}");
            } else if let Some(slug) = target.strip_prefix("tukui:") {
                let tukui = TukuiClient::new(&engine.http);
                let results = tukui.search(slug).await?;
                let item = results
                    .into_iter()
                    .find(|r| r.tukui_slug.as_deref().map(|s| s.eq_ignore_ascii_case(slug)).unwrap_or(false))
                    .context("TukUI slug not found")?;
                let msg = engine.install_search_result(f, &item).await?;
                println!("{msg}");
            } else if let Some(cf_s) = target.strip_prefix("cf:") {
                let cf_id: u32 = cf_s.parse().context("Invalid CurseForge numeric ID")?;
                let cf = CurseForgeClient::new(&engine.http, &engine.config.curseforge_api_key);
                let mods = cf.get_mods(&[cf_id]).await?;
                let m = mods.get(&cf_id).context("CurseForge mod not found (is API key set?)")?;
                let files = cf.get_mod_files(cf_id, f).await?;
                let best = wowforge_core::providers::curseforge::pick_best_cf_file(
                    &files,
                    f,
                    Default::default(),
                )
                .context("No file matching this WoW flavor")?;
                let allow_dist = m.allow_mod_distribution.unwrap_or(true);
                let item = wowforge_core::model::SearchResult {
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
                    latest_version: best.display_name.clone().unwrap_or_else(|| best.file_name.clone()),
                    website_url: m.links.as_ref().and_then(|l| l.website_url.clone()),
                    curseforge_id: Some(cf_id),
                    curseforge_slug: Some(m.slug.clone()),
                    github_repo: m.links.as_ref().and_then(|l| {
                        l.source_url
                            .as_deref()
                            .and_then(wowforge_core::providers::extract_github_repo)
                            .or_else(|| {
                                l.issues_url
                                    .as_deref()
                                    .and_then(wowforge_core::providers::extract_github_repo)
                            })
                    }),
                    wowi_id: None,
                    tukui_slug: None,
                    allow_distribution: allow_dist,
                    direct_download_url: if allow_dist { best.download_url.clone() } else { None },
                    file_name: Some(best.file_name.clone()),
                    file_id: Some(best.id),
                    required_dependency_cf_ids: required_cf_dep_ids(&best),
                    funding_links: Vec::new(),
                    categories: m
                        .categories
                        .as_ref()
                        .map(|cs| cs.iter().map(|c| c.name.clone()).collect())
                        .unwrap_or_default(),
                };
                let msg = engine.install_search_result(f, &item).await?;
                println!("{msg}");
            } else {
                bail!("Target must be a .zip file or start with cf:, gh:, wowi:, or tukui:");
            }
        }
        Cmd::Remove { addon, flavor } => {
            let f = Flavor::from_cli_str(&flavor).context("Invalid flavor")?;
            let target_id = engine
                .state
                .flavors
                .get(&f)
                .and_then(|list| {
                    list.iter().find(|a| {
                        a.id.eq_ignore_ascii_case(&addon)
                            || a.name.eq_ignore_ascii_case(&addon)
                            || a.primary_folder.eq_ignore_ascii_case(&addon)
                    })
                })
                .map(|a| a.id.clone())
                .with_context(|| format!("Addon '{addon}' not found in {}", f.label()))?;
            let msg = engine.remove_addon(f, &target_id)?;
            println!("{msg}");
        }
        Cmd::SetKey { key } => {
            let cf = CurseForgeClient::new(&engine.http, &key);
            cf.test_key().await?;
            engine.config.curseforge_api_key = key.trim().to_string();
            engine.config.save()?;
            println!("CurseForge API key verified and saved to {}", wowforge_core::config::Config::config_path().display());
        }
        Cmd::SetGithubToken { token } => {
            engine.config.github_token = token.trim().to_string();
            engine.config.save()?;
            println!("GitHub token saved.");
        }
        Cmd::AutoUpdate { mode } => {
            let enable = match mode.to_ascii_lowercase().as_str() {
                "on" | "true" | "1" | "enable" => true,
                "off" | "false" | "0" | "disable" => false,
                _ => bail!("Expected 'on' or 'off'"),
            };
            engine.config.auto_update_enabled = enable;
            engine.config.save()?;
            println!(
                "Global auto-update: {}",
                if enable { "ON" } else { "OFF" }
            );
        }
        Cmd::AutoUpdateAddon {
            addon,
            mode,
            flavor,
        } => {
            let enable = match mode.to_ascii_lowercase().as_str() {
                "on" | "true" | "1" | "enable" => true,
                "off" | "false" | "0" | "disable" => false,
                _ => bail!("Expected 'on' or 'off'"),
            };
            let f = Flavor::from_cli_str(&flavor).context("Invalid flavor")?;
            let list = engine
                .state
                .flavors
                .get_mut(&f)
                .context("Flavor not found")?;
            let item = list
                .iter_mut()
                .find(|a| {
                    a.id.eq_ignore_ascii_case(&addon)
                        || a.name.eq_ignore_ascii_case(&addon)
                        || a.primary_folder.eq_ignore_ascii_case(&addon)
                })
                .with_context(|| format!("Addon '{addon}' not found in {}", f.label()))?;
            item.auto_update_disabled = !enable;
            let name = item.name.clone();
            wowforge_core::config::Config::save_state(&engine.state)?;
            println!(
                "{} ({}): auto-update {}",
                name,
                f.label(),
                if enable { "ON" } else { "OFF (Manual Only)" }
            );
        }
        Cmd::SelfUpdate { check } => {
            let info = wowforge_core::self_update::check_app_update(
                &engine.http,
                &engine.config.github_token,
            )
            .await?;
            if !info.is_newer {
                println!(
                    "WoWForge v{} is already up to date (latest: v{}).",
                    info.current_version, info.latest_version
                );
                return Ok(());
            }
            println!(
                "Update available: v{} -> v{} ({})",
                info.current_version, info.latest_version, info.html_url
            );
            if check {
                return Ok(());
            }
            println!("Downloading, verifying SHA-256, and installing...");
            let bin = if cfg!(target_os = "windows") {
                "wowforge-cli.exe"
            } else {
                "wowforge-cli"
            };
            let installed =
                wowforge_core::self_update::download_and_install_update(&engine.http, &info, bin)
                    .await?;
            println!(
                "Updated WoWForge to v{} at {}",
                info.latest_version,
                installed.display()
            );
        }
        Cmd::Versions { addon, flavor } => {
            let f = Flavor::from_cli_str(&flavor).context("Invalid flavor")?;
            let found = engine
                .state
                .flavors
                .get(&f)
                .and_then(|list| {
                    list.iter().find(|a| {
                        a.id.eq_ignore_ascii_case(&addon)
                            || a.name.eq_ignore_ascii_case(&addon)
                            || a.primary_folder.eq_ignore_ascii_case(&addon)
                    })
                })
                .cloned()
                .with_context(|| format!("Addon '{addon}' not found in {}", f.label()))?;
            let versions = engine.list_addon_versions(f, &found).await?;
            if versions.is_empty() {
                println!("No version history available for {} ({}).", found.name, f.label());
            } else {
                println!("=== {} ({}) — {} versions ===", found.name, f.label(), versions.len());
                for v in versions {
                    let cur = if v.is_installed { " *INSTALLED*" } else { "" };
                    let date = v
                        .published_at
                        .map(|d| d.format("%Y-%m-%d").to_string())
                        .unwrap_or_else(|| "          ".into());
                    let dl = if v.download_url.is_some() { "DIRECT" } else { "BROWSER" };
                    println!(
                        "  {} | {:6} | {:7} | {:24} | {}{}",
                        date,
                        v.channel.label(),
                        dl,
                        v.version,
                        v.file_name,
                        cur
                    );
                }
            }
        }
        Cmd::BackupWtf { flavor } => {
            let f = Flavor::from_cli_str(&flavor).context("Invalid flavor")?;
            let dest = engine.backup_wtf(f)?;
            println!("Backed up {} WTF to {}", f.label(), dest.display());
        }
        Cmd::RestoreWtf { backup, flavor } => {
            let f = Flavor::from_cli_str(&flavor).context("Invalid flavor")?;
            let safety = engine.restore_wtf(f, &backup)?;
            if let Some(sb) = safety {
                println!("Safety backup created at {}", sb.display());
            }
            println!("Restored {} WTF from {}", f.label(), backup.display());
        }
        Cmd::CleanSavedVars { flavor, apply } => {
            let f = Flavor::from_cli_str(&flavor).context("Invalid flavor")?;
            engine.scan_flavor(f)?;
            let orphans = engine.scan_orphaned_saved_variables(f);
            if orphans.is_empty() {
                println!("No orphaned SavedVariables found in {}.", f.label());
                return Ok(());
            }
            println!(
                "Found {} orphaned SavedVariables file(s) in {}:",
                orphans.len(),
                f.label()
            );
            for o in &orphans {
                println!("  {} ({:.1} KB)", o.rel_path, o.size_bytes as f64 / 1024.0);
            }
            if apply {
                let paths: Vec<PathBuf> = orphans.into_iter().map(|o| o.path).collect();
                let (removed, backup) = engine.clean_orphaned_saved_variables(f, &paths)?;
                println!(
                    "Removed {removed} file(s). Pre-clean WTF backup saved at {}",
                    backup.display()
                );
            } else {
                println!("Dry run only. Re-run with --apply to back up WTF and delete these files.");
            }
        }
        Cmd::Export { flavor, code, out } => {
            let f = Flavor::from_cli_str(&flavor).context("Invalid flavor")?;
            engine.scan_flavor(f)?;
            let profile = engine.export_flavor_profile(f);
            let body = if code {
                wowforge_core::profile_sync::encode_share_code(&profile)?
            } else {
                wowforge_core::profile_sync::export_profile_json(&profile)?
            };
            if let Some(path) = out {
                std::fs::write(&path, &body)?;
                println!(
                    "Exported {} ({} addons) to {}",
                    f.label(),
                    profile.addons.len(),
                    path.display()
                );
            } else {
                println!("{body}");
            }
        }
        Cmd::Import { source, flavor } => {
            let f = Flavor::from_cli_str(&flavor).context("Invalid flavor")?;
            let p = PathBuf::from(&source);
            let raw = if p.is_file() {
                std::fs::read_to_string(&p)
                    .with_context(|| format!("Failed to read {}", p.display()))?
            } else {
                source
            };
            let profile = wowforge_core::profile_sync::parse_profile_import(&raw)?;
            println!(
                "Importing {} addon(s) into {}...",
                profile.addons.len(),
                f.label()
            );
            let report = engine.import_flavor_profile(f, &profile).await?;
            println!("{}", report.summary_line());
            for name in &report.installed {
                println!("  [INSTALLED] {name}");
            }
            for (name, err) in &report.failed {
                eprintln!("  [FAILED] {name}: {err}");
            }
        }
        Cmd::RegisterUri { disable } => {
            let msg = wowforge_core::uri_handler::set_curseforge_uri_registered(!disable)?;
            println!("{msg}");
        }
    }

    Ok(())
}
