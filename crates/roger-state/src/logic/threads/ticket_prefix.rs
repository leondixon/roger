use roger_protocol::Project;
use std::collections::HashSet;

pub fn is_ticket_prefix(text: &str) -> bool {
    (2..=6).contains(&text.len())
        && text.starts_with(|c: char| c.is_ascii_uppercase())
        && text
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

pub fn normalize_ticket_prefix(raw: &str) -> String {
    raw.trim().to_uppercase()
}

/// What is wrong with a prefix, or None when it can be used.
pub fn validate_ticket_prefix(
    raw: &str,
    projects: &[Project],
    exclude_project_id: Option<&str>,
) -> Option<String> {
    let prefix = normalize_ticket_prefix(raw);
    if !is_ticket_prefix(&prefix) {
        return Some("Use 2–6 uppercase letters or digits, starting with a letter.".into());
    }
    projects
        .iter()
        .find(|project| {
            Some(project.id.as_str()) != exclude_project_id
                && project.ticket_prefix.to_uppercase() == prefix
        })
        .map(|other| format!("Already used by {}.", other.name))
}

fn tokenize_name(name: &str) -> Vec<String> {
    let chars: Vec<char> = name.chars().collect();
    let mut spaced = String::with_capacity(name.len() + 4);
    for (index, c) in chars.iter().enumerate() {
        let previous = index.checked_sub(1).map(|previous| chars[previous]);
        let starts_word = c.is_ascii_uppercase()
            && previous.is_some_and(|previous| {
                previous.is_ascii_lowercase()
                    || previous.is_ascii_digit()
                    || (previous.is_ascii_uppercase()
                        && chars.get(index + 1).is_some_and(char::is_ascii_lowercase))
            });
        if starts_word {
            spaced.push(' ');
        }
        spaced.push(*c);
    }
    spaced
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_uppercase)
        .collect()
}

fn head(text: &str, len: usize) -> &str {
    &text[..len.min(text.len())]
}

fn consonant_skeleton(word: &str) -> String {
    word.char_indices()
        .filter(|(index, c)| *index == 0 || (c.is_ascii_alphabetic() && !"AEIOU".contains(*c)))
        .map(|(_, c)| c)
        .collect()
}

fn prefix_candidates(words: &[String], avoid: &HashSet<String>) -> Vec<String> {
    let mut candidates: Vec<String> = Vec::new();
    let mut push = |raw: String| {
        if is_ticket_prefix(&raw) && !candidates.contains(&raw) {
            candidates.push(raw);
        }
    };
    match words {
        [] => {}
        [word] => {
            if word.len() <= 5 {
                push(word.clone());
            }
            if avoid.contains(word) || avoid.contains(head(word, 5)) {
                push(format!("R{}", head(word, 5)));
            }
            for len in [5, 4, 3, 2] {
                push(head(word, len).to_owned());
            }
            let skeleton = consonant_skeleton(word);
            push(head(&skeleton, 4).to_owned());
            push(head(&skeleton, 3).to_owned());
            push(format!("R{}", head(word, 5)));
            push(format!("R{}", head(word, 3)));
        }
        [first, second, ..] => {
            let next = head(second, 1);
            if first.len() <= 3 {
                push(format!("{first}{next}"));
            }
            let initials: String = words.iter().take(6).map(|word| head(word, 1)).collect();
            if words.len() >= 3 {
                push(initials.clone());
            }
            push(format!("{}{next}", head(first, 3)));
            push(format!("{}{next}", head(first, 2)));
            push(head(second, 5).to_owned());
            push(head(first, 5).to_owned());
            push(initials);
            if let Some(best) = candidates.first() {
                let fallback = format!("R{}", head(best, 5));
                if is_ticket_prefix(&fallback) && !candidates.contains(&fallback) {
                    candidates.push(fallback);
                }
            }
        }
    }
    candidates
}

pub fn suggest_ticket_prefix(
    name: &str,
    used_prefixes: &[&str],
    avoid_linear_keys: &[&str],
) -> String {
    let upper =
        |keys: &[&str]| -> HashSet<String> { keys.iter().map(|key| key.to_uppercase()).collect() };
    let (used, avoid) = (upper(used_prefixes), upper(avoid_linear_keys));
    let mut candidates = prefix_candidates(&tokenize_name(name), &avoid);
    if candidates.is_empty() {
        candidates.push("PRJ".into());
    }
    if let Some(free) = candidates
        .iter()
        .find(|candidate| !used.contains(*candidate) && !avoid.contains(*candidate))
    {
        return free.clone();
    }

    let stem = head(&candidates[0], 5);
    let numbered = |n: u32| {
        let suffix = n.to_string();
        format!("{}{suffix}", head(stem, 6 - suffix.len()))
    };
    (2..1_000)
        .map(numbered)
        .find(|candidate| {
            is_ticket_prefix(candidate) && !used.contains(candidate) && !avoid.contains(candidate)
        })
        .or_else(|| {
            (2..10_000)
                .map(numbered)
                .find(|candidate| is_ticket_prefix(candidate) && !used.contains(candidate))
        })
        .unwrap_or_else(|| "PRJ".into())
}

