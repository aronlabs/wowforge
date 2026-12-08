use crate::config::Config;
use crate::model::{Flavor, SearchResult};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Parsed `curseforge://` URI triggered by clicking "Install" on curseforge.com.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurseForgeUri {
    pub addon_id: u32,
    pub file_id: Option<u32>,
    pub raw: String,
}

/// Resolved install candidate ready for confirmation/installation in the UI or CLI.
#[derive(Debug, Clone)]
pub struct ResolvedUriInstall {
    pub uri: CurseForgeUri,
    pub item: SearchResult,
    pub recommended_flavor: Flavor,
    pub supported_flavors: Vec<Flavor>,
    pub file_name: Option<String>,
    pub version_label: String,
    pub via_github_fallback: bool,
}

/// Parse a `curseforge://` URI such as:
/// - `curseforge://install?addonId=2382&fileId=5432100`
/// - `curseforge://install?addonId=2382`
/// - `curseforge://install/?addonId=2382&fileId=5432100`
pub fn parse_curseforge_uri(raw: &str) -> Option<CurseForgeUri> {
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'');
    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with("curseforge://") {
        return None;
    }

    let query = trimmed.split_once('?')?.1;
    let mut addon_id: Option<u32> = None;
    let mut file_id: Option<u32> = None;

    for pair in query.split('&') {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim();
        match key.as_str() {
            "addonid" | "projectid" | "modid" => {
                if let Ok(n) = val.parse::<u32>() {
                    addon_id = Some(n);
                }
            }
            "fileid" => {
                if let Ok(n) = val.parse::<u32>() {
                    file_id = Some(n);
                }
            }
            _ => {}
        }
    }

    let addon_id = addon_id?;
    Some(CurseForgeUri {
        addon_id,
        file_id,
        raw: trimmed.to_string(),
    })
}

fn ui_heartbeat_path() -> PathBuf {
    Config::config_dir().join("ui-alive.txt")
}

