use crate::logic::review::text::{trim, utf16_len};
use roger_protocol::{OrchTask, ProjectRepoIndex, RepoDomainNode};

fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

fn strip_line_fragment(path: &str) -> &str {
    let Some((head, fragment)) = path.rsplit_once('#') else {
        return path;
    };
    let lines = |text: &str| text.strip_prefix(['L', 'l']).map(str::to_string);
    let is_fragment = match fragment.split_once('-') {
        None => lines(fragment).is_some_and(|from| is_digits(&from)),
        Some((from, to)) => {
            lines(from).is_some_and(|from| is_digits(&from))
                && is_digits(&lines(to).unwrap_or_else(|| to.to_string()))
        }
    };
    if is_fragment {
        head
    } else {
        path
    }
}

fn strip_line_number(path: &str) -> &str {
    match path.rsplit_once(':') {
        Some((head, number)) if is_digits(number) => head,
        _ => path,
    }
}

/// Repo-relative POSIX path for a file reference, or `None` for URLs and paths outside the repo.
/// Line suffixes such as `:42:10` and `#L10-L20` are dropped.
pub fn normalize_repo_relative_path(
    raw: &str,
    repo_path: Option<&str>,
    worktree_path: Option<&str>,
) -> Option<String> {
    const QUOTES: [char; 3] = ['"', '\'', '`'];
    let quoted = trim(raw);
    let quoted = quoted.strip_prefix(QUOTES).unwrap_or(quoted);
    let slashed = quoted
        .strip_suffix(QUOTES)
        .unwrap_or(quoted)
        .replace('\\', "/");
    if slashed.is_empty()
        || slashed.contains('\n')
        || slashed.starts_with("http://")
        || slashed.starts_with("https://")
    {
        return None;
    }
    let path = strip_line_number(strip_line_number(strip_line_fragment(&slashed)));

    for root in [worktree_path, repo_path].into_iter().flatten() {
        let root = trim(root).replace('\\', "/");
        let root = root.trim_end_matches('/');
        if root.is_empty() {
            continue;
        }
        match path.strip_prefix(root) {
            Some("") => return Some(String::new()),
            Some(rest) if rest.starts_with('/') => return Some(rest[1..].to_string()),
            _ => {}
        }
    }

    // why: agents can report a worktree the task record does not name, laid out as
    // `.../worktrees/<repo>/<branch>/<path>`.
    if let Some((_, after)) = path.split_once("/worktrees/") {
        if let Some(relative) = after.splitn(3, '/').nth(2) {
            return Some(relative.to_string());
        }
    }
    let path = path.strip_prefix("./").unwrap_or(path);
    (!path.starts_with('/')).then(|| path.to_string())
}

pub fn match_glob(pattern: &str, path: &str) -> bool {
    let pattern = trim(pattern);
    let pattern = pattern.strip_prefix("./").unwrap_or(pattern);
    let inside = |dir: &str| {
        path.strip_prefix(dir)
            .and_then(|rest| rest.strip_prefix('/'))
    };
    if pattern.is_empty() {
        return false;
    }
    if matches!(pattern, "*" | "**" | "**/*") {
        return true;
    }
    if let Some(dir) = pattern.strip_suffix("/**") {
        let dir = dir.trim_end_matches('/');
        return path == dir || inside(dir).is_some();
    }
    if let Some(dir) = pattern.strip_suffix("/*") {
        return inside(dir.trim_end_matches('/')).is_some_and(|rest| !rest.contains('/'));
    }
    if pattern.ends_with('/') {
        return path.starts_with(pattern);
    }
    if !pattern.contains('*') {
        return path == pattern || inside(pattern).is_some();
    }
    let mut rest = path;
    for part in pattern.split('*').filter(|part| !part.is_empty()) {
        match rest.split_once(part) {
            Some((_, after)) => rest = after,
            None => return false,
        }
    }
    true
}

pub(super) fn strip_glob_suffix(pattern: &str) -> &str {
    let pattern = pattern.strip_suffix("/**").unwrap_or(pattern);
    pattern.strip_suffix("/*").unwrap_or(pattern)
}

fn glob_specificity(pattern: &str) -> usize {
    let dir = strip_glob_suffix(trim(pattern));
    let segments = dir.split('/').filter(|s| !s.is_empty()).count();
    segments * 100 + utf16_len(dir)
}

