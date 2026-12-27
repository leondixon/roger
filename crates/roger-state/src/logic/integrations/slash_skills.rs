use roger_protocol::SkillInfo;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TriggerMatch<'a> {
    pub query: &'a str,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenEdit {
    pub text: String,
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
