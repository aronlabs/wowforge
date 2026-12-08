use crate::model::Flavor;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// A World of Warcraft product entry decoded from Battle.net's `product.db` or `.build.info`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BnetProduct {
    pub product_code: String,
    pub install_root: PathBuf,
    pub flavor: Option<Flavor>,
    pub version: Option<String>,
}

/// Map a Battle.net product code (`wow`, `wow_forever`, `wow_classic`, etc.) to a WoWForge `Flavor`.
pub fn flavor_from_product_code(code: &str) -> Option<Flavor> {
    match code.trim().to_ascii_lowercase().as_str() {
        "wow" => Some(Flavor::Retail),
        "wow_forever" | "wow_camelot" => Some(Flavor::Forever),
        "wow_classic" => Some(Flavor::Classic),
        "wow_classic_era" => Some(Flavor::ClassicEra),
        "wow_anniversary" | "wow_classic_tbc" | "wow_tbc" => Some(Flavor::ClassicTbc),
        "wow_classic_ptr" | "wow_classic_era_ptr" | "wow_classic_beta" => Some(Flavor::ClassicPtr),
        "wowt" | "wowxptr" => Some(Flavor::Ptr),
        "wow_beta" => Some(Flavor::Beta),
        _ => None,
    }
}

/// Parse a dotted game version string like `"12.1.5.70688"` or `"1.60.1"` into `(major, minor, patch)`.
pub fn parse_version_tuple(raw: &str) -> Option<(u32, u32, u32)> {
    let cleaned = raw
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['-', ' ', '_'])
        .next()?;
    let mut parts = cleaned.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch = parts
        .next()
        .and_then(|p| p.parse::<u32>().ok())
        .unwrap_or(0);
    Some((major, minor, patch))
}

/// Convert a WoW `.toc` interface integer (e.g. `120107`, `16001`, `11509`) to `"major.minor.patch"`.
pub fn interface_to_version_string(iface: u32) -> Option<String> {
    if iface < 10000 {
        return None;
    }
    let major = iface / 10000;
    let minor = (iface % 10000) / 100;
    let patch = iface % 100;
    Some(format!("{major}.{minor}.{patch}"))
}

/// Convert a dotted WoW version string (e.g. `"12.1.5.70688"`) to a `.toc` `## Interface:` integer (`120105`).
pub fn version_string_to_interface(raw: &str) -> Option<u32> {
    let (maj, min, pat) = parse_version_tuple(raw)?;
    Some(maj * 10000 + min * 100 + pat)
}

/// Returns `true` when an addon update's target game patch is strictly NEWER than the installed
/// WoW client's patch (comparing `(major, minor, patch)` — ignoring 4th-segment build numbers).
pub fn is_target_newer_than_installed(target_ver: &str, installed_ver: &str) -> bool {
    let Some((tmaj, tmin, tpat)) = parse_version_tuple(target_ver) else {
        return false;
    };
    let Some((imaj, imin, ipat)) = parse_version_tuple(installed_ver) else {
        return false;
    };
    (tmaj, tmin, tpat) > (imaj, imin, ipat)
}

/// Parse WoW's root `.build.info` pipe-delimited table to map `Flavor -> installed version string`.
/// `.build.info` exists at `<World of Warcraft>/.build.info` on Windows, macOS, and Linux.
pub fn parse_build_info_file(wow_root: &Path) -> HashMap<Flavor, String> {
    let path = wow_root.join(".build.info");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return HashMap::new();
    };
    parse_build_info_str(&text)
}

pub fn parse_build_info_str(text: &str) -> HashMap<Flavor, String> {
    let mut out = HashMap::new();
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let Some(header_line) = lines.next() else {
        return out;
    };

    let headers: Vec<&str> = header_line
        .split('|')
        .map(|h| h.split('!').next().unwrap_or(h).trim())
        .collect();
    let active_idx = headers.iter().position(|h| h.eq_ignore_ascii_case("Active"));
    let version_idx = headers
        .iter()
        .position(|h| h.eq_ignore_ascii_case("Version"));
    let product_idx = headers
        .iter()
        .position(|h| h.eq_ignore_ascii_case("Product"));

    let (Some(v_idx), Some(p_idx)) = (version_idx, product_idx) else {
        return out;
    };

    for line in lines {
        let cols: Vec<&str> = line.split('|').collect();
        if let Some(a_idx) = active_idx {
            if cols.get(a_idx).map(|s| s.trim()) == Some("0") {
                continue;
            }
        }
        let Some(prod) = cols.get(p_idx).map(|s| s.trim()) else {
            continue;
        };
        let Some(ver) = cols.get(v_idx).map(|s| s.trim()) else {
            continue;
        };
        if ver.is_empty() {
            continue;
        }
        if let Some(fl) = flavor_from_product_code(prod) {
            out.insert(fl, ver.to_string());
        }
    }
    out
}