/// Most specific glob of `domain` that matches, with its score. The first wins a tie.
pub(super) fn best_glob<'a>(domain: &'a RepoDomainNode, path: &str) -> Option<(usize, &'a str)> {
    let mut best: Option<(usize, &str)> = None;
    for glob in domain.globs.iter().filter(|glob| match_glob(glob, path)) {
        let score = glob_specificity(glob);
        if best.is_none_or(|(top, _)| score > top) {
            best = Some((score, glob));
        }
    }
    best
}

pub(super) fn clean_relative(path: &str) -> String {
    let path = trim(path).replace('\\', "/");
    path.strip_prefix("./").unwrap_or(&path).to_string()
}

pub(super) fn match_domain_index(domains: &[RepoDomainNode], path: &str) -> Option<usize> {
    let path = clean_relative(path);
    if path.is_empty() {
        return None;
    }
    let mut best: Option<(usize, usize)> = None;
    for (index, domain) in domains.iter().enumerate() {
        if let Some((score, _)) = best_glob(domain, &path) {
            if best.is_none_or(|(top, _)| score > top) {
                best = Some((score, index));
            }
        }
    }
    best.map(|(_, index)| index)
}

/// Domain whose most specific glob covers a repo-relative path.
pub fn match_path_to_domain<'a>(
    domains: &'a [RepoDomainNode],
    path: &str,
) -> Option<&'a RepoDomainNode> {
    match_domain_index(domains, path).map(|index| &domains[index])
}

/// Indexed project a task belongs to: its own project, else the repo its worktree sits under.
pub fn resolve_task_repo<'a>(
    task: &OrchTask,
    indexes: &'a [ProjectRepoIndex],
) -> Option<&'a ProjectRepoIndex> {
    let own = task.project_id.as_ref().filter(|id| !id.is_empty());
    if let Some(index) = own.and_then(|id| indexes.iter().find(|index| index.project_id == *id)) {
        return Some(index);
    }
    let worktree = task
        .worktree_path
        .as_ref()?
        .replace('\\', "/")
        .to_lowercase();
    indexes
        .iter()
        .find(|index| worktree.contains(&format!("/worktrees/{}/", index.repo_name.to_lowercase())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::review::test_support::domain;

    #[test]
    fn strips_repo_root_worktree_prefix_and_line_suffixes() {
        let normalize = |raw| normalize_repo_relative_path(raw, Some("/Users/dev/roger"), None);
        assert_eq!(
            normalize("/Users/dev/roger/src/lib/stores/app.svelte.ts:42:10").as_deref(),
            Some("src/lib/stores/app.svelte.ts")
        );
        assert_eq!(
            normalize("/Users/dev/Library/Application Support/Clankers/worktrees/roger/feat-net/backend/src/http/projects.rs#L10-L20").as_deref(),
            Some("backend/src/http/projects.rs")
        );
        assert_eq!(normalize("/etc/hosts"), None);
        assert_eq!(normalize("https://x.test/a.ts"), None);
        assert_eq!(normalize("/Users/dev/roger").as_deref(), Some(""));
    }

    #[test]
    fn the_most_specific_glob_wins() {
        let domains = [
            domain("src-lib", "Lib", "core", "src/lib/**"),
            domain(
                "orch",
                "Orchestrator UI",
                "core",
                "src/lib/components/orchestrator/**",
            ),
        ];
        let matched = |path| match_path_to_domain(&domains, path).map(|d| d.id.as_str());
        assert_eq!(
            matched("src/lib/components/orchestrator/RepoDomainNetwork.svelte"),
            Some("orch")
        );
        assert_eq!(matched("src/lib/api.ts"), Some("src-lib"));
        assert_eq!(matched("README.md"), None);
    }

    #[test]
    fn globs_cover_directories_files_and_wildcards() {
        assert!(match_glob("src/*", "src/a.ts"));
        assert!(!match_glob("src/*", "src/lib/a.ts"));
        assert!(match_glob("Cargo.toml", "Cargo.toml"));
        assert!(match_glob("src/*.test.ts", "src/é.test.ts"));
        assert!(!match_glob("src/**", "srcs/a.ts"));
    }
}
