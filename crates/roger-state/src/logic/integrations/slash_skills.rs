use roger_protocol::SkillInfo;

/// An unfinished `/skill` or `@issue` token that the cursor is in. Offsets are in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TriggerMatch<'a> {
    /// Text after the leading `/` or `@`.
    pub query: &'a str,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenEdit {
    pub text: String,
    /// Byte offset in `text`.
    pub cursor: usize,
}

pub(super) fn match_trigger(
    text: &str,
    cursor: usize,
    sigil: char,
    can_precede: impl Fn(char) -> bool,
) -> Option<TriggerMatch<'_>> {
    let mut end = cursor.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let before = &text[..end];
    let start = before.rfind(sigil)?;
    let query = &before[start + sigil.len_utf8()..];
    let is_token = !query.contains(char::is_whitespace)
        && before[..start].chars().next_back().is_none_or(can_precede);
    is_token.then_some(TriggerMatch { query, start, end })
}

pub(super) fn replace_trigger(
    text: &str,
    trigger: &TriggerMatch,
    token: &str,
    can_follow: impl Fn(char) -> bool,
) -> TokenEdit {
    let (before, after) = (&text[..trigger.start], &text[trigger.end..]);
    let space = if after.starts_with(can_follow) {
        ""
    } else {
        " "
    };
    TokenEdit {
        text: format!("{before}{token}{space}{after}"),
        cursor: before.len() + token.len() + space.len(),
    }
}

/// Paths such as `/Users/foo` and URLs do not trigger.
pub fn match_slash_trigger(text: &str, cursor: usize) -> Option<TriggerMatch<'_>> {
    match_trigger(text, cursor, '/', char::is_whitespace)
}

pub fn filter_slash_skills<'a>(skills: &'a [SkillInfo], query: &str) -> Vec<&'a SkillInfo> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return skills.iter().collect();
    }
    let mut ranked: Vec<(u8, String, &SkillInfo)> = skills
        .iter()
        .filter_map(|skill| {
            let name = skill.name.to_lowercase();
            let rank = if name == query {
                0
            } else if name.starts_with(&query) {
                1
            } else if name.contains(&query) {
                2
            } else if skill.description.to_lowercase().contains(&query) {
                3
            } else {
                return None;
            };
            Some((rank, name, skill))
        })
        .collect();
    ranked.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    ranked.into_iter().map(|(_, _, skill)| skill).collect()
}

pub fn apply_slash_skill(text: &str, trigger: &TriggerMatch, skill_name: &str) -> TokenEdit {
    replace_trigger(
        text,
        trigger,
        &format!("/{skill_name}"),
        char::is_whitespace,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skills() -> Vec<SkillInfo> {
        [
            ("browser", "Capture browser page screenshots"),
            (
                "code-review",
                "Review changes along Standards and Spec axes",
            ),
            (
                "spec",
                "Define how a change should be built before writing code",
            ),
            ("tdd", "Test-driven development workflow"),
        ]
        .into_iter()
        .map(|(name, description)| SkillInfo {
            name: name.to_string(),
            description: description.to_string(),
            ..SkillInfo::default()
        })
        .collect()
    }

    fn matched(query: &str, start: usize, end: usize) -> Option<TriggerMatch<'_>> {
        Some(TriggerMatch { query, start, end })
    }

    #[test]
    fn a_slash_triggers_at_the_start_or_after_whitespace() {
        assert_eq!(match_slash_trigger("/", 1), matched("", 0, 1));
        assert_eq!(match_slash_trigger("/sp", 3), matched("sp", 0, 3));
        assert_eq!(
            match_slash_trigger("please run /cod", 15),
            matched("cod", 11, 15)
        );
        assert_eq!(match_slash_trigger("line 1\n/td", 10), matched("td", 7, 10));
    }

    #[test]
    fn spaces_urls_and_paths_do_not_trigger() {
        assert_eq!(match_slash_trigger("/spec ", 6), None);
        assert_eq!(match_slash_trigger("https://example.com", 19), None);
        assert_eq!(match_slash_trigger("/Users/dev", 10), None);
        assert_eq!(match_slash_trigger("foo/bar", 7), None);
    }

    #[test]
    fn a_cursor_inside_a_character_is_safe() {
        assert_eq!(match_slash_trigger("/é", 2), matched("", 0, 1));
        assert_eq!(match_slash_trigger("/é", 99), matched("é", 0, 3));
    }

    #[test]
    fn name_matches_rank_before_descriptions() {
        let skills = skills();
        let names = |query: &str| -> Vec<&str> {
            filter_slash_skills(&skills, query)
                .iter()
                .map(|skill| skill.name.as_str())
                .collect()
        };
        assert_eq!(names(""), ["browser", "code-review", "spec", "tdd"]);
        assert_eq!(names("spec"), ["spec", "code-review"]);
        assert_eq!(names("review"), ["code-review"]);
        assert_eq!(names("screenshot"), ["browser"]);
    }

    #[test]
    fn choosing_a_skill_replaces_the_token() {
        let apply = |text: &str, cursor| {
            let trigger = match_slash_trigger(text, cursor).unwrap();
            apply_slash_skill(text, &trigger, "spec")
        };
        assert_eq!(
            apply("/sp", 3),
            TokenEdit {
                text: "/spec ".to_string(),
                cursor: 6
            }
        );
        assert_eq!(
            apply("run /sp now", 7),
            TokenEdit {
                text: "run /spec now".to_string(),
                cursor: 9
            }
        );
    }
}