/// Minimal zero-dependency protobuf wire decoder for Battle.net `product.db`.
///
/// Schema (matching WowUp's `product-db.ts`):
/// - `ProductDb`: field 1 (repeated LEN) -> `Product`
/// - `Product`: field 1 (string) `name`, field 2 (string) `alias`, field 3 (LEN) `Client`,
///   field 4 (LEN) `InstallInfo`, field 6 (string) `family`
/// - `Client`: field 1 (string) `location`, field 13 (string) `name` (flavor dir e.g. `_retail_`)
/// - `InstallInfo`: field 1 (LEN) `VersionInfo`
/// - `VersionInfo`: field 7 (string) `version` (e.g. `"12.1.5.70688"`)
pub fn decode_product_db(bytes: &[u8]) -> Vec<BnetProduct> {
    let mut products = Vec::new();
    let mut pos = 0;
    while pos < bytes.len() {
        let Some((field, wire, next)) = read_tag(bytes, pos) else {
            break;
        };
        pos = next;
        match (field, wire) {
            (1, 2) => {
                let Some((slice, after)) = read_len_delimited(bytes, pos) else {
                    break;
                };
                pos = after;
                if let Some(prod) = decode_product(slice) {
                    products.push(prod);
                }
            }
            _ => {
                let Some(after) = skip_wire_value(bytes, pos, wire) else {
                    break;
                };
                pos = after;
            }
        }
    }
    products
}

fn decode_product(bytes: &[u8]) -> Option<BnetProduct> {
    let mut name = String::new();
    let mut family = String::new();
    let mut location = String::new();
    let mut client_name = String::new();
    let mut version: Option<String> = None;

    let mut pos = 0;
    while pos < bytes.len() {
        let (field, wire, next) = read_tag(bytes, pos)?;
        pos = next;
        match (field, wire) {
            (1, 2) => {
                let (s, after) = read_len_delimited(bytes, pos)?;
                pos = after;
                name = String::from_utf8_lossy(s).trim().to_string();
            }
            (3, 2) => {
                let (s, after) = read_len_delimited(bytes, pos)?;
                pos = after;
                let (loc, cname) = decode_client(s);
                if !loc.is_empty() {
                    location = loc;
                }
                if !cname.is_empty() {
                    client_name = cname;
                }
            }
            (4, 2) => {
                let (s, after) = read_len_delimited(bytes, pos)?;
                pos = after;
                if let Some(v) = decode_install_info(s) {
                    version = Some(v);
                }
            }
            (6, 2) => {
                let (s, after) = read_len_delimited(bytes, pos)?;
                pos = after;
                family = String::from_utf8_lossy(s).trim().to_string();
            }
            _ => {
                pos = skip_wire_value(bytes, pos, wire)?;
            }
        }
    }

    let is_wow = family.eq_ignore_ascii_case("wow")
        || name.to_ascii_lowercase().starts_with("wow");
    if !is_wow || location.is_empty() {
        return None;
    }

    let flavor = Flavor::from_dir_name(&client_name)
        .or_else(|| flavor_from_product_code(&name));

    Some(BnetProduct {
        product_code: name,
        install_root: PathBuf::from(location),
        flavor,
        version,
    })
}

fn decode_client(bytes: &[u8]) -> (String, String) {
    let mut location = String::new();
    let mut name = String::new();
    let mut pos = 0;
    while pos < bytes.len() {
        let Some((field, wire, next)) = read_tag(bytes, pos) else {
            break;
        };
        pos = next;
        match (field, wire) {
            (1, 2) => {
                let Some((s, after)) = read_len_delimited(bytes, pos) else {
                    break;
                };
                pos = after;
                location = String::from_utf8_lossy(s).trim().to_string();
            }
            (13, 2) => {
                let Some((s, after)) = read_len_delimited(bytes, pos) else {
                    break;
                };
                pos = after;
                name = String::from_utf8_lossy(s).trim().to_string();
            }
            _ => {
                let Some(after) = skip_wire_value(bytes, pos, wire) else {
                    break;
                };
                pos = after;
            }
        }
    }
    (location, name)
}

