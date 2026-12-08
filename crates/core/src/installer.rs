use crate::model::{Flavor, InstalledAddon, LocalZipCandidate};
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use zip::ZipArchive;

/// Inspect a `.zip` archive and return the top-level addon folders that contain a `.toc` file.
pub fn inspect_addon_zip(zip_path: &Path) -> Result<Vec<String>> {
    let file = File::open(zip_path)
        .with_context(|| format!("Failed to open archive {}", zip_path.display()))?;
    let mut archive = ZipArchive::new(file)
        .with_context(|| format!("Not a valid zip archive: {}", zip_path.display()))?;

    let mut toc_folders = BTreeSet::new();
    let mut all_top_folders = BTreeSet::new();

    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        let Some(rel) = safe_rel_path(entry.name()) else {
            continue;
        };
        let comps: Vec<String> = rel
            .components()
            .filter_map(|c| match c {
                Component::Normal(s) => Some(s.to_string_lossy().to_string()),
                _ => None,
            })
            .collect();
        if comps.is_empty() {
            continue;
        }
        let top = &comps[0];
        if top == "__MACOSX" || top.starts_with('.') {
            continue;
        }
        if comps.len() >= 2 {
            all_top_folders.insert(top.clone());
            if comps.len() == 2 && comps[1].to_ascii_lowercase().ends_with(".toc") {
                toc_folders.insert(top.clone());
            }
            // Handle single-wrapper GitHub zips like `Addon-1.0/Addon/Addon.toc`
            if comps.len() == 3 && comps[2].to_ascii_lowercase().ends_with(".toc") {
                toc_folders.insert(comps[1].clone());
            }
        }
    }

    if !toc_folders.is_empty() {
        Ok(toc_folders.into_iter().collect())
    } else {
        Ok(all_top_folders.into_iter().collect())
    }
}

/// Safely extract a WoW addon `.zip` archive into `addons_dir`, removing ONLY
/// the previous folders belonging to this addon (never touching `WTF/` or other addons).
/// Returns the list of installed addon folder names.
pub fn install_zip_to_addons_dir(
    zip_path: &Path,
    addons_dir: &Path,
    old_folders: &[String],
) -> Result<Vec<String>> {
    std::fs::create_dir_all(addons_dir)
        .with_context(|| format!("Cannot create AddOns dir {}", addons_dir.display()))?;

    let file = File::open(zip_path)?;
    let mut archive = ZipArchive::new(file)?;

    // Detect whether the archive wraps all addon dirs inside a single top-level directory
    // (common with GitHub source archives, e.g. `MyAddon-1.2.0/MyAddon/MyAddon.toc`).
    let strip_prefix = detect_single_wrapper(&mut archive)?;

    // Stage extraction into a temp directory inside AddOns so replacement is fast & atomic.
    let stage_name = format!(
        ".wowforge-stage-{}",
        Utc::now().timestamp_nanos_opt().unwrap_or(0)
    );
    let stage_dir = addons_dir.join(stage_name);
    std::fs::create_dir_all(&stage_dir)?;

    let extract_res = (|| -> Result<Vec<String>> {
        let mut new_folders = BTreeSet::new();

        for i in 0..archive.len() {
            let mut entry = archive.by_index(i)?;
            let Some(mut rel) = safe_rel_path(entry.name()) else {
                continue;
            };
            if let Some(ref prefix) = strip_prefix {
                if let Ok(stripped) = rel.strip_prefix(prefix) {
                    rel = stripped.to_path_buf();
                } else {
                    continue;
                }
            }
            let first = rel.components().next().and_then(|c| match c {
                Component::Normal(s) => Some(s.to_string_lossy().to_string()),
                _ => None,
            });
            let Some(top_folder) = first else {
                continue;
            };
            if top_folder == "__MACOSX" || top_folder.starts_with('.') {
                continue;
            }
            // Skip stray root-level README/LICENSE files outside addon folders
            if rel.components().count() == 1 && !entry.is_dir() {
                continue;
            }
            new_folders.insert(top_folder);

            let out_path = stage_dir.join(&rel);
            if entry.is_dir() {
                std::fs::create_dir_all(&out_path)?;
            } else {
                if let Some(parent) = out_path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let mut out_file = File::create(&out_path)?;
                std::io::copy(&mut entry, &mut out_file)?;
            }
        }

        if new_folders.is_empty() {
            bail!("Archive did not contain any valid WoW addon folders");
        }

        // Remove old folders owned by this addon + any conflicting folders being replaced.
        let mut to_remove: BTreeSet<String> = old_folders.iter().cloned().collect();
        for f in &new_folders {
            to_remove.insert(f.clone());
        }
        for folder in &to_remove {
            if folder.is_empty()
                || folder.contains('/')
                || folder.contains('\\')
                || folder == "."
                || folder == ".."
            {
                continue;
            }
            let target = addons_dir.join(folder);
            if target.exists() {
                retry_fs(|| std::fs::remove_dir_all(&target)).with_context(|| {
                    format!("Failed to replace existing addon folder {}", target.display())
                })?;
            }
        }

        // Move staged addon folders into place.
        for folder in &new_folders {
            let src = stage_dir.join(folder);
            let dst = addons_dir.join(folder);
            if src.exists() {
                retry_fs(|| std::fs::rename(&src, &dst)).with_context(|| {
                    format!("Failed to move {} -> {}", src.display(), dst.display())
                })?;
            }
        }

        Ok(new_folders.into_iter().collect())
    })();

    let _ = std::fs::remove_dir_all(&stage_dir);
    extract_res
}

