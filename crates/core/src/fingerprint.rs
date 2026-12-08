use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Compute CurseForge's MurmurHash2 (32-bit, seed 1) over bytes with whitespace
/// bytes (`\t`, `\n`, `\r`, `' '`) stripped.
pub fn murmur2_cf(bytes: &[u8]) -> u32 {
    let filtered: Vec<u8> = bytes
        .iter()
        .copied()
        .filter(|&b| !matches!(b, 9 | 10 | 13 | 32))
        .collect();
    murmur2_raw(&filtered, 1)
}

fn murmur2_raw(data: &[u8], seed: u32) -> u32 {
    const M: u32 = 0x5bd1_e995;
    const R: u32 = 24;

    let len = data.len() as u32;
    let mut h: u32 = seed ^ len;

    let chunks = data.chunks_exact(4);
    let rem = chunks.remainder();

    for chunk in chunks {
        let mut k = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        k = k.wrapping_mul(M);
        k ^= k >> R;
        k = k.wrapping_mul(M);
        h = h.wrapping_mul(M);
        h ^= k;
    }

    match rem.len() {
        3 => {
            h ^= (rem[2] as u32) << 16;
            h ^= (rem[1] as u32) << 8;
            h ^= rem[0] as u32;
            h = h.wrapping_mul(M);
        }
        2 => {
            h ^= (rem[1] as u32) << 8;
            h ^= rem[0] as u32;
            h = h.wrapping_mul(M);
        }
        1 => {
            h ^= rem[0] as u32;
            h = h.wrapping_mul(M);
        }
        _ => {}
    }

    h ^= h >> 13;
    h = h.wrapping_mul(M);
    h ^= h >> 15;
    h
}

/// Compute a WoW addon directory fingerprint compatible with CurseForge `/v1/fingerprints/1`.
/// Follows `.toc` file references (and `.xml` `<Script>`/`<Include>` tags) plus the `.toc` files themselves.
pub fn fingerprint_addon_dir(addon_dir: &Path) -> Option<u32> {
    let mut files: BTreeSet<PathBuf> = BTreeSet::new();
    let entries = std::fs::read_dir(addon_dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file()
            && p.extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("toc"))
                .unwrap_or(false)
        {
            collect_from_toc(addon_dir, &p, &mut files);
        }
    }

    if files.is_empty() {
        return None;
    }

    let mut hashes: Vec<u32> = Vec::with_capacity(files.len());
    for f in files {
        if let Ok(bytes) = std::fs::read(&f) {
            hashes.push(murmur2_cf(&bytes));
        }
    }
    hashes.sort_unstable();
    let joined: String = hashes.into_iter().map(|h| h.to_string()).collect();
    Some(murmur2_raw(joined.as_bytes(), 1))
}

fn collect_from_toc(root: &Path, toc_path: &Path, out: &mut BTreeSet<PathBuf>) {
    if !out.insert(toc_path.to_path_buf()) {
        return;
    }
    let Ok(text) = std::fs::read_to_string(toc_path) else {
        return;
    };
    for line in text.lines() {
        let trimmed = line.trim().trim_start_matches('\u{feff}');
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let rel = trimmed.replace('\\', "/");
        if let Some(resolved) = resolve_case_insensitive(root, &rel) {
            if resolved.is_file() {
                let is_xml = resolved
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("xml"))
                    .unwrap_or(false);
                if out.insert(resolved.clone()) && is_xml {
                    collect_from_xml(&resolved, out);
                }
            }
        }
    }
}

fn collect_from_xml(xml_path: &Path, out: &mut BTreeSet<PathBuf>) {
    let Some(parent) = xml_path.parent() else {
        return;
    };
    let Ok(text) = std::fs::read_to_string(xml_path) else {
        return;
    };
    // Lightweight attribute scan for file="..."
    let mut rest = text.as_str();
    while let Some(idx) = rest.find("file=") {
        rest = &rest[idx + 5..];
        let quote = match rest.as_bytes().first() {
            Some(b'"') => '"',
            Some(b'\'') => '\'',
            _ => continue,
        };
        rest = &rest[1..];
        let Some(end) = rest.find(quote) else {
            break;
        };
        let rel = rest[..end].replace('\\', "/");
        rest = &rest[end + 1..];
        if let Some(resolved) = resolve_case_insensitive(parent, &rel) {
            if resolved.is_file() {
                let is_xml = resolved
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("xml"))
                    .unwrap_or(false);
                if out.insert(resolved.clone()) && is_xml {
                    collect_from_xml(&resolved, out);
                }
            }
        }
    }
}

fn resolve_case_insensitive(base: &Path, rel: &str) -> Option<PathBuf> {
    let direct = base.join(rel);
    if direct.exists() {
        return Some(direct);
    }
    let mut cur = base.to_path_buf();
    for seg in rel.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            cur.pop();
            continue;
        }
        let next = cur.join(seg);
        if next.exists() {
            cur = next;
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&cur) else {
            return None;
        };
        let found = rd.flatten().find(|e| {
            e.file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case(seg)
        });
        cur = found?.path();
    }
    Some(cur)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn murmur2_ignores_whitespace() {
        assert_eq!(murmur2_cf(b"hello world\r\n\t"), murmur2_cf(b"helloworld"));
    }
}
