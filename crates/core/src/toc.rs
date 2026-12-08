use crate::model::{Flavor, FundingLink};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default)]
pub struct TocMeta {
    pub folder_name: String,
    pub title: String,
    pub version: String,
    pub author: String,
    pub notes: String,
    pub interfaces: Vec<u32>,
    pub curseforge_id: Option<u32>,
    pub wago_id: Option<String>,
    pub wowi_id: Option<u32>,
    pub tukui_project_id: Option<String>,
    pub tukui_project_folders: Vec<String>,
    pub part_of: Option<String>,
    pub website: Option<String>,
    pub category: Option<String>,
    pub addon_provider: Option<String>,
    pub load_on_demand: bool,
    pub funding_links: Vec<FundingLink>,
    pub dependencies: Vec<String>,
    pub saved_variables: Vec<String>,
    pub toc_files: Vec<PathBuf>,
}

/// Strip WoW UI escape codes (`|cAARRGGBB`, `|r`, `|T...|t`, `|n`).
pub fn strip_wow_formatting(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'|' && i + 1 < bytes.len() {
            match bytes[i + 1] {
                b'c' | b'C' if i + 10 <= bytes.len() => {
                    i += 10;
                    continue;
                }
                b'r' | b'R' => {
                    i += 2;
                    continue;
                }
                b'n' => {
                    out.push(' ');
                    i += 2;
                    continue;
                }
                b'T' | b't' => {
                    if let Some(end) = input[i + 2..].find("|t") {
                        i = i + 2 + end + 2;
                        continue;
                    }
                    i += 2;
                    continue;
                }
                _ => {}
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Score how well a `.toc` filename matches a target `Flavor`.
/// Higher score = stronger match; negative score = explicitly targets a DIFFERENT flavor.
fn toc_flavor_score(file_name_lc: &str, canonical_lc: &str, flavor: Flavor) -> i32 {
    if file_name_lc == canonical_lc {
        return 10;
    }

    let suffix_match = |suffixes: &[&str]| suffixes.iter().any(|s| file_name_lc.ends_with(s));
    let targets_flavor = match flavor {
        Flavor::Retail | Flavor::Ptr | Flavor::Beta => {
            suffix_match(&["_mainline.toc", "-mainline.toc", "_retail.toc", "-retail.toc"])
        }
        Flavor::Forever => suffix_match(&[
            "_forever.toc",
            "-forever.toc",
            "_camelot.toc",
            "-camelot.toc",
        ]),
        Flavor::Classic | Flavor::ClassicPtr => suffix_match(&[
            "_mists.toc",
            "-mists.toc",
            "_cata.toc",
            "-cata.toc",
            "_wrath.toc",
            "-wrath.toc",
            "_classic.toc",
            "-classic.toc",
        ]),
        Flavor::ClassicEra => suffix_match(&[
            "_vanilla.toc",
            "-vanilla.toc",
            "_classic_era.toc",
            "_era.toc",
            "_classic.toc",
            "-classic.toc",
        ]),
        Flavor::ClassicTbc => suffix_match(&[
            "_tbc.toc",
            "-tbc.toc",
            "_bcc.toc",
            "-bcc.toc",
            "_anniversary.toc",
            "-anniversary.toc",
        ]),
    };
    if targets_flavor {
        return 30;
    }

    // Penalize `.toc` files that explicitly belong to another flavor
    let any_known_suffix = suffix_match(&[
        "_mainline.toc",
        "-mainline.toc",
        "_retail.toc",
        "-retail.toc",
        "_forever.toc",
        "-forever.toc",
        "_camelot.toc",
        "-camelot.toc",
        "_vanilla.toc",
        "-vanilla.toc",
        "_tbc.toc",
        "-tbc.toc",
        "_bcc.toc",
        "-bcc.toc",
        "_wrath.toc",
        "-wrath.toc",
        "_cata.toc",
        "-cata.toc",
        "_mists.toc",
        "-mists.toc",
        "_classic.toc",
        "-classic.toc",
    ]);
    if any_known_suffix {
        -20
    } else {
        0
    }
}

/// Check if a `.toc` `## AllowLoadGameType:` value permits loading under `flavor`.
fn allow_load_game_type_matches(val: &str, flavor: Flavor) -> bool {
    let tokens: Vec<String> = val
        .split(',')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    if tokens.is_empty() {
        return true;
    }
    let allowed: &[&str] = match flavor {
        Flavor::Retail | Flavor::Ptr | Flavor::Beta => &["mainline", "retail", "standard"],
        Flavor::Forever => &["forever", "camelot"],
        Flavor::Classic | Flavor::ClassicPtr => &["mists", "cata", "wrath", "classic"],
        Flavor::ClassicEra => &["vanilla", "classic"],
        Flavor::ClassicTbc => &["tbc", "bcc", "burningcrusade", "classic"],
    };
    tokens.iter().any(|t| allowed.contains(&t.as_str()))
}

/// Flavor-specific `## Interface-<Suffix>:` keys recognized for `flavor`.
fn flavor_interface_keys(flavor: Flavor) -> &'static [&'static str] {
    match flavor {
        Flavor::Retail | Flavor::Ptr | Flavor::Beta => &["interface-mainline", "interface-retail"],
        Flavor::Forever => &["interface-forever", "interface-camelot"],
        Flavor::Classic | Flavor::ClassicPtr => {
            &["interface-mists", "interface-cata", "interface-wrath", "interface-classic"]
        }
        Flavor::ClassicEra => &["interface-vanilla", "interface-classic"],
        Flavor::ClassicTbc => &["interface-tbc", "interface-bcc"],
    }
}

/// Parse `.toc` files inside one addon directory, prioritizing the `.toc` matching `flavor`
/// (handling `_Mainline.toc`, `_Classic.toc`, `_Vanilla.toc`, `_TBC.toc`, `_Cata.toc`, `_Mists.toc`,
/// `_Forever.toc`, `## Interface-<Flavor>:`, `## AllowLoadGameType:`, `## X-Part-Of:`, etc.).
pub fn parse_addon_folder_for_flavor(dir: &Path, flavor: Option<Flavor>) -> Option<TocMeta> {
    let folder_name = dir.file_name()?.to_string_lossy().to_string();
    let mut tocs: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("toc"))
                    .unwrap_or(false)
        })
        .collect();

    if tocs.is_empty() {
        return None;
    }

    let canonical = format!("{folder_name}.toc").to_ascii_lowercase();
    tocs.sort_by(|a, b| {
        let an = a
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        let bn = b
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        if let Some(fl) = flavor {
            let sa = toc_flavor_score(&an, &canonical, fl);
            let sb = toc_flavor_score(&bn, &canonical, fl);
            sb.cmp(&sa)
                .then_with(|| (an != canonical, an.len(), an).cmp(&(bn != canonical, bn.len(), bn)))
        } else {
            (an != canonical, an.len(), an).cmp(&(bn != canonical, bn.len(), bn))
        }
    });

    // If a flavor was specified and we have at least one non-negative-scoring TOC, ignore TOCs that
    // explicitly belong to a different WoW flavor (so e.g. Retail doesn't pull a Classic version tag).
    let active_tocs: Vec<PathBuf> = if let Some(fl) = flavor {
        let positive: Vec<PathBuf> = tocs
            .iter()
            .filter(|p| {
                let name = p
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_ascii_lowercase();
                toc_flavor_score(&name, &canonical, fl) >= 0
            })
            .cloned()
            .collect();
        if positive.is_empty() {
            tocs.clone()
        } else {
            positive
        }
    } else {
        tocs.clone()
    };

    let mut meta = TocMeta {
        folder_name: folder_name.clone(),
        toc_files: tocs,
        ..Default::default()
    };

    let flavor_iface_keys = flavor.map(flavor_interface_keys).unwrap_or(&[]);

    for toc_path in &active_tocs {
        let Ok(raw) = std::fs::read_to_string(toc_path) else {
            continue;
        };

        // Honor `## AllowLoadGameType:` when scanning a specific flavor (if other TOCs exist)
        if let Some(fl) = flavor {
            if active_tocs.len() > 1 {
                let disallowed = raw.lines().any(|line| {
                    let t = line.trim().trim_start_matches('\u{feff}');
                    if !t.starts_with("##") {
                        return false;
                    }
                    let rest = t.trim_start_matches('#').trim();
                    if let Some((k, v)) = rest.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("allowloadgametype") {
                            return !allow_load_game_type_matches(v, fl);
                        }
                    }
                    false
                });
                if disallowed {
                    continue;
                }
            }
        }

        for line in raw.lines() {
            let line = line.trim().trim_start_matches('\u{feff}');
            if !line.starts_with("##") {
                continue;
            }
            let rest = line.trim_start_matches('#').trim();
            let Some((key, val)) = rest.split_once(':') else {
                continue;
            };
            let key = key.trim().to_ascii_lowercase();
            let val = val.trim();
            if val.is_empty() {
                continue;
            }
            match key.as_str() {
                "title" if meta.title.is_empty() => meta.title = strip_wow_formatting(val),
                "version" if meta.version.is_empty() => meta.version = strip_wow_formatting(val),
                "author" if meta.author.is_empty() => meta.author = strip_wow_formatting(val),
                "notes" | "notes-enus" if meta.notes.is_empty() => {
                    meta.notes = strip_wow_formatting(val)
                }
                "interface" => {
                    for part in val.split(',') {
                        if let Ok(num) = part.trim().parse::<u32>() {
                            if !meta.interfaces.contains(&num) {
                                meta.interfaces.push(num);
                            }
                        }
                    }
                }
                k if flavor_iface_keys.contains(&k)
                    || (flavor.is_none() && k.starts_with("interface-")) =>
                {
                    for part in val.split(',') {
                        if let Ok(num) = part.trim().parse::<u32>() {
                            if !meta.interfaces.contains(&num) {
                                meta.interfaces.push(num);
                            }
                        }
                    }
                }
                "x-curse-project-id" if meta.curseforge_id.is_none() => {
                    meta.curseforge_id = val.parse::<u32>().ok();
                }
                "x-wago-id" if meta.wago_id.is_none() => {
                    meta.wago_id = Some(val.to_string());
                }
                "x-wowi-id" if meta.wowi_id.is_none() => {
                    meta.wowi_id = val.parse::<u32>().ok();
                }
                "x-tukui-projectid" if meta.tukui_project_id.is_none() => {
                    meta.tukui_project_id = Some(val.to_string());
                }
                "x-tukui-projectfolders" => {
                    for f in val.split(',') {
                        let f = f.trim().to_string();
                        if !f.is_empty() && !meta.tukui_project_folders.contains(&f) {
                            meta.tukui_project_folders.push(f);
                        }
                    }
                }
                "x-part-of" if meta.part_of.is_none() => {
                    meta.part_of = Some(strip_wow_formatting(val));
                }
                "x-website" | "website" if meta.website.is_none() => {
                    let clean = val.trim().to_string();
                    if clean.starts_with("http://") || clean.starts_with("https://") {
                        meta.website = Some(clean);
                    }
                }
                "x-category" | "category" if meta.category.is_none() => {
                    meta.category = Some(strip_wow_formatting(val));
                }
                "x-addonprovider" if meta.addon_provider.is_none() => {
                    meta.addon_provider = Some(val.trim().to_string());
                }
                "loadondemand" => {
                    if val == "1" || val.eq_ignore_ascii_case("true") {
                        meta.load_on_demand = true;
                    }
                }
                "x-donate" | "x-donation" | "x-funding" | "x-sponsor" | "x-patreon"
                | "x-ko-fi" | "x-kofi" | "x-paypal" => {
                    if let Some(link) = normalize_funding_link(&key, val) {
                        if !meta
                            .funding_links
                            .iter()
                            .any(|f| f.url.eq_ignore_ascii_case(&link.url))
                        {
                            meta.funding_links.push(link);
                        }
                    }
                }
                "dependencies" | "requireddeps" | "dep" => {
                    for dep in val.split(',') {
                        let d = dep.trim().to_string();
                        if !d.is_empty() && !meta.dependencies.contains(&d) {
                            meta.dependencies.push(d);
                        }
                    }
                }
                "savedvariables" | "savedvariablespercharacter" => {
                    for var in val.split(',') {
                        let v = var.trim().to_string();
                        if !v.is_empty() && !meta.saved_variables.contains(&v) {
                            meta.saved_variables.push(v);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    if meta.title.is_empty() {
        meta.title = folder_name;
    }

    Some(meta)
}

/// Parse all `.toc` files inside one addon directory (flavor-agnostic).
pub fn parse_addon_folder(dir: &Path) -> Option<TocMeta> {
    parse_addon_folder_for_flavor(dir, None)
}

/// Scan an `Interface/AddOns` directory for a specific `Flavor` and return all parsed folders keyed by folder name.
pub fn scan_addons_dir_for_flavor(addons_dir: &Path, flavor: Flavor) -> HashMap<String, TocMeta> {
    let mut map = HashMap::new();
    let Ok(entries) = std::fs::read_dir(addons_dir) else {
        return map;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        if let Some(meta) = parse_addon_folder_for_flavor(&path, Some(flavor)) {
            map.insert(meta.folder_name.clone(), meta);
        }
    }
    map
}

/// Scan an `Interface/AddOns` directory (flavor-agnostic) and return all parsed folders keyed by folder name.
pub fn scan_addons_dir(addons_dir: &Path) -> HashMap<String, TocMeta> {
    let mut map = HashMap::new();
    let Ok(entries) = std::fs::read_dir(addons_dir) else {
        return map;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        if let Some(meta) = parse_addon_folder(&path) {
            map.insert(meta.folder_name.clone(), meta);
        }
    }
    map
}

/// Normalize a funding URL or handle from a `.toc` directive into a `FundingLink`.
fn normalize_funding_link(key_lc: &str, raw: &str) -> Option<FundingLink> {
    let val = raw.trim();
    if val.is_empty() {
        return None;
    }
    if val.starts_with("http://") || val.starts_with("https://") {
        let platform = infer_funding_platform(val);
        return Some(FundingLink {
            platform,
            url: val.to_string(),
        });
    }
    let url = match key_lc {
        "x-patreon" => format!("https://www.patreon.com/{}", val.trim_start_matches('@')),
        "x-ko-fi" | "x-kofi" => format!("https://ko-fi.com/{}", val.trim_start_matches('@')),
        "x-paypal" => format!("https://www.paypal.me/{}", val.trim_start_matches('@')),
        _ => return None,
    };
    let platform = infer_funding_platform(&url);
    Some(FundingLink { platform, url })
}

pub fn infer_funding_platform(url: &str) -> String {
    let lc = url.to_ascii_lowercase();
    if lc.contains("github.com/sponsors") {
        "GitHub Sponsors".into()
    } else if lc.contains("patreon.com") {
        "Patreon".into()
    } else if lc.contains("ko-fi.com") {
        "Ko-fi".into()
    } else if lc.contains("buymeacoffee.com") {
        "Buy Me a Coffee".into()
    } else if lc.contains("opencollective.com") {
        "Open Collective".into()
    } else if lc.contains("liberapay.com") {
        "Liberapay".into()
    } else if lc.contains("paypal.me") || lc.contains("paypal.com") {
        "PayPal".into()
    } else {
        "Donate".into()
    }
}

/// Parse a GitHub `.github/FUNDING.yml` file into structured `FundingLink` entries.
pub fn parse_funding_yml(yaml_text: &str) -> Vec<FundingLink> {
    let mut out = Vec::new();
    let mut current_key: Option<String> = None;

    let mut push_val = |key: &str, raw_val: &str| {
        let v = raw_val
            .trim()
            .trim_matches(['"', '\'', '[', ']'])
            .trim();
        if v.is_empty() || v.starts_with('#') {
            return;
        }
        let link = match key {
            "github" => Some(FundingLink {
                platform: "GitHub Sponsors".into(),
                url: format!("https://github.com/sponsors/{v}"),
            }),
            "patreon" => Some(FundingLink {
                platform: "Patreon".into(),
                url: format!("https://www.patreon.com/{v}"),
            }),
            "ko_fi" => Some(FundingLink {
                platform: "Ko-fi".into(),
                url: format!("https://ko-fi.com/{v}"),
            }),
            "buy_me_a_coffee" => Some(FundingLink {
                platform: "Buy Me a Coffee".into(),
                url: format!("https://www.buymeacoffee.com/{v}"),
            }),
            "open_collective" => Some(FundingLink {
                platform: "Open Collective".into(),
                url: format!("https://opencollective.com/{v}"),
            }),
            "liberapay" => Some(FundingLink {
                platform: "Liberapay".into(),
                url: format!("https://liberapay.com/{v}"),
            }),
            "custom" if v.starts_with("http://") || v.starts_with("https://") => {
                Some(FundingLink {
                    platform: infer_funding_platform(v),
                    url: v.to_string(),
                })
            }
            _ => None,
        };
        if let Some(l) = link {
            if !out.iter().any(|e: &FundingLink| e.url.eq_ignore_ascii_case(&l.url)) {
                out.push(l);
            }
        }
    };

    for line in yaml_text.lines() {
        let no_comment = if let Some(idx) = line.find(" #") {
            &line[..idx]
        } else {
            line
        };
        let trimmed = no_comment.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(item) = trimmed.strip_prefix("- ") {
            if let Some(ref k) = current_key {
                push_val(k, item);
            }
            continue;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            current_key = Some(key.clone());
            if !val.is_empty() {
                if val.starts_with('[') && val.ends_with(']') {
                    for part in val[1..val.len() - 1].split(',') {
                        push_val(&key, part);
                    }
                } else {
                    push_val(&key, val);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_wow_color_codes() {
        assert_eq!(
            strip_wow_formatting("|cFF00FF00Big|r|cFFFFFFFFWigs|r"),
            "BigWigs"
        );
        assert_eq!(
            strip_wow_formatting("|TInterface\\Icons\\INV_Misc:16|t Details!"),
            "Details!"
        );
    }

    #[test]
    fn parses_github_funding_yml() {
        let sample = "\
# Author funding links
github: [aronlabs, someone]
ko_fi: aronlabs
patreon: creator123
custom:
  - https://buy.stripe.com/test123
";
        let links = parse_funding_yml(sample);
        assert_eq!(links.len(), 5);
        assert_eq!(links[0].platform, "GitHub Sponsors");
        assert_eq!(links[0].url, "https://github.com/sponsors/aronlabs");
        assert_eq!(links[2].platform, "Ko-fi");
        assert_eq!(links[3].platform, "Patreon");
        assert_eq!(links[4].url, "https://buy.stripe.com/test123");
    }

    #[test]
    fn prefers_flavor_matching_toc_and_parses_extended_tags() {
        let dir = std::env::temp_dir().join(format!(
            "wowforge-toc-test-{}",
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let addon_dir = dir.join("SampleAddon");
        std::fs::create_dir_all(&addon_dir).unwrap();
        std::fs::write(
            addon_dir.join("SampleAddon_Vanilla.toc"),
            "## Interface: 11507\n## Title: Sample Vanilla\n## Version: 1.0-vanilla\n",
        )
        .unwrap();
        std::fs::write(
            addon_dir.join("SampleAddon_Mainline.toc"),
            "## Interface: 120105\n## Title: Sample Retail\n## Version: 2.5.0\n## X-Part-Of: ParentAddon\n## X-Category: Combat\n## X-Ko-Fi: devname\n## LoadOnDemand: 1\n",
        )
        .unwrap();

        let retail_meta = parse_addon_folder_for_flavor(&addon_dir, Some(Flavor::Retail)).unwrap();
        assert_eq!(retail_meta.title, "Sample Retail");
        assert_eq!(retail_meta.version, "2.5.0");
        assert_eq!(retail_meta.part_of.as_deref(), Some("ParentAddon"));
        assert_eq!(retail_meta.category.as_deref(), Some("Combat"));
        assert!(retail_meta.load_on_demand);
        assert_eq!(retail_meta.funding_links.len(), 1);
        assert_eq!(retail_meta.funding_links[0].url, "https://ko-fi.com/devname");

        let era_meta = parse_addon_folder_for_flavor(&addon_dir, Some(Flavor::ClassicEra)).unwrap();
        assert_eq!(era_meta.title, "Sample Vanilla");
        assert_eq!(era_meta.version, "1.0-vanilla");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