/// Remove an addon's folders from `addons_dir` safely.
pub fn remove_addon_folders(addons_dir: &Path, folders: &[String]) -> Result<usize> {
    let mut removed = 0;
    for folder in folders {
        if folder.is_empty()
            || folder.contains('/')
            || folder.contains('\\')
            || folder == "."
            || folder == ".."
        {
            continue;
        }
        let target = addons_dir.join(folder);
        if target.is_dir() {
            std::fs::remove_dir_all(&target)?;
            removed += 1;
        }
    }
    Ok(removed)
}

/// Download a URL to a temporary file with automatic retry/backoff and optional GitHub PAT auth.
pub async fn download_to_temp_with_auth(
    client: &reqwest::Client,
    url: &str,
    hint_name: &str,
    github_token: Option<&str>,
) -> Result<PathBuf> {
    let cache_dir = dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("wowforge/downloads");
    std::fs::create_dir_all(&cache_dir)?;

    let safe_name: String = hint_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let file_name = if safe_name.ends_with(".zip") {
        safe_name
    } else {
        format!("{safe_name}.zip")
    };
    let dest = cache_dir.join(format!(
        "{}-{}",
        Utc::now().timestamp_millis(),
        file_name
    ));

    let is_gh_api_asset = url.contains("api.github.com/") && url.contains("/releases/assets/");
    let backoffs_ms = [500u64, 1500, 3000];
    let mut last_err: Option<anyhow::Error> = None;

    for attempt in 0..=backoffs_ms.len() {
        let mut req = client.get(url).header(
            "User-Agent",
            format!("wowforge/{}", crate::self_update::CURRENT_VERSION),
        );
        if is_gh_api_asset {
            req = req.header("Accept", "application/octet-stream");
            if let Some(tok) = github_token.map(str::trim).filter(|t| !t.is_empty()) {
                req = req.header("Authorization", format!("Bearer {tok}"));
            }
        }

        match req.send().await {
            Ok(resp) => {
                let status = resp.status();
                if status.is_success() {
                    match resp.bytes().await {
                        Ok(bytes) => {
                            let mut f = File::create(&dest)?;
                            f.write_all(&bytes)?;
                            return Ok(dest);
                        }
                        Err(e) => {
                            last_err = Some(e.into());
                        }
                    }
                } else if status.is_server_error() || status.as_u16() == 429 {
                    last_err = Some(anyhow::anyhow!("HTTP {status} downloading {url}"));
                } else {
                    // Non-retryable client error (e.g. 403/404/410 expired CDN link)
                    bail!("HTTP {status} downloading {url}");
                }
            }
            Err(e) => {
                last_err = Some(anyhow::Error::new(e).context(format!("Download request failed for {url}")));
            }
        }

        if let Some(&delay) = backoffs_ms.get(attempt) {
            tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
        }
    }

    Err(last_err.unwrap_or_else(|| anyhow::anyhow!("Download failed for {url}")))
}

