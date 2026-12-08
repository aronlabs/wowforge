use anyhow::{bail, Context, Result};
use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const REPO_SLUG: &str = "aronlabs/wowforge";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppReleaseInfo {
    pub current_version: String,
    pub latest_version: String,
    pub tag_name: String,
    pub is_newer: bool,
    pub html_url: String,
    pub release_notes: String,
    pub asset_name: Option<String>,
    pub asset_url: Option<String>,
    pub sha256_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    html_url: String,
    body: Option<String>,
    draft: bool,
    prerelease: bool,
    assets: Vec<GhAsset>,
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

/// Remove leftover `*.old` binaries left over from a prior Windows self-update.
pub fn cleanup_old_binaries() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(dir) = exe.parent() else {
        return;
    };
    for name in [
        "wowforge-ui.exe.old",
        "wowforge-tray.exe.old",
        "wowforge-cli.exe.old",
        "wowforge-ui.old",
        "wowforge-tray.old",
        "wowforge-cli.old",
    ] {
        let p = dir.join(name);
        if p.exists() {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Query GitHub Releases (`aronlabs/wowforge`) for the latest stable release.
pub async fn check_app_update(
    client: &reqwest::Client,
    github_token: &str,
) -> Result<AppReleaseInfo> {
    let url = format!("https://api.github.com/repos/{REPO_SLUG}/releases/latest");
    let mut req = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", format!("wowforge/{CURRENT_VERSION}"));
    if !github_token.trim().is_empty() {
        req = req.header("Authorization", format!("Bearer {}", github_token.trim()));
    }

    let resp = req
        .send()
        .await
        .context("Failed to reach GitHub Releases API")?;
    if !resp.status().is_success() {
        bail!("GitHub Releases API returned HTTP {}", resp.status());
    }
    let rel: GhRelease = resp.json().await?;
    if rel.draft || rel.prerelease {
        return Ok(AppReleaseInfo {
            current_version: CURRENT_VERSION.to_string(),
            latest_version: CURRENT_VERSION.to_string(),
            tag_name: rel.tag_name,
            is_newer: false,
            html_url: rel.html_url,
            release_notes: rel.body.unwrap_or_default(),
            asset_name: None,
            asset_url: None,
            sha256_url: None,
        });
    }

    let latest_clean = rel.tag_name.trim().trim_start_matches(['v', 'V']).to_string();
    let is_newer = is_semver_newer(&latest_clean, CURRENT_VERSION);

    let expected_suffix = if cfg!(target_os = "windows") {
        "-windows-x86_64.zip"
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "-macos-arm64.tar.gz"
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        "-macos-x86_64.tar.gz"
    } else {
        "-linux-x86_64.tar.gz"
    };

    let matched = rel
        .assets
        .iter()
        .find(|a| a.name.to_ascii_lowercase().ends_with(expected_suffix));
    let sha_asset = rel
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt"));

    Ok(AppReleaseInfo {
        current_version: CURRENT_VERSION.to_string(),
        latest_version: latest_clean,
        tag_name: rel.tag_name,
        is_newer,
        html_url: rel.html_url,
        release_notes: rel.body.unwrap_or_default(),
        asset_name: matched.map(|a| a.name.clone()),
        asset_url: matched.map(|a| a.browser_download_url.clone()),
        sha256_url: sha_asset.map(|a| a.browser_download_url.clone()),
    })
}

/// Download, verify SHA-256 (when `SHA256SUMS.txt` is provided), extract, and install
/// the updated binaries next to the currently running executable.
/// Returns the path of the updated executable to relaunch.
pub async fn download_and_install_update(
    client: &reqwest::Client,
    info: &AppReleaseInfo,
    relaunch_bin_name: &str,
) -> Result<PathBuf> {
    let asset_url = info
        .asset_url
        .as_deref()
        .context("No prebuilt binary archive attached for this OS in the latest release")?;
    let asset_name = info
        .asset_name
        .as_deref()
        .unwrap_or("wowforge-release-archive");

    let current_exe = std::env::current_exe().context("Could not determine current executable path")?;
    let install_dir = current_exe
        .parent()
        .context("Executable has no parent directory")?
        .to_path_buf();

    let work_dir = dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(format!(
            "wowforge/self-update-{}",
            chrono::Utc::now().timestamp_millis()
        ));
    std::fs::create_dir_all(&work_dir)?;

    let res = async {
        // 1. Download release archive
        let archive_path = work_dir.join(asset_name);
        let resp = client
            .get(asset_url)
            .header("User-Agent", format!("wowforge/{CURRENT_VERSION}"))
            .send()
            .await
            .context("Failed to download release archive")?;
        if !resp.status().is_success() {
            bail!("Failed to download release asset (HTTP {})", resp.status());
        }
        let bytes = resp.bytes().await?;
        std::fs::write(&archive_path, &bytes)?;

        // 2. Verify SHA-256 if SHA256SUMS.txt is attached
        if let Some(ref sha_url) = info.sha256_url {
            if let Ok(r) = client
                .get(sha_url)
                .header("User-Agent", format!("wowforge/{CURRENT_VERSION}"))
                .send()
                .await
            {
                if r.status().is_success() {
                    if let Ok(sums_txt) = r.text().await {
                        if let Some(expected_hex) = find_expected_sha256(&sums_txt, asset_name) {
                            let actual_hex = sha256_hex(&bytes);
                            if !actual_hex.eq_ignore_ascii_case(&expected_hex) {
                                bail!(
                                    "SHA-256 checksum mismatch for {asset_name}! expected {expected_hex}, got {actual_hex}"
                                );
                            }
                        }
                    }
                }
            }
        }

        // 3. Extract binaries into staging dir
        let stage_dir = work_dir.join("stage");
        std::fs::create_dir_all(&stage_dir)?;
        if asset_name.to_ascii_lowercase().ends_with(".zip") {
            extract_zip_binaries(&archive_path, &stage_dir)?;
        } else {
            extract_targz_binaries(&archive_path, &stage_dir)?;
        }

        // 4. Swap binaries safely into `install_dir`
        install_staged_binaries(&stage_dir, &install_dir)?;

        let target_exe = install_dir.join(relaunch_bin_name);
        if target_exe.is_file() {
            Ok(target_exe)
        } else {
            Ok(current_exe)
        }
    }
    .await;

    let _ = std::fs::remove_dir_all(&work_dir);
    res
}

/// Spawn the newly installed executable and return so the caller can exit cleanly.
pub fn spawn_relaunched(exe_path: &Path) -> Result<()> {
    Command::new(exe_path)
        .spawn()
        .with_context(|| format!("Failed to relaunch {}", exe_path.display()))?;
    Ok(())
}

fn extract_targz_binaries(archive_path: &Path, stage_dir: &Path) -> Result<()> {
    let f = File::open(archive_path)?;
    let dec = GzDecoder::new(f);
    let mut ar = tar::Archive::new(dec);
    for entry in ar.entries()? {
        let mut entry = entry?;
        let path = entry.path()?;
        let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if matches!(fname, "wowforge-ui" | "wowforge-tray" | "wowforge-cli") {
            let dest = stage_dir.join(fname);
            let mut out = File::create(&dest)?;
            std::io::copy(&mut entry, &mut out)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755));
            }
        }
    }
    Ok(())
}