/// The prefix, when it is also the key of a Linear team.
pub fn matching_linear_team_key(
    prefix: &str,
    projects: &[Project],
    current_linear_keys: &[String],
    workspace_team_keys: &[String],
) -> Option<String> {
    let prefix = normalize_ticket_prefix(prefix);
    let mut keys = current_linear_keys.iter().chain(workspace_team_keys).chain(
        projects
            .iter()
            .flat_map(|project| &project.linear_team_keys),
    );
    (!prefix.is_empty() && keys.any(|key| normalize_ticket_prefix(key) == prefix)).then_some(prefix)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(id: &str, name: &str, prefix: &str, linear_team_keys: &[&str]) -> Project {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "name": name,
            "path": "/tmp",
            "ticket_prefix": prefix,
            "linear_team_keys": linear_team_keys
        }))
        .unwrap()
    }

    #[test]
    fn normalizing_trims_and_uppercases() {
        assert_eq!(normalize_ticket_prefix("  aoes "), "AOES");
        assert_eq!(normalize_ticket_prefix("r2d2"), "R2D2");
        assert_eq!(normalize_ticket_prefix(""), "");
    }

    #[test]
    fn a_prefix_is_two_to_six_uppercase_alphanumerics_starting_with_a_letter() {
        for good in ["AO", "AOES", "A1B2C3"] {
            assert!(is_ticket_prefix(good), "{good}");
        }
        for bad in ["A", "ABCDEFG", "1AB", "ao", "A-B", "ÀB"] {
            assert!(!is_ticket_prefix(bad), "{bad}");
        }
    }

    #[test]
    fn validation_checks_format_and_uniqueness_excluding_self() {
        let projects = [
            project("p1", "roger", "ROGER", &[]),
            project("p2", "aoe-stats", "AOES", &[]),
        ];
        for bad in ["", "A", "12AB", "ABCDEFG"] {
            assert_eq!(
                validate_ticket_prefix(bad, &projects, None).as_deref(),
                Some("Use 2–6 uppercase letters or digits, starting with a letter.")
            );
        }
        assert_eq!(
            validate_ticket_prefix("roger", &projects, None).as_deref(),
            Some("Already used by roger.")
        );
        assert_eq!(validate_ticket_prefix("roger", &projects, Some("p1")), None);
        assert_eq!(validate_ticket_prefix("NEW1", &projects, None), None);
    }

    #[test]
    fn suggestions_have_expected_defaults_and_avoid_collisions() {
        for (name, used, avoid, expected) in [
            ("roger", &[][..], &[][..], "ROGER"),
            ("aoe", &[], &[], "AOE"),
            ("aoe", &[], &["AOE"], "RAOE"),
            ("aoe-stats", &[], &[], "AOES"),
            ("aoe-stats", &["AOES"], &[], "AOS"),
            ("aoe-stats", &["AOES", "AOS"], &[], "STATS"),
            ("video-engine", &[], &[], "VIDE"),
            ("agents", &[], &[], "AGENT"),
            ("pixel-fruit-shop", &[], &[], "PFS"),
            ("pixelFruitShop", &[], &[], "PFS"),
            ("HTTPSServer", &[], &[], "HTTS"),
            ("", &[], &[], "PRJ"),
            ("", &["PRJ"], &[], "PRJ2"),
            ("aoe", &["AOE", "RAOE", "AO"], &["AOE2"], "AOE3"),
            (
                "roger",
                &["ROGER", "ROGE", "ROG", "RO", "RGR", "RROGER", "RROG"],
                &[],
                "ROGER2",
            ),
        ] {
            assert_eq!(
                suggest_ticket_prefix(name, used, avoid),
                expected,
                "{name} {used:?}"
            );
        }
    }

    #[test]
    fn detects_linear_keys_across_projects_current_keys_and_workspace_keys() {
        let projects = [
            project("a", "a", "", &["ENG"]),
            project("b", "b", "", &["OPS"]),
        ];
        let keys = |keys: &[&str]| keys.iter().map(|key| key.to_string()).collect::<Vec<_>>();
        let matching = |prefix: &str, current: &[&str], workspace: &[&str]| {
            matching_linear_team_key(prefix, &projects, &keys(current), &keys(workspace))
        };
        assert_eq!(matching("eng", &[], &[]).as_deref(), Some("ENG"));
        assert_eq!(matching("ops", &[], &[]).as_deref(), Some("OPS"));
        assert_eq!(matching("aoe", &["aoe"], &[]).as_deref(), Some("AOE"));
        assert_eq!(matching("lin", &[], &["LIN"]).as_deref(), Some("LIN"));
        assert_eq!(matching("roger", &["AOE"], &["ENG"]), None);
        assert_eq!(matching("  ", &["AOE"], &["ENG"]), None);
    }
}