/// Download a URL to a temporary file and return its path (with automatic retry).
pub async fn download_to_temp(
    client: &reqwest::Client,
    url: &str,
    hint_name: &str,
) -> Result<PathBuf> {
    download_to_temp_with_auth(client, url, hint_name, None).await
}

/// Scan `~/Downloads` for recent `.zip` files that contain WoW `.toc` addon folders,
/// inspect their `## Interface:` headers for supported WoW flavors, and match them across
/// ALL installed flavors so e.g. Forever-only zips are never mis-targeted to Retail.
pub fn scan_downloads_for_addon_zips(
    downloads_dir: &Path,
    all_flavors: &BTreeMap<Flavor, Vec<InstalledAddon>>,
    active_flavor: Flavor,
) -> Vec<LocalZipCandidate> {
    let Ok(rd) = std::fs::read_dir(downloads_dir) else {
        return Vec::new();
    };

    let mut zips: Vec<(PathBuf, std::fs::Metadata)> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.is_file()
                && p.extension()
                    .and_then(|x| x.to_str())
                    .map(|x| x.eq_ignore_ascii_case("zip"))
                    .unwrap_or(false)
            {
                let meta = e.metadata().ok()?;
                Some((p, meta))
            } else {
                None
            }
        })
        .collect();

    // Newest first, inspect top 25 zips to keep UI instant
    zips.sort_by(|a, b| {
        let am = a.1.modified().ok();
        let bm = b.1.modified().ok();
        bm.cmp(&am)
    });
    zips.truncate(25);

    let mut out = Vec::new();
    for (path, meta) in zips {
        let Ok((folders, supported_flavors, has_toc)) = inspect_addon_zip_details(&path) else {
            continue;
        };
        if !has_toc || folders.is_empty() {
            continue;
        }

        // Helper to find matching installed addon inside one flavor
        let find_in = |fl: Flavor| -> Option<&InstalledAddon> {
            all_flavors.get(&fl)?.iter().find(|addon| {
                addon
                    .folders
                    .iter()
                    .any(|f| folders.iter().any(|zf| zf.eq_ignore_ascii_case(f)))
            })
        };

        let active_supported =
            supported_flavors.is_empty() || supported_flavors.contains(&active_flavor);

        // Prefer matching inside active flavor ONLY if the zip supports active flavor;
        // otherwise search across all other installed flavors!
        let mut matched_flavor: Option<Flavor> = None;
        let mut matched_addon: Option<&InstalledAddon> = None;

        if active_supported {
            if let Some(a) = find_in(active_flavor) {
                matched_flavor = Some(active_flavor);
                matched_addon = Some(a);
            }
        }
        if matched_addon.is_none() {
            for &fl in all_flavors.keys() {
                if !supported_flavors.is_empty() && !supported_flavors.contains(&fl) {
                    continue;
                }
                if let Some(a) = find_in(fl) {
                    matched_flavor = Some(fl);
                    matched_addon = Some(a);
                    break;
                }
            }
        }
        // Last resort: folder match in any flavor even if `.toc` lacked Interface line
        if matched_addon.is_none() {
            for &fl in all_flavors.keys() {
                if let Some(a) = find_in(fl) {
                    matched_flavor = Some(fl);
                    matched_addon = Some(a);
                    break;
                }
            }
        }

        let recommended_flavor = matched_flavor
            .or_else(|| {
                if active_supported {
                    Some(active_flavor)
                } else {
                    supported_flavors
                        .iter()
                        .copied()
                        .find(|f| all_flavors.contains_key(f))
                        .or_else(|| supported_flavors.first().copied())
                }
            })
            .or(Some(active_flavor));

        let modified_at: DateTime<Utc> = meta
            .modified()
            .map(DateTime::<Utc>::from)
            .unwrap_or_else(|_| Utc::now());

        let file_name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let already_installed = matched_addon
            .and_then(|a| a.file_name_on_disk.as_deref())
            .map(|disk| disk.eq_ignore_ascii_case(&file_name))
            .unwrap_or(false);

        out.push(LocalZipCandidate {
            file_name,
            path,
            size_bytes: meta.len(),
            modified_at,
            detected_folders: folders,
            supported_flavors,
            recommended_flavor,
            matched_addon_id: matched_addon.map(|a| a.id.clone()),
            matched_addon_name: matched_addon.map(|a| a.name.clone()),
            matched_flavor,
            already_installed,
        });
    }

    out
}

