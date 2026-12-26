use super::paths::{best_glob, clean_relative, strip_glob_suffix};
use crate::logic::review::text::{is_space, trim};
use roger_protocol::RepoDomainNode;

/// A new folder or file under a domain that the cached index does not know yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmergingItem {
    pub id: String,
    pub label: String,
    pub path: String,
}

fn brand_label(word: &str) -> Option<&'static str> {
    Some(match word {
        "github" => "GitHub",
        "gitlab" => "GitLab",
        "openai" => "OpenAI",
        "oauth" => "OAuth",
        "graphql" => "GraphQL",
        "postgresql" => "PostgreSQL",
        "sqlite" => "SQLite",
        "mcp" => "MCP",
        "http" => "HTTP",
        "api" => "API",
        "sdk" => "SDK",
        "cli" => "CLI",
        "ui" => "UI",
        "ws" => "WebSocket",
        _ => return None,
    })
}

fn title_word(word: &str) -> String {
    let lower = word.to_lowercase();
    if let Some(brand) = brand_label(&lower) {
        return brand.to_string();
    }
    let mut chars = lower.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + chars.as_str()
    })
}

fn format_label(name: &str) -> String {
    let stem = match name.rsplit_once('.') {
        Some((stem, extension))
            if (1..=8).contains(&extension.len())
                && extension.bytes().all(|b| b.is_ascii_alphanumeric()) =>
        {
            stem
        }
        _ => name,
    };
    let mut spaced = String::with_capacity(stem.len() + 4);
    let mut previous = ' ';
    for c in stem.chars() {
        if c.is_ascii_uppercase() && (previous.is_ascii_lowercase() || previous.is_ascii_digit()) {
            spaced.push(' ');
        }
        spaced.push(c);
        previous = c;
    }
    let words: Vec<String> = spaced
        .split(|c| is_space(c) || matches!(c, '-' | '_' | '.'))
        .filter(|word| !word.is_empty())
        .map(title_word)
        .collect();
    if words.is_empty() {
        name.to_string()
    } else {
        words.join(" ")
    }
}

fn has_stem(lower_file: &str, stems: &[&str]) -> bool {
    lower_file.split_once('.').is_some_and(|(stem, extension)| {
        stems.contains(&stem)
            && !extension.is_empty()
            && extension.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

/// Names the new folder or file that `path` adds under `domain`. `None` for barrel files, docs and
/// anything already indexed.
pub fn derive_emerging_item(domain: &RepoDomainNode, path: &str) -> Option<EmergingItem> {
    const BARRELS: [&str; 5] = ["mod", "index", "lib", "main", "types"];
    const BARRELS_IN_KNOWN_DIR: [&str; 7] =
        ["mod", "index", "lib", "main", "types", "utils", "helpers"];

    let path = clean_relative(path);
    let prefix = best_glob(domain, &path).map_or("", |(_, glob)| {
        let glob = trim(glob);
        strip_glob_suffix(glob.strip_prefix("./").unwrap_or(glob)).trim_end_matches('/')
    });
    let inside = match prefix {
        "" => None,
        prefix => path
            .strip_prefix(prefix)
            .and_then(|rest| rest.strip_prefix('/')),
    };
    let remainder = inside.unwrap_or(&path);
    if remainder.is_empty() {
        return None;
    }
    let item = |name: &str, path: &str| EmergingItem {
        id: format!("{}:add:{}", domain.id, path.to_lowercase()),
        label: format_label(name),
        path: path.to_string(),
    };
    let new_file = |name: &str, barrels: &[&str]| {
        let lower_name = name.to_lowercase();
        let lower_path = path.to_lowercase();
        let known = name.is_empty()
            || domain
                .entry_points
                .iter()
                .any(|entry| entry.to_lowercase() == lower_path)
            || has_stem(&lower_name, barrels)
            || lower_name.ends_with(".md");
        (!known).then(|| item(name, &path))
    };

    let Some((folder, inner)) = remainder.split_once('/').filter(|(f, _)| !f.is_empty()) else {
        return new_file(remainder, &BARRELS);
    };
    let folder_path = match prefix {
        "" => folder.to_string(),
        prefix => format!("{prefix}/{folder}"),
    };
    let lower_folder = folder_path.to_lowercase();
    if domain
        .submodules
        .iter()
        .any(|sub| sub.path.to_lowercase() == lower_folder)
    {
        let leaf = inner.rsplit('/').next().unwrap_or(inner);
        return new_file(leaf, &BARRELS_IN_KNOWN_DIR);
    }
    Some(item(folder, &folder_path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::review::test_support::domain;
    use roger_protocol::RepoSubmodule;

    #[test]
    fn labels_read_as_words_and_brand_names() {
        assert_eq!(format_label("newFeature"), "New Feature");
        assert_eq!(
            format_label("github_oauth-client.ts"),
            "GitHub OAuth Client"
        );
        assert_eq!(format_label("GraphLegend.svelte"), "Graph Legend");
        assert_eq!(format_label("__"), "__");
    }

    #[test]
    fn known_folders_surface_only_distinct_new_files() {
        let node = RepoDomainNode {
            submodules: vec![RepoSubmodule {
                path: "src/slack".into(),
                ..RepoSubmodule::default()
            }],
            ..domain("int", "Integrations", "api", "src/**")
        };
        let derived = |path| derive_emerging_item(&node, path).map(|item| item.path);
        assert_eq!(derived("src/slack/utils.rs"), None);
        assert_eq!(derived("src/slack/README.md"), None);
        assert_eq!(
            derived("src/slack/api/events.rs").as_deref(),
            Some("src/slack/api/events.rs")
        );
        assert_eq!(derived("src/jira/mod.rs").as_deref(), Some("src/jira"));
        assert_eq!(derived("src/mod.rs"), None);
        assert_eq!(derived("src/utils.rs").as_deref(), Some("src/utils.rs"));
    }
}