fn decode_install_info(bytes: &[u8]) -> Option<String> {
    let mut pos = 0;
    while pos < bytes.len() {
        let (field, wire, next) = read_tag(bytes, pos)?;
        pos = next;
        match (field, wire) {
            (1, 2) => {
                let (s, after) = read_len_delimited(bytes, pos)?;
                pos = after;
                if let Some(v) = decode_version_info(s) {
                    return Some(v);
                }
            }
            _ => {
                pos = skip_wire_value(bytes, pos, wire)?;
            }
        }
    }
    None
}

fn decode_version_info(bytes: &[u8]) -> Option<String> {
    let mut pos = 0;
    while pos < bytes.len() {
        let (field, wire, next) = read_tag(bytes, pos)?;
        pos = next;
        match (field, wire) {
            (7, 2) => {
                let (s, _after) = read_len_delimited(bytes, pos)?;
                let v = String::from_utf8_lossy(s).trim().to_string();
                if !v.is_empty() {
                    return Some(v);
                }
                return None;
            }
            _ => {
                pos = skip_wire_value(bytes, pos, wire)?;
            }
        }
    }
    None
}

fn read_varint(bytes: &[u8], mut pos: usize) -> Option<(u64, usize)> {
    let mut result = 0u64;
    let mut shift = 0u32;
    while pos < bytes.len() && shift < 64 {
        let b = bytes[pos];
        pos += 1;
        result |= ((b & 0x7f) as u64) << shift;
        if (b & 0x80) == 0 {
            return Some((result, pos));
        }
        shift += 7;
    }
    None
}

fn read_tag(bytes: &[u8], pos: usize) -> Option<(u32, u8, usize)> {
    let (v, next) = read_varint(bytes, pos)?;
    let field = (v >> 3) as u32;
    let wire = (v & 0x07) as u8;
    Some((field, wire, next))
}

fn read_len_delimited(bytes: &[u8], pos: usize) -> Option<(&[u8], usize)> {
    let (len, start) = read_varint(bytes, pos)?;
    let end = start.checked_add(len as usize)?;
    if end > bytes.len() {
        return None;
    }
    Some((&bytes[start..end], end))
}

fn skip_wire_value(bytes: &[u8], pos: usize, wire: u8) -> Option<usize> {
    match wire {
        0 => read_varint(bytes, pos).map(|(_, next)| next),
        1 => pos.checked_add(8).filter(|&end| end <= bytes.len()),
        2 => read_len_delimited(bytes, pos).map(|(_, next)| next),
        5 => pos.checked_add(4).filter(|&end| end <= bytes.len()),
        _ => None,
    }
}

/// Locate and decode Battle.net `product.db` files on the current OS (Windows, macOS, and Linux
/// Wine/Lutris prefixes). On Linux Wine prefixes, translates `C:/...` paths back into the prefix's
/// `drive_c/...` directory.
pub fn discover_bnet_products() -> Vec<BnetProduct> {
    let mut out = Vec::new();
    for (db_path, wine_prefix_drive_c) in candidate_product_db_paths() {
        let Ok(bytes) = std::fs::read(&db_path) else {
            continue;
        };
        for mut prod in decode_product_db(&bytes) {
            if let Some(ref drive_c) = wine_prefix_drive_c {
                prod.install_root = map_wine_path(&prod.install_root, drive_c);
            }
            out.push(prod);
        }
    }
    out
}

/// Translate a Windows path stored inside a Linux Wine `product.db` (e.g. `C:/Program Files (x86)/World of Warcraft`)
/// into its host Linux path under `drive_c` (or `dosdevices/z:` for Z: mounts).
fn map_wine_path(raw: &Path, drive_c: &Path) -> PathBuf {
    let s = raw.to_string_lossy().replace('\\', "/");
    if s.starts_with('/') {
        return PathBuf::from(s);
    }
    if s.len() >= 3 && s.as_bytes()[1] == b':' {
        let drive = (s.as_bytes()[0] as char).to_ascii_lowercase();
        let rest = s[2..].trim_start_matches('/');
        if drive == 'c' {
            return drive_c.join(rest);
        }
        if drive == 'z' {
            return PathBuf::from(format!("/{rest}"));
        }
        if let Some(prefix_root) = drive_c.parent() {
            let dos_dev = prefix_root.join("dosdevices").join(format!("{drive}:"));
            if dos_dev.exists() {
                return dos_dev.join(rest);
            }
        }
    }
    raw.to_path_buf()
}