/// Inspect a `.zip` and return `(top_folders, supported_flavors_from_toc, has_any_toc)`.
pub fn inspect_addon_zip_details(zip_path: &Path) -> Result<(Vec<String>, Vec<Flavor>, bool)> {
    let folders = inspect_addon_zip(zip_path)?;
    let file = File::open(zip_path)?;
    let mut archive = ZipArchive::new(file)?;

    let mut has_toc = false;
    let mut flavors = BTreeSet::new();

    for i in 0..archive.len() {
        let Ok(entry) = archive.by_index(i) else {
            continue;
        };
        let name_lc = entry.name().to_ascii_lowercase();
        if !name_lc.ends_with(".toc") {
            continue;
        }
        has_toc = true;

        // Also inspect standard WoW flavor suffixes in .toc filenames (`_Mainline.toc`, `_Camelot.toc`, etc.)
        if name_lc.ends_with("_mainline.toc") {
            flavors.insert(Flavor::Retail);
        } else if name_lc.ends_with("_camelot.toc") || name_lc.ends_with("_forever.toc") {
            flavors.insert(Flavor::Forever);
        } else if name_lc.ends_with("_vanilla.toc") {
            flavors.insert(Flavor::ClassicEra);
        } else if name_lc.ends_with("_tbc.toc") || name_lc.ends_with("_bcc.toc") {
            flavors.insert(Flavor::ClassicTbc);
        } else if name_lc.ends_with("_cata.toc")
            || name_lc.ends_with("_mists.toc")
            || name_lc.ends_with("_wrath.toc")
        {
            flavors.insert(Flavor::Classic);
        }

        // Read first 4 KB of each .toc for `## Interface:` header lines
        let mut buf = Vec::new();
        let _ = entry.take(4096).read_to_end(&mut buf);
        let text = String::from_utf8_lossy(&buf);
        for line in text.lines() {
            let trimmed = line.trim().trim_start_matches('\u{feff}');
            if !trimmed.starts_with("##") {
                continue;
            }
            let rest = trimmed.trim_start_matches('#').trim();
            if let Some((k, v)) = rest.split_once(':') {
                if k.trim().eq_ignore_ascii_case("interface") {
                    for part in v.split(',') {
                        if let Ok(num) = part.trim().parse::<u32>() {
                            if let Some(fl) = Flavor::from_toc_interface(num) {
                                flavors.insert(fl);
                            }
                        }
                    }
                }
            }
        }
    }

    Ok((folders, flavors.into_iter().collect(), has_toc))
}

/// Metadata about a saved WTF backup `.zip` in WoWForge's backups folder.
#[derive(Debug, Clone)]
pub struct WtfBackupEntry {
    pub file_name: String,
    pub path: PathBuf,
    pub flavor_hint: String,
    pub size_bytes: u64,
    pub created_at: DateTime<Utc>,
}

/// An apparently orphaned SavedVariables `.lua` or `.lua.bak` file under `WTF/`.
#[derive(Debug, Clone)]
pub struct OrphanedSavedVar {
    pub path: PathBuf,
    pub rel_path: String,
    pub base_name: String,
    pub size_bytes: u64,
}

pub fn wtf_backups_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("wowforge/backups")
}

/// Create a timestamped backup `.zip` of a flavor's `WTF/` directory.
pub fn backup_wtf_dir(flavor_dir: &Path, flavor_label: &str) -> Result<PathBuf> {
    let wtf_dir = flavor_dir.join("WTF");
    if !wtf_dir.is_dir() {
        bail!("WTF directory not found at {}", wtf_dir.display());
    }
    let backup_dir = wtf_backups_dir();
    std::fs::create_dir_all(&backup_dir)?;

    let stamp = Utc::now().format("%Y%m%d-%H%M%S");
    let safe_label: String = flavor_label
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let dest = backup_dir.join(format!("WTF-{}-{}.zip", safe_label.trim_matches('-'), stamp));
    let file = File::create(&dest)?;
    let mut writer = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);

    add_dir_to_zip(&mut writer, &wtf_dir, &wtf_dir, options)?;
    writer.finish()?;
    Ok(dest)
}

