use ring::digest::{digest, SHA256};

fn valid_github_segment(seg: &str) -> bool {
    if seg.is_empty() || seg.len() > 100 || seg.starts_with('-') || seg == "." || seg == ".." {
        return false;
    }
    seg.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

pub fn parse_github_repo(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let rest = if let Some(s) = trimmed
        .strip_prefix("https://github.com/")
        .or_else(|| trimmed.strip_prefix("http://github.com/"))
        .or_else(|| trimmed.strip_prefix("ssh://git@github.com/"))
        .or_else(|| trimmed.strip_prefix("git@github.com:"))
        .or_else(|| trimmed.strip_prefix("github.com/"))
    {
        s
    } else if trimmed.contains("://") || trimmed.contains('@') || trimmed.contains(':') {
        return None;
    } else {
        trimmed
    };
    let mut parts = rest.split('/');
    let owner = parts.next()?.trim();
    let repo_raw = parts.next()?.trim();
    if parts.next().is_some() {
        return None;
    }
    let repo = repo_raw.strip_suffix(".git").unwrap_or(repo_raw);
    if !valid_github_segment(owner) || !valid_github_segment(repo) {
        return None;
    }
    Some(format!("{owner}/{repo}"))
}

pub fn canonical_https_url(github_repo: &str) -> String {
    format!("https://github.com/{github_repo}.git")
}

pub fn github_owner(github_repo: &str) -> Option<&str> {
    github_repo.split_once('/').map(|(owner, _)| owner)
}

pub fn github_repo_name(github_repo: &str) -> Option<&str> {
    github_repo.split_once('/').map(|(_, repo)| repo)
}

pub fn repo_id_for_github(github_repo: &str) -> String {
    let lower = github_repo.trim().to_ascii_lowercase();
    let hash = digest(&SHA256, lower.as_bytes());
    let mut hex = String::with_capacity(19);
    hex.push_str("gh-");
    for byte in &hash.as_ref()[..8] {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

pub fn repo_id_for_local(project_id: &str) -> String {
    format!("local-{project_id}")
}

pub fn same_github_repo(a: &str, b: &str) -> bool {
    match (parse_github_repo(a), parse_github_repo(b)) {
        (Some(na), Some(nb)) => na.eq_ignore_ascii_case(&nb),
        _ => false,
    }
}
