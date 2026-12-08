pub mod curseforge;
pub mod github;
pub mod tukui;
pub mod wowi;

/// Parse `owner/repo` from a GitHub URL (including `/issues`, `/releases`, `/wiki`, `.git`).
pub fn extract_github_repo(url: &str) -> Option<String> {
    let lower = url.to_ascii_lowercase();
    let idx = lower.find("github.com/")?;
    let rest = &url[idx + "github.com/".len()..];
    let mut parts = rest.split('/').filter(|s| !s.is_empty());
    let owner = parts.next()?.trim();
    let repo = parts
        .next()?
        .trim()
        .trim_end_matches(".git")
        .split(['?', '#'])
        .next()?;
    if owner.is_empty() || repo.is_empty() {
        return None;
    }
    // Skip repos that are issue-trackers-only (e.g. `ForeverFishing-Issues`)
    if repo.to_ascii_lowercase().ends_with("-issues") {
        return None;
    }
    Some(format!("{owner}/{repo}"))
}

/// Verified official GitHub release repos for popular WoW addons whose CurseForge
/// listing either omits `sourceUrl` or opts out of 3rd-party CurseForge distribution.
pub fn known_github_fallback(curseforge_id: u32) -> Option<&'static str> {
    match curseforge_id {
        26120 => Some("Nevcairiel/GatherMate2"),
        413260 => Some("moody/dejunk"),
        312940 => Some("ollidiemaus/AutoPotion"),
        1259953 => Some("peavers-warcraft/PeaversCommons"),
        1537388 => Some("peavers-warcraft/PeaversConfig"),
        1184820 => Some("peavers-warcraft/PeaversTalents"),
        1198986 => Some("peavers-warcraft/PeaversTalentsData"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_github_owner_repo() {
        assert_eq!(
            extract_github_repo("https://github.com/moody/Dejunk/issues"),
            Some("moody/Dejunk".into())
        );
        assert_eq!(
            extract_github_repo("https://github.com/ollidiemaus/AutoPotion.git"),
            Some("ollidiemaus/AutoPotion".into())
        );
        assert_eq!(
            extract_github_repo("https://github.com/Hamish336/ForeverFishing-Issues/issues"),
            None
        );
    }
}