/// List saved `WTF/` backup `.zip` files, newest first.
pub fn list_wtf_backups() -> Vec<WtfBackupEntry> {
    let dir = wtf_backups_dir();
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if !fname.to_ascii_lowercase().ends_with(".zip") || !fname.starts_with("WTF-") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let created_at: DateTime<Utc> = meta
            .modified()
            .map(DateTime::<Utc>::from)
            .unwrap_or_else(|_| Utc::now());
        // Extract flavor hint from `WTF-<flavor>-YYYYMMDD-HHMMSS.zip`
        let inner = fname
            .strip_prefix("WTF-")
            .unwrap_or(fname)
            .strip_suffix(".zip")
            .unwrap_or(fname);
        let flavor_hint = inner
            .rsplitn(3, '-')
            .last()
            .unwrap_or("unknown")
            .to_string();
        out.push(WtfBackupEntry {
            file_name: fname.to_string(),
            path,
            flavor_hint,
            size_bytes: meta.len(),
            created_at,
        });
    }
    out.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    out
}

/// Restore a `WTF/` backup zip into `flavor_dir`, automatically creating a pre-restore safety
/// backup of the current `WTF/` directory first. Returns the safety backup path if created.
pub fn restore_wtf_backup(
    backup_zip: &Path,
    flavor_dir: &Path,
    flavor_label: &str,
) -> Result<Option<PathBuf>> {
    if !backup_zip.is_file() {
        bail!("Backup archive not found: {}", backup_zip.display());
    }
    if !flavor_dir.is_dir() {
        bail!("WoW flavor directory not found: {}", flavor_dir.display());
    }

    // 1. Validate archive contains WTF entries before touching anything
    let file = File::open(backup_zip)?;
    let mut archive = ZipArchive::new(file)?;
    let mut has_wtf_entries = false;
    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        if let Some(rel) = safe_rel_path(entry.name()) {
            if let Some(Component::Normal(first)) = rel.components().next() {
                if first.to_string_lossy().eq_ignore_ascii_case("WTF") {
                    has_wtf_entries = true;
                    break;
                }
            }
        }
    }
    if !has_wtf_entries {
        bail!("Archive does not look like a WoWForge WTF backup (missing WTF/ prefix)");
    }

    // 2. Stage extraction into a temp dir next to WTF/
    let stage_dir = flavor_dir.join(format!(
        ".wowforge-wtf-restore-{}",
        Utc::now().timestamp_nanos_opt().unwrap_or(0)
    ));
    std::fs::create_dir_all(&stage_dir)?;

    let extract_res = (|| -> Result<PathBuf> {
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i)?;
            let Some(rel) = safe_rel_path(entry.name()) else {
                continue;
            };
            let first = rel.components().next().and_then(|c| match c {
                Component::Normal(s) => Some(s.to_string_lossy().to_string()),
                _ => None,
            });
            if !matches!(first.as_deref(), Some(f) if f.eq_ignore_ascii_case("WTF")) {
                continue;
            }
            let out_path = stage_dir.join(&rel);
            if entry.is_dir() {
                std::fs::create_dir_all(&out_path)?;
            } else {
                if let Some(parent) = out_path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let mut out = File::create(&out_path)?;
                std::io::copy(&mut entry, &mut out)?;
            }
        }
        let staged_wtf = stage_dir.join("WTF");
        if !staged_wtf.is_dir() {
            bail!("Backup archive did not extract a WTF/ folder");
        }
        Ok(staged_wtf)
    })();

    let staged_wtf = match extract_res {
        Ok(p) => p,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&stage_dir);
            return Err(e);
        }
    };

    // 3. Create automatic pre-restore safety backup of current WTF/
    let wtf_dir = flavor_dir.join("WTF");
    let safety_backup = if wtf_dir.is_dir() {
        Some(backup_wtf_dir(flavor_dir, &format!("{flavor_label}-pre-restore"))?)
    } else {
        None
    };

    // 4. Swap staged WTF into place
    if wtf_dir.exists() {
        retry_fs(|| std::fs::remove_dir_all(&wtf_dir))
            .with_context(|| format!("Failed to replace {}", wtf_dir.display()))?;
    }
    retry_fs(|| std::fs::rename(&staged_wtf, &wtf_dir))
        .with_context(|| format!("Failed to move restored WTF into {}", wtf_dir.display()))?;
    let _ = std::fs::remove_dir_all(&stage_dir);

    Ok(safety_backup)
}

