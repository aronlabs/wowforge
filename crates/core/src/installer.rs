use crate::model::{InstalledAddon, LocalZipCandidate};
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use std::collections::BTreeSet;
use std::fs::File;
use std::io::Write;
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

/// Download a URL to a temporary file and return its path.
pub async fn download_to_temp(
    client: &reqwest::Client,
    url: &str,
    hint_name: &str,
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

    let resp = client
        .get(url)
        .send()
        .await
        .with_context(|| format!("Download request failed for {url}"))?;
    if !resp.status().is_success() {
        bail!("HTTP {} downloading {url}", resp.status());
    }
    let bytes = resp.bytes().await?;
    let mut f = File::create(&dest)?;
    f.write_all(&bytes)?;
    Ok(dest)
}

/// Scan `~/Downloads` for recent `.zip` files that contain WoW `.toc` addon folders
/// and match them against currently installed addons.
pub fn scan_downloads_for_addon_zips(
    downloads_dir: &Path,
    installed: &[InstalledAddon],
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
        let Ok(folders) = inspect_addon_zip(&path) else {
            continue;
        };
        if folders.is_empty() {
            continue;
        }
        // Check if at least one folder actually has a .toc (inspect_addon_zip prioritizes toc folders;
        // verify quickly so we don't list random non-WoW zips from ~/Downloads).
        if !zip_contains_toc(&path) {
            continue;
        }

        let matched = installed.iter().find(|addon| {
            addon.folders.iter().any(|f| {
                folders
                    .iter()
                    .any(|zf| zf.eq_ignore_ascii_case(f))
            })
        });

        let modified_at: DateTime<Utc> = meta
            .modified()
            .map(DateTime::<Utc>::from)
            .unwrap_or_else(|_| Utc::now());

        out.push(LocalZipCandidate {
            file_name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string(),
            path,
            size_bytes: meta.len(),
            modified_at,
            detected_folders: folders,
            matched_addon_id: matched.map(|a| a.id.clone()),
            matched_addon_name: matched.map(|a| a.name.clone()),
        });
    }

    out
}

/// Create a timestamped backup `.zip` of a flavor's `WTF/` directory.
pub fn backup_wtf_dir(flavor_dir: &Path, flavor_label: &str) -> Result<PathBuf> {
    let wtf_dir = flavor_dir.join("WTF");
    if !wtf_dir.is_dir() {
        bail!("WTF directory not found at {}", wtf_dir.display());
    }
    let backup_dir = dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("wowforge/backups");
    std::fs::create_dir_all(&backup_dir)?;

    let stamp = Utc::now().format("%Y%m%d-%H%M%S");
    let dest = backup_dir.join(format!("WTF-{}-{}.zip", flavor_label.to_lowercase(), stamp));
    let file = File::create(&dest)?;
    let mut writer = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);

    add_dir_to_zip(&mut writer, &wtf_dir, &wtf_dir, options)?;
    writer.finish()?;
    Ok(dest)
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

fn zip_contains_toc(zip_path: &Path) -> bool {
    let Ok(file) = File::open(zip_path) else {
        return false;
    };
    let Ok(mut archive) = ZipArchive::new(file) else {
        return false;
    };
    for i in 0..archive.len() {
        if let Ok(entry) = archive.by_index(i) {
            if entry.name().to_ascii_lowercase().ends_with(".toc") {
                return true;
            }
        }
    }
    false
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