fn extract_zip_binaries(archive_path: &Path, stage_dir: &Path) -> Result<()> {
    let f = File::open(archive_path)?;
    let mut zip = zip::ZipArchive::new(f)?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let name = entry.name().replace('\\', "/");
        let fname = name.rsplit('/').next().unwrap_or("");
        if matches!(
            fname.to_ascii_lowercase().as_str(),
            "wowforge-ui.exe" | "wowforge-tray.exe" | "wowforge-cli.exe"
        ) {
            let dest = stage_dir.join(fname);
            let mut out = File::create(&dest)?;
            std::io::copy(&mut entry, &mut out)?;
            out.flush()?;
        }
    }
    Ok(())
}

fn install_staged_binaries(stage_dir: &Path, install_dir: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        let bins = ["wowforge-cli", "wowforge-tray", "wowforge-ui"];
        let mut replaced_any = false;
        for bin in bins {
            let src = stage_dir.join(bin);
            if !src.is_file() {
                continue;
            }
            let dst = install_dir.join(bin);
            let tmp = install_dir.join(format!(".{bin}.new"));
            std::fs::copy(&src, &tmp)?;
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755));
            }
            std::fs::rename(&tmp, &dst)
                .with_context(|| format!("Failed to replace {}", dst.display()))?;
            replaced_any = true;
        }
        if !replaced_any {
            bail!("Release archive did not contain any wowforge binaries");
        }
        // Restart user systemd tray service if currently active (Linux only)
        #[cfg(target_os = "linux")]
        {
            let tray_active = Command::new("systemctl")
                .args(["--user", "is-active", "--quiet", "wowforge-tray.service"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if tray_active {
                let _ = Command::new("systemctl")
                    .args(["--user", "restart", "wowforge-tray.service"])
                    .status();
            }
        }
        Ok(())
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let tray_was_running = Command::new("tasklist")
            .args(["/FI", "IMAGENAME eq wowforge-tray.exe", "/NH"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .to_ascii_lowercase()
                    .contains("wowforge-tray.exe")
            })
            .unwrap_or(false);

        if tray_was_running {
            let _ = Command::new("taskkill")
                .args(["/IM", "wowforge-tray.exe", "/F"])
                .creation_flags(CREATE_NO_WINDOW)
                .status();
            std::thread::sleep(std::time::Duration::from_millis(350));
        }

        let bins = ["wowforge-cli.exe", "wowforge-tray.exe", "wowforge-ui.exe"];
        let mut replaced_any = false;
        for bin in bins {
            let src = stage_dir.join(bin);
            if !src.is_file() {
                continue;
            }
            let dst = install_dir.join(bin);
            let old = install_dir.join(format!("{bin}.old"));
            let _ = std::fs::remove_file(&old);
            if dst.exists() {
                // Windows allows renaming a currently running executable!
                std::fs::rename(&dst, &old)
                    .with_context(|| format!("Failed to move running {} aside", dst.display()))?;
            }
            std::fs::copy(&src, &dst)
                .with_context(|| format!("Failed to install updated {}", dst.display()))?;
            replaced_any = true;
        }
        if !replaced_any {
            bail!("Release archive did not contain any Windows wowforge binaries");
        }

        if tray_was_running {
            let tray_exe = install_dir.join("wowforge-tray.exe");
            if tray_exe.is_file() {
                let _ = Command::new(&tray_exe).spawn();
            }
        }
        Ok(())
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

pub fn find_expected_sha256(sums_txt: &str, asset_name: &str) -> Option<String> {
    for line in sums_txt.lines() {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let fname = parts.next()?.trim_start_matches('*');
        if fname.eq_ignore_ascii_case(asset_name) && hash.len() == 64 {
            return Some(hash.to_string());
        }
    }
    None
}

pub fn is_semver_newer(latest: &str, current: &str) -> bool {
    let parse = |s: &str| -> (u32, u32, u32) {
        let clean = s
            .trim()
            .trim_start_matches(['v', 'V'])
            .split(['-', '+'])
            .next()
            .unwrap_or("");
        let mut it = clean.split('.').filter_map(|p| p.parse::<u32>().ok());
        (
            it.next().unwrap_or(0),
            it.next().unwrap_or(0),
            it.next().unwrap_or(0),
        )
    };
    parse(latest) > parse(current)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_cleanly() {
        assert!(is_semver_newer("0.2.0", "0.1.0"));
        assert!(is_semver_newer("v1.0.0", "0.9.9"));
        assert!(!is_semver_newer("0.1.0", "0.1.0"));
        assert!(!is_semver_newer("0.1.0", "0.2.0"));
    }

    #[test]
    fn parses_sha256sums_file() {
        let txt = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  wowforge-v0.2.0-windows-x86_64.zip\n";
        assert_eq!(
            find_expected_sha256(txt, "wowforge-v0.2.0-windows-x86_64.zip").as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
    }
}