/// Delete a saved WTF backup `.zip` (restricted strictly to WoWForge's backups directory).
pub fn delete_wtf_backup(path: &Path) -> Result<()> {
    let backups_dir = std::fs::canonicalize(wtf_backups_dir())
        .unwrap_or_else(|_| wtf_backups_dir());
    let target = std::fs::canonicalize(path)
        .with_context(|| format!("Backup file not found: {}", path.display()))?;
    if !target.starts_with(&backups_dir) || !target.is_file() {
        bail!("Refusing to delete file outside WoWForge backups directory");
    }
    std::fs::remove_file(&target)?;
    Ok(())
}

/// Conservatively scan `WTF/Account/**/SavedVariables/*.lua(.bak)` for files that do not match
/// any installed addon folder name, `.toc` `## SavedVariables` declaration, or `Blizzard_*` file.
pub fn scan_orphaned_saved_variables(
    flavor_dir: &Path,
    addons_dir: &Path,
    installed_addons: &[InstalledAddon],
) -> Vec<OrphanedSavedVar> {
    let wtf_account = flavor_dir.join("WTF").join("Account");
    if !wtf_account.is_dir() {
        return Vec::new();
    }

    // Build known active lowercase names from:
    // 1) All installed folders on disk & their .toc `SavedVariables` / `SavedVariablesPerCharacter`
    // 2) All tracked `installed_addons` folder names
    let mut known_exact: BTreeSet<String> = BTreeSet::new();
    let mut known_folders: Vec<String> = Vec::new();

    for addon in installed_addons {
        for f in &addon.folders {
            let lc = f.to_ascii_lowercase();
            known_exact.insert(lc.clone());
            known_folders.push(lc);
        }
    }

    let disk_tocs = crate::toc::scan_addons_dir(addons_dir);
    for (folder, meta) in &disk_tocs {
        let flc = folder.to_ascii_lowercase();
        known_exact.insert(flc.clone());
        known_folders.push(flc);
        for sv in &meta.saved_variables {
            known_exact.insert(sv.to_ascii_lowercase());
        }
    }

    let is_known_active = |base: &str| -> bool {
        let lc = base.to_ascii_lowercase();
        if lc.starts_with("blizzard_") || lc == "blizzard" {
            return true;
        }
        if known_exact.contains(&lc) {
            return true;
        }
        // Conservative suffix check (e.g., `FooDB`, `Foo_SavedVariables`, `FooSettings`)
        for folder in &known_folders {
            if folder.len() >= 3
                && (lc.starts_with(&format!("{folder}_"))
                    || lc.starts_with(&format!("{folder}-"))
                    || lc == format!("{folder}db")
                    || lc == format!("{folder}saved")
                    || lc == format!("{folder}settings")
                    || lc == format!("{folder}config"))
            {
                return true;
            }
        }
        false
    };

    let mut out = Vec::new();
    collect_orphaned_sv(&wtf_account, &wtf_account, &is_known_active, &mut out);
    out.sort_by(|a, b| {
        a.base_name
            .to_ascii_lowercase()
            .cmp(&b.base_name.to_ascii_lowercase())
            .then(a.rel_path.cmp(&b.rel_path))
    });
    out
}

fn collect_orphaned_sv<F>(
    root: &Path,
    dir: &Path,
    is_known_active: &F,
    out: &mut Vec<OrphanedSavedVar>,
) where
    F: Fn(&str) -> bool,
{
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let in_sv_dir = dir
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.eq_ignore_ascii_case("SavedVariables"))
        .unwrap_or(false);

    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_orphaned_sv(root, &path, is_known_active, out);
        } else if in_sv_dir && path.is_file() {
            let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let lower = fname.to_ascii_lowercase();
            let base = if let Some(b) = lower.strip_suffix(".lua.bak") {
                &fname[..b.len()]
            } else if let Some(b) = lower.strip_suffix(".lua") {
                &fname[..b.len()]
            } else {
                continue;
            };
            if is_known_active(base) {
                continue;
            }
            let base_name = base.to_string();
            let size_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
            let rel_path = path
                .strip_prefix(root)
                .map(|r| r.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|_| fname.to_string());
            out.push(OrphanedSavedVar {
                path,
                rel_path,
                base_name,
                size_bytes,
            });
        }
    }
}