fn candidate_product_db_paths() -> Vec<(PathBuf, Option<PathBuf>)> {
    let mut out = Vec::new();

    #[cfg(target_os = "windows")]
    {
        let prog_data = std::env::var_os("ProgramData")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
        out.push((
            prog_data.join("Battle.net").join("Agent").join("product.db"),
            None,
        ));
    }

    #[cfg(target_os = "macos")]
    {
        out.push((
            PathBuf::from("/Users/Shared/Battle.net/Agent/product.db"),
            None,
        ));
    }

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let mut drive_c_dirs: Vec<PathBuf> = Vec::new();

        // Check Lutris default game_path in `~/.config/lutris/system.yml`
        if let Some(home) = dirs::home_dir() {
            let lutris_cfg = home.join(".config/lutris/system.yml");
            if let Ok(text) = std::fs::read_to_string(&lutris_cfg) {
                for line in text.lines() {
                    let trimmed = line.trim();
                    if let Some(val) = trimmed.strip_prefix("game_path:") {
                        let base = PathBuf::from(val.trim().trim_matches(['\'', '"']));
                        for sub in [
                            "battlenet/drive_c",
                            "battle-net/drive_c",
                            "world-of-warcraft/drive_c",
                            "world-of-warcraft-classic/drive_c",
                        ] {
                            drive_c_dirs.push(base.join(sub));
                        }
                    }
                }
            }

            for sub in [
                "Games/battlenet/drive_c",
                "Games/battle-net/drive_c",
                "Games/world-of-warcraft/drive_c",
                ".wine/drive_c",
            ] {
                drive_c_dirs.push(home.join(sub));
            }
        }

        for abs in [
            "/mnt/games/Battle.net/drive_c",
            "/mnt/games/battlenet/drive_c",
            "/mnt/games/World of Warcraft/drive_c",
        ] {
            drive_c_dirs.push(PathBuf::from(abs));
        }

        for drive_c in drive_c_dirs {
            let db = drive_c.join("ProgramData/Battle.net/Agent/product.db");
            if db.is_file() {
                out.push((db, Some(drive_c)));
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_varint(mut v: u64, out: &mut Vec<u8>) {
        loop {
            let mut b = (v & 0x7f) as u8;
            v >>= 7;
            if v != 0 {
                b |= 0x80;
            }
            out.push(b);
            if v == 0 {
                break;
            }
        }
    }

    fn encode_len_field(field: u32, payload: &[u8], out: &mut Vec<u8>) {
        encode_varint(((field as u64) << 3) | 2, out);
        encode_varint(payload.len() as u64, out);
        out.extend_from_slice(payload);
    }

    #[test]
    fn decodes_minimal_product_db_protobuf() {
        let mut version_info = Vec::new();
        encode_len_field(7, b"12.1.5.70688", &mut version_info);

        let mut install_info = Vec::new();
        encode_len_field(1, &version_info, &mut install_info);

        let mut client = Vec::new();
        encode_len_field(1, b"/mnt/games/World of Warcraft", &mut client);
        encode_len_field(13, b"_retail_", &mut client);

        let mut product = Vec::new();
        encode_len_field(1, b"wow", &mut product);
        encode_len_field(3, &client, &mut product);
        encode_len_field(4, &install_info, &mut product);
        encode_len_field(6, b"wow", &mut product);

        let mut db = Vec::new();
        encode_len_field(1, &product, &mut db);

        let decoded = decode_product_db(&db);
        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].flavor, Some(Flavor::Retail));
        assert_eq!(
            decoded[0].install_root,
            PathBuf::from("/mnt/games/World of Warcraft")
        );
        assert_eq!(decoded[0].version.as_deref(), Some("12.1.5.70688"));
    }

    #[test]
    fn parses_build_info_table() {
        let sample = "\
Branch!STRING:0|Active!DEC:1|Build Key!HEX:16|Version!STRING:0|Product!STRING:0
us|1|abcd|12.1.5.70688|wow
us|1|ef01|1.60.1.99999|wow_forever
us|0|9999|11.0.0.11111|wow
";
        let map = parse_build_info_str(sample);
        assert_eq!(map.get(&Flavor::Retail).map(String::as_str), Some("12.1.5.70688"));
        assert_eq!(map.get(&Flavor::Forever).map(String::as_str), Some("1.60.1.99999"));
    }

    #[test]
    fn compares_patch_versions_accurately() {
        assert!(is_target_newer_than_installed("12.2.0", "12.1.5.70688"));
        assert!(!is_target_newer_than_installed("12.1.5", "12.1.5.70688"));
        assert!(!is_target_newer_than_installed("12.1.0", "12.1.5.70688"));
        assert_eq!(interface_to_version_string(120107).as_deref(), Some("12.1.7"));
        assert_eq!(interface_to_version_string(16001).as_deref(), Some("1.60.1"));
        assert_eq!(version_string_to_interface("12.1.5.70688"), Some(120105));
    }
}