fn pending_uris_dir() -> PathBuf {
    Config::config_dir().join("pending-uris")
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Refresh the running UI heartbeat so browser-launched `curseforge://` links can hand off
/// to an already-open WoWForge window instead of spawning a duplicate window.
pub fn mark_ui_alive() {
    let dir = Config::config_dir();
    let _ = std::fs::create_dir_all(&dir);
    let body = format!("{}\n{}\n", std::process::id(), now_epoch_secs());
    let _ = std::fs::write(ui_heartbeat_path(), body);
}

/// Remove the heartbeat file when `wowforge-ui` exits cleanly.
pub fn clear_ui_alive() {
    let path = ui_heartbeat_path();
    if let Ok(raw) = std::fs::read_to_string(&path) {
        if let Some(pid_line) = raw.lines().next() {
            if pid_line.trim() == std::process::id().to_string() {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

/// Returns `true` if another `wowforge-ui` instance refreshed its heartbeat within the last 5 seconds.
pub fn is_other_ui_alive() -> bool {
    let Ok(raw) = std::fs::read_to_string(ui_heartbeat_path()) else {
        return false;
    };
    let mut lines = raw.lines();
    let Some(pid_s) = lines.next() else {
        return false;
    };
    let Some(ts_s) = lines.next() else {
        return false;
    };
    let Ok(pid) = pid_s.trim().parse::<u32>() else {
        return false;
    };
    let Ok(ts) = ts_s.trim().parse::<u64>() else {
        return false;
    };
    if pid == std::process::id() {
        return false;
    }
    now_epoch_secs().saturating_sub(ts) <= 5
}

/// Queue a `curseforge://` URI for an already-running `wowforge-ui` window to pick up.
pub fn enqueue_pending_uri(uri: &str) -> Result<()> {
    let dir = pending_uris_dir();
    std::fs::create_dir_all(&dir)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = dir.join(format!("{stamp}.tmp"));
    let dst = dir.join(format!("{stamp}.uri"));
    std::fs::write(&tmp, uri.trim())?;
    std::fs::rename(&tmp, &dst)?;
    Ok(())
}

/// Drain any queued `curseforge://` URIs written by secondary browser-launched invocations.
pub fn take_pending_uris() -> Vec<String> {
    let dir = pending_uris_dir();
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("uri"))
                    .unwrap_or(false)
        })
        .collect();
    files.sort();
    let mut out = Vec::new();
    for path in files {
        if let Ok(raw) = std::fs::read_to_string(&path) {
            let trimmed = raw.trim().to_string();
            if !trimmed.is_empty() {
                out.push(trimmed);
            }
        }
        let _ = std::fs::remove_file(path);
    }
    out
}

/// Locate the `wowforge-ui` executable sibling to the current binary (or fallback to current exe).
pub fn resolve_ui_executable() -> PathBuf {
    let bin_name = if cfg!(target_os = "windows") {
        "wowforge-ui.exe"
    } else {
        "wowforge-ui"
    };
    if let Ok(cur) = std::env::current_exe() {
        if let Some(dir) = cur.parent() {
            let sibling = dir.join(bin_name);
            if sibling.is_file() {
                return sibling;
            }
        }
        return cur;
    }
    PathBuf::from(bin_name)
}

/// Check whether WoWForge is currently registered as the OS handler for `curseforge://` links.
pub fn is_curseforge_uri_registered() -> bool {
    #[cfg(target_os = "linux")]
    {
        let out = std::process::Command::new("xdg-mime")
            .args(["query", "default", "x-scheme-handler/curseforge"])
            .output();
        if let Ok(o) = out {
            let text = String::from_utf8_lossy(&o.stdout);
            if text.trim().eq_ignore_ascii_case("WoWForge.desktop") {
                return true;
            }
        }
        false
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let out = std::process::Command::new("reg")
            .args([
                "query",
                r"HKCU\Software\Classes\curseforge\shell\open\command",
                "/ve",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        if let Ok(o) = out {
            if o.status.success() {
                let text = String::from_utf8_lossy(&o.stdout).to_ascii_lowercase();
                return text.contains("wowforge-ui");
            }
        }
        false
    }

    #[cfg(target_os = "macos")]
    {
        false
    }
}

/// Register or unregister WoWForge as the OS protocol handler for `curseforge://` browser install links.
pub fn set_curseforge_uri_registered(enable: bool) -> Result<String> {
    let ui_exe = resolve_ui_executable();
    set_curseforge_uri_registered_for_exe(&ui_exe, enable)
}

pub fn set_curseforge_uri_registered_for_exe(ui_exe: &Path, enable: bool) -> Result<String> {
    #[cfg(target_os = "linux")]
    {
        let home = dirs::home_dir().context("Could not resolve home directory")?;
        let app_dir = home.join(".local/share/applications");
        std::fs::create_dir_all(&app_dir)?;
        let desktop_path = app_dir.join("WoWForge.desktop");

        let exec_val = if enable {
            format!("{} %u", ui_exe.display())
        } else {
            format!("{}", ui_exe.display())
        };
        let mime_line = if enable {
            "MimeType=x-scheme-handler/curseforge;\n"
        } else {
            ""
        };
        let desktop_content = format!(
            "[Desktop Entry]\n\
             Name=WoWForge\n\
             Comment=Lightweight native Rust World of Warcraft addon manager\n\
             Exec={exec_val}\n\
             Icon=wowforge\n\
             Terminal=false\n\
             Type=Application\n\
             Categories=Game;Utility;\n\
             StartupWMClass=WoWForge\n\
             {mime_line}"
        );
        std::fs::write(&desktop_path, desktop_content)?;

        if enable {
            let status = std::process::Command::new("xdg-mime")
                .args(["default", "WoWForge.desktop", "x-scheme-handler/curseforge"])
                .status()
                .context("Failed to run xdg-mime (install xdg-utils if missing)")?;
            if !status.success() {
                bail!("xdg-mime exited with status {status}");
            }
            let _ = std::process::Command::new("update-desktop-database")
                .arg(&app_dir)
                .status();
            Ok("Registered WoWForge to handle curseforge:// browser install links".into())
        } else {
            // Remove WoWForge mapping from ~/.config/mimeapps.list if present
            let mimeapps = home.join(".config/mimeapps.list");
            if let Ok(raw) = std::fs::read_to_string(&mimeapps) {
                let filtered: Vec<&str> = raw
                    .lines()
                    .filter(|l| {
                        !(l.trim_start().starts_with("x-scheme-handler/curseforge=")
                            && l.contains("WoWForge.desktop"))
                    })
                    .collect();
                let _ = std::fs::write(&mimeapps, format!("{}\n", filtered.join("\n")));
            }
            let _ = std::process::Command::new("update-desktop-database")
                .arg(&app_dir)
                .status();
            Ok("Unregistered WoWForge curseforge:// browser handler".into())
        }
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        if enable {
            let exe_str = ui_exe.to_string_lossy();
            let cmd_val = format!("\"{exe_str}\" \"%1\"");
            let icon_val = format!("\"{exe_str}\",0");

            let run_reg = |args: &[&str]| -> Result<()> {
                let st = std::process::Command::new("reg")
                    .args(args)
                    .creation_flags(CREATE_NO_WINDOW)
                    .status()
                    .context("Failed to run reg.exe")?;
                if !st.success() {
                    bail!("reg {:?} failed ({st})", args);
                }
                Ok(())
            };

            run_reg(&[
                "add",
                r"HKCU\Software\Classes\curseforge",
                "/ve",
                "/d",
                "URL:CurseForge Protocol",
                "/f",
            ])?;
            run_reg(&[
                "add",
                r"HKCU\Software\Classes\curseforge",
                "/v",
                "URL Protocol",
                "/t",
                "REG_SZ",
                "/d",
                "",
                "/f",
            ])?;
            run_reg(&[
                "add",
                r"HKCU\Software\Classes\curseforge\DefaultIcon",
                "/ve",
                "/d",
                &icon_val,
                "/f",
            ])?;
            run_reg(&[
                "add",
                r"HKCU\Software\Classes\curseforge\shell\open\command",
                "/ve",
                "/d",
                &cmd_val,
                "/f",
            ])?;

            Ok("Registered WoWForge in Windows HKCU for curseforge:// browser install links".into())
        } else {
            let _ = std::process::Command::new("reg")
                .args(["delete", r"HKCU\Software\Classes\curseforge", "/f"])
                .creation_flags(CREATE_NO_WINDOW)
                .status();
            Ok("Removed Windows curseforge:// handler registration".into())
        }
    }

    #[cfg(target_os = "macos")]
    {
        let _ = (ui_exe, enable);
        bail!("On macOS, curseforge:// links are registered via WoWForge.app's Info.plist CFBundleURLTypes");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_curseforge_install_uris() {
        let u = parse_curseforge_uri("curseforge://install?addonId=2382&fileId=5812345").unwrap();
        assert_eq!(u.addon_id, 2382);
        assert_eq!(u.file_id, Some(5812345));

        let u2 = parse_curseforge_uri("CURSEFORGE://install/?addonId=9001").unwrap();
        assert_eq!(u2.addon_id, 9001);
        assert_eq!(u2.file_id, None);

        let u3 = parse_curseforge_uri("  \"curseforge://install?fileId=77&addonId=42&foo=bar\"  ")
            .unwrap();
        assert_eq!(u3.addon_id, 42);
        assert_eq!(u3.file_id, Some(77));

        assert!(parse_curseforge_uri("https://www.curseforge.com/wow/addons/dbm").is_none());
        assert!(parse_curseforge_uri("curseforge://install?fileId=123").is_none());
    }
}