/// Safely delete selected orphaned SavedVariables files after creating a full `WTF/` backup zip.
pub fn clean_orphaned_saved_variables(
    flavor_dir: &Path,
    flavor_label: &str,
    targets: &[PathBuf],
) -> Result<(usize, PathBuf)> {
    if targets.is_empty() {
        bail!("No orphaned SavedVariables files selected");
    }
    let wtf_root = std::fs::canonicalize(flavor_dir.join("WTF"))
        .with_context(|| format!("WTF directory not found in {}", flavor_dir.display()))?;
    let safety_backup = backup_wtf_dir(flavor_dir, &format!("{flavor_label}-pre-clean"))?;

    let mut removed = 0usize;
    for target in targets {
        let Ok(canon) = std::fs::canonicalize(target) else {
            continue;
        };
        if !canon.starts_with(&wtf_root) || !canon.is_file() {
            continue;
        }
        let lower = canon
            .file_name()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if !(lower.ends_with(".lua") || lower.ends_with(".lua.bak")) {
            continue;
        }
        if std::fs::remove_file(&canon).is_ok() {
            removed += 1;
        }
    }
    Ok((removed, safety_backup))
}

fn add_dir_to_zip(
    writer: &mut zip::ZipWriter<File>,
    root: &Path,
    cur: &Path,
    options: zip::write::SimpleFileOptions,
) -> Result<()> {
    for entry in std::fs::read_dir(cur)?.flatten() {
        let path = entry.path();
        let rel = path.strip_prefix(root)?;
        let name = format!("WTF/{}", rel.to_string_lossy().replace('\\', "/"));
        if path.is_dir() {
            add_dir_to_zip(writer, root, &path, options)?;
        } else if path.is_file() {
            writer.start_file(name, options)?;
            let mut f = File::open(&path)?;
            std::io::copy(&mut f, writer)?;
        }
    }
    Ok(())
}

fn detect_single_wrapper(archive: &mut ZipArchive<File>) -> Result<Option<PathBuf>> {
    let mut top_dirs = BTreeSet::new();
    let mut has_depth2_toc = false;
    let mut has_depth3_toc = false;

    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        let Some(rel) = safe_rel_path(entry.name()) else {
            continue;
        };
        let comps: Vec<String> = rel
            .components()
            .filter_map(|c| match c {
                Component::Normal(s) => Some(s.to_string_lossy().to_string()),
                _ => None,
            })
            .collect();
        if comps.is_empty() || comps[0] == "__MACOSX" || comps[0].starts_with('.') {
            continue;
        }
        top_dirs.insert(comps[0].clone());
        if comps.len() == 2 && comps[1].to_ascii_lowercase().ends_with(".toc") {
            has_depth2_toc = true;
        }
        if comps.len() == 3 && comps[2].to_ascii_lowercase().ends_with(".toc") {
            has_depth3_toc = true;
        }
    }

    if !has_depth2_toc && has_depth3_toc && top_dirs.len() == 1 {
        Ok(top_dirs.into_iter().next().map(PathBuf::from))
    } else {
        Ok(None)
    }
}

fn retry_fs<F>(mut f: F) -> std::io::Result<()>
where
    F: FnMut() -> std::io::Result<()>,
{
    let mut last_err = None;
    for attempt in 0..4 {
        match f() {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = Some(e);
                if attempt < 3 {
                    std::thread::sleep(std::time::Duration::from_millis(80 * (attempt + 1)));
                }
            }
        }
    }
    Err(last_err.unwrap())
}

fn safe_rel_path(raw: &str) -> Option<PathBuf> {
    let normalized = raw.replace('\\', "/");
    let mut out = PathBuf::new();
    for comp in Path::new(&normalized).components() {
        match comp {
            Component::Normal(s) => out.push(s),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_zip_slip_paths() {
        assert!(safe_rel_path("../evil.lua").is_none());
        assert!(safe_rel_path("/etc/passwd").is_none());
        assert_eq!(
            safe_rel_path("MyAddon\\MyAddon.toc"),
            Some(PathBuf::from("MyAddon/MyAddon.toc"))
        );
    }
}
