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

/// Parse all `.toc` files inside one addon directory and merge metadata,
/// preferring the canonical `<FolderName>.toc` over flavor-suffixed variants.
pub fn parse_addon_folder(dir: &Path) -> Option<TocMeta> {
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

    // Sort so `<FolderName>.toc` is processed first, then shorter names.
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
        (an != canonical, an.len(), an).cmp(&(bn != canonical, bn.len(), bn))
    });

    let mut meta = TocMeta {
        folder_name: folder_name.clone(),
        toc_files: tocs.clone(),
        ..Default::default()
    };

    for toc_path in &tocs {
        let Ok(raw) = std::fs::read_to_string(toc_path) else {
            continue;
        };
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
                "x-curse-project-id" if meta.curseforge_id.is_none() => {
                    meta.curseforge_id = val.parse::<u32>().ok();
                }
                "x-wago-id" if meta.wago_id.is_none() => {
                    meta.wago_id = Some(val.to_string());
                }
                "x-wowi-id" if meta.wowi_id.is_none() => {
                    meta.wowi_id = val.parse::<u32>().ok();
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

/// Scan an `Interface/AddOns` directory and return all parsed folders keyed by folder name.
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
}
