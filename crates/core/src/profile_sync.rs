use crate::model::{Flavor, InstalledAddon, ProviderKind, ReleaseChannel};
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};

pub const PROFILE_SCHEMA_VERSION: u32 = 1;
const SHARE_PREFIX: &str = "WF1:";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddonProfileExport {
    pub version: u32,
    pub exported_at: DateTime<Utc>,
    pub flavor: Flavor,
    pub addons: Vec<ExportedAddon>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportedAddon {
    pub name: String,
    pub provider: ProviderKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curseforge_id: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wowi_id: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tukui_slug: Option<String>,
    #[serde(default)]
    pub channel: ReleaseChannel,
    #[serde(default)]
    pub auto_update_disabled: bool,
    #[serde(default)]
    pub ignored: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ProfileImportReport {
    pub installed: Vec<String>,
    pub already_present: Vec<String>,
    pub skipped_unresolvable: Vec<String>,
    pub failed: Vec<(String, String)>,
}

impl ProfileImportReport {
    pub fn summary_line(&self) -> String {
        format!(
            "Import complete: {} installed, {} already present, {} skipped, {} failed",
            self.installed.len(),
            self.already_present.len(),
            self.skipped_unresolvable.len(),
            self.failed.len()
        )
    }
}

pub fn build_profile_export(flavor: Flavor, addons: &[InstalledAddon]) -> AddonProfileExport {
    let mut exported: Vec<ExportedAddon> = addons
        .iter()
        .map(|a| ExportedAddon {
            name: a.name.clone(),
            provider: a.provider,
            curseforge_id: a.curseforge_id,
            github_repo: a.github_repo.clone(),
            wowi_id: a.wowi_id,
            tukui_slug: a.tukui_slug.clone(),
            channel: a.channel,
            auto_update_disabled: a.auto_update_disabled,
            ignored: a.ignored,
        })
        .collect();
    exported.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));

    AddonProfileExport {
        version: PROFILE_SCHEMA_VERSION,
        exported_at: Utc::now(),
        flavor,
        addons: exported,
    }
}

pub fn export_profile_json(profile: &AddonProfileExport) -> Result<String> {
    serde_json::to_string_pretty(profile).context("Failed to serialize addon profile to JSON")
}

/// Encode an addon profile into a compact clipboard-friendly `WF1:<base64url(gzip(json))>` string.
pub fn encode_share_code(profile: &AddonProfileExport) -> Result<String> {
    let json = serde_json::to_vec(profile)?;
    let mut enc = GzEncoder::new(Vec::new(), Compression::best());
    enc.write_all(&json)?;
    let gz = enc.finish()?;
    Ok(format!("{SHARE_PREFIX}{}", base64url_encode(&gz)))
}

/// Parse either a `WF1:...` compact share code or raw JSON text into an `AddonProfileExport`.
pub fn parse_profile_import(input: &str) -> Result<AddonProfileExport> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        bail!("Import input is empty");
    }

    if let Some(payload) = trimmed.strip_prefix(SHARE_PREFIX) {
        let compact: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
        let gz = base64url_decode(&compact).context("Invalid WF1 share code (base64url decode failed)")?;
        let mut dec = GzDecoder::new(&gz[..]);
        let mut json = String::new();
        dec.read_to_string(&mut json)
            .context("Invalid WF1 share code (gzip decompress failed)")?;
        let profile: AddonProfileExport =
            serde_json::from_str(&json).context("Invalid addon profile inside WF1 share code")?;
        return Ok(profile);
    }

    let profile: AddonProfileExport =
        serde_json::from_str(trimmed).context("Input is neither a valid WF1:... share code nor valid WoWForge profile JSON")?;
    Ok(profile)
}

const B64_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn base64url_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity((input.len() * 4).div_ceil(3));
    let mut i = 0;
    while i < input.len() {
        let b0 = input[i] as u32;
        let b1 = if i + 1 < input.len() { input[i + 1] as u32 } else { 0 };
        let b2 = if i + 2 < input.len() { input[i + 2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;

        out.push(B64_TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(B64_TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if i + 1 < input.len() {
            out.push(B64_TABLE[((triple >> 6) & 0x3F) as usize] as char);
        }
        if i + 2 < input.len() {
            out.push(B64_TABLE[(triple & 0x3F) as usize] as char);
        }
        i += 3;
    }
    out
}

fn base64url_decode(input: &str) -> Result<Vec<u8>> {
    let trimmed = input.trim_end_matches('=');
    let mut out = Vec::with_capacity((trimmed.len() * 3) / 4);
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;

    for ch in trimmed.bytes() {
        let val: u32 = match ch {
            b'A'..=b'Z' => (ch - b'A') as u32,
            b'a'..=b'z' => (ch - b'a' + 26) as u32,
            b'0'..=b'9' => (ch - b'0' + 52) as u32,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => bail!("Unexpected character in share code"),
        };
        buf = (buf << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_share_code_and_json() {
        let sample = AddonProfileExport {
            version: PROFILE_SCHEMA_VERSION,
            exported_at: Utc::now(),
            flavor: Flavor::Forever,
            addons: vec![
                ExportedAddon {
                    name: "Details! Damage Meter".into(),
                    provider: ProviderKind::CurseForge,
                    curseforge_id: Some(61284),
                    github_repo: Some("Tercioo/Details-Damage-Meter".into()),
                    wowi_id: None,
                    tukui_slug: None,
                    channel: ReleaseChannel::Stable,
                    auto_update_disabled: false,
                    ignored: false,
                },
                ExportedAddon {
                    name: "ElvUI".into(),
                    provider: ProviderKind::TukUI,
                    curseforge_id: None,
                    github_repo: None,
                    wowi_id: None,
                    tukui_slug: Some("elvui".into()),
                    channel: ReleaseChannel::Stable,
                    auto_update_disabled: true,
                    ignored: false,
                },
            ],
        };

        let code = encode_share_code(&sample).unwrap();
        assert!(code.starts_with("WF1:"));
        let decoded = parse_profile_import(&code).unwrap();
        assert_eq!(decoded.flavor, Flavor::Forever);
        assert_eq!(decoded.addons.len(), 2);
        assert_eq!(decoded.addons[0].curseforge_id, Some(61284));
        assert!(decoded.addons[1].auto_update_disabled);

        let json = export_profile_json(&sample).unwrap();
        let decoded_json = parse_profile_import(&json).unwrap();
        assert_eq!(decoded_json.addons.len(), 2);
    }
}
