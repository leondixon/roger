use std::collections::HashSet;

pub const RESERVED_FALLBACK_PREFIX: &str = "R";

pub fn normalize_ticket_prefix(raw: &str) -> String {
    raw.trim().to_ascii_uppercase()
}

pub fn is_valid_ticket_prefix(prefix: &str) -> bool {
    let bytes = prefix.as_bytes();
    (2..=6).contains(&bytes.len())
        && bytes[0].is_ascii_uppercase()
        && bytes
            .iter()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

pub fn validate_ticket_prefix(raw: &str) -> Result<String, String> {
    let normalized = normalize_ticket_prefix(raw);
    if normalized.is_empty() {
        return Err("Ticket prefix cannot be empty".to_string());
    }
    if normalized == RESERVED_FALLBACK_PREFIX {
        return Err(
            "Ticket prefix 'R' is reserved for unscoped threads; use 2 to 6 uppercase letters or digits starting with a letter"
                .to_string(),
        );
    }
    if !is_valid_ticket_prefix(&normalized) {
        return Err(format!(
            "Invalid ticket prefix '{normalized}': use 2 to 6 uppercase letters or digits, starting with a letter"
        ));
    }
    Ok(normalized)
}

fn tokenize_name(name: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = name.chars().collect();
    let mut current = String::new();

    for (i, &ch) in chars.iter().enumerate() {
        if !ch.is_alphanumeric() {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            continue;
        }
        let prev = if i > 0 { Some(chars[i - 1]) } else { None };
        let next = chars.get(i + 1).copied();
        let camel_split = match prev {
            Some(p) if p.is_ascii_lowercase() && ch.is_ascii_uppercase() => true,
            Some(p)
                if p.is_ascii_uppercase()
                    && ch.is_ascii_uppercase()
                    && matches!(next, Some(n) if n.is_ascii_lowercase()) =>
            {
                true
            }
            _ => false,
        };
        if camel_split && !current.is_empty() {
            tokens.push(std::mem::take(&mut current));
        }
        if ch.is_ascii_alphanumeric() {
            current.push(ch.to_ascii_uppercase());
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn consonant_skeleton(word: &str) -> String {
    let mut out = String::new();
    let mut chars = word.chars();
    if let Some(first) = chars.next() {
        out.push(first);
    }
    for ch in chars {
        if ch.is_ascii_uppercase() && !matches!(ch, 'A' | 'E' | 'I' | 'O' | 'U') {
            out.push(ch);
        }
    }
    out
}

fn push_candidate(candidates: &mut Vec<String>, seen: &mut HashSet<String>, value: String) {
    if is_valid_ticket_prefix(&value) && seen.insert(value.clone()) {
        candidates.push(value);
    }
}

pub fn generate_ticket_prefix(
    name: &str,
    used_prefixes: &HashSet<String>,
    avoid_linear_keys: &HashSet<String>,
) -> String {
    let used: HashSet<String> = used_prefixes
        .iter()
        .map(|s| normalize_ticket_prefix(s))
        .collect();
    let avoid: HashSet<String> = avoid_linear_keys
        .iter()
        .map(|s| normalize_ticket_prefix(s))
        .collect();

    let words = tokenize_name(name);
    let mut candidates = Vec::new();
    let mut seen = HashSet::new();

    match words.as_slice() {
        [] => {}
        [w] => {
            if (2..=5).contains(&w.len()) {
                push_candidate(&mut candidates, &mut seen, w.clone());
            }
            let head5 = &w[..w.len().min(5)];
            if avoid.contains(w.as_str()) || avoid.contains(head5) {
                push_candidate(&mut candidates, &mut seen, format!("R{head5}"));
            }
            for len in [5, 4, 3, 2] {
                if w.len() >= len {
                    push_candidate(&mut candidates, &mut seen, w[..len].to_string());
                }
            }
            let skeleton = consonant_skeleton(w);
            for len in [4, 3] {
                if skeleton.len() >= len {
                    push_candidate(&mut candidates, &mut seen, skeleton[..len].to_string());
                }
            }
            push_candidate(&mut candidates, &mut seen, format!("R{head5}"));
            let head3 = &w[..w.len().min(3)];
            push_candidate(&mut candidates, &mut seen, format!("R{head3}"));
        }
        words => {
            let w0 = &words[0];
            let w1 = &words[1];
            let w1_initial = &w1[..1];
            if w0.len() <= 3 {
                push_candidate(&mut candidates, &mut seen, format!("{w0}{w1_initial}"));
            }
            let initials: String = words
                .iter()
                .filter_map(|w| w.chars().next())
                .take(6)
                .collect();
            if words.len() >= 3 {
                push_candidate(&mut candidates, &mut seen, initials.clone());
            }
            push_candidate(
                &mut candidates,
                &mut seen,
                format!("{}{}", &w0[..w0.len().min(3)], w1_initial),
            );
            push_candidate(
                &mut candidates,
                &mut seen,
                format!("{}{}", &w0[..w0.len().min(2)], w1_initial),
            );
            push_candidate(
                &mut candidates,
                &mut seen,
                w1[..w1.len().min(5)].to_string(),
            );
            push_candidate(
                &mut candidates,
                &mut seen,
                w0[..w0.len().min(5)].to_string(),
            );
            if words.len() == 2 {
                push_candidate(&mut candidates, &mut seen, initials);
            }
            if let Some(first) = candidates.first().cloned() {
                let clipped = &first[..first.len().min(5)];
                push_candidate(&mut candidates, &mut seen, format!("R{clipped}"));
            }
        }
    }

    for candidate in &candidates {
        if !used.contains(candidate) && !avoid.contains(candidate) {
            return candidate.clone();
        }
    }

    let base = candidates
        .first()
        .map(|s| s[..s.len().min(5)].to_string())
        .unwrap_or_else(|| "PRJ".to_string());

    if candidates.is_empty() && !used.contains(&base) && !avoid.contains(&base) {
        return base;
    }

    for n in 2u32.. {
        let suffix = n.to_string();
        let max_stem = 6usize.saturating_sub(suffix.len()).max(1);
        let stem_len = base.len().min(5).min(max_stem);
        let candidate = format!("{}{}", &base[..stem_len], suffix);
        if is_valid_ticket_prefix(&candidate)
            && !used.contains(&candidate)
            && !avoid.contains(&candidate)
        {
            return candidate;
        }
    }

    "PRJ".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(items: &[&str]) -> HashSet<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn generates_expected_prefixes_for_common_names() {
        let empty = HashSet::new();
        assert_eq!(generate_ticket_prefix("roger", &empty, &empty), "ROGER");
        assert_eq!(generate_ticket_prefix("aoe", &empty, &empty), "AOE");
        assert_eq!(generate_ticket_prefix("aoe-stats", &empty, &empty), "AOES");
        assert_eq!(
            generate_ticket_prefix("video-engine", &empty, &empty),
            "VIDE"
        );
        assert_eq!(generate_ticket_prefix("agents", &empty, &empty), "AGENT");
        assert_eq!(
            generate_ticket_prefix("pixel-fruit-shop", &empty, &empty),
            "PFS"
        );
        assert_eq!(
            generate_ticket_prefix("PixelFruitShop", &empty, &empty),
            "PFS"
        );
        assert_eq!(
            generate_ticket_prefix("AOEStats", &empty, &empty),
            "AOES"
        );
    }

    #[test]
    fn avoids_linear_keys_and_used_prefixes() {
        let empty = HashSet::new();
        assert_eq!(
            generate_ticket_prefix("aoe", &empty, &set(&["AOE"])),
            "RAOE"
        );
        assert_eq!(
            generate_ticket_prefix("aoe-stats", &set(&["AOES"]), &empty),
            "AOS"
        );
        assert_eq!(
            generate_ticket_prefix("aoe-stats", &set(&["AOES", "AOS"]), &empty),
            "STATS"
        );
        assert_eq!(
            generate_ticket_prefix("agents", &empty, &set(&["AGENT"])),
            "RAGENT"
        );
    }

    #[test]
    fn falls_back_to_numeric_suffix_when_candidates_collide() {
        let taken = set(&[
            "AOE", "AO", "RAOE", "RAO",
        ]);
        assert_eq!(generate_ticket_prefix("aoe", &taken, &empty_set()), "AOE2");
        let taken_with_2 = set(&["AOE", "AO", "RAOE", "RAO", "AOE2"]);
        assert_eq!(
            generate_ticket_prefix("aoe", &taken_with_2, &empty_set()),
            "AOE3"
        );
        assert_eq!(
            generate_ticket_prefix("123", &empty_set(), &empty_set()),
            "R123"
        );
        assert_eq!(
            generate_ticket_prefix("---", &empty_set(), &empty_set()),
            "PRJ"
        );
    }

    fn empty_set() -> HashSet<String> {
        HashSet::new()
    }

    #[test]
    fn validates_prefix_format_and_reserved_r() {
        assert_eq!(validate_ticket_prefix(" roger ").unwrap(), "ROGER");
        assert_eq!(validate_ticket_prefix("a1").unwrap(), "A1");
        assert_eq!(validate_ticket_prefix("abc123").unwrap(), "ABC123");
        assert!(validate_ticket_prefix("").is_err());
        assert!(validate_ticket_prefix("R").is_err());
        assert!(validate_ticket_prefix("A").is_err());
        assert!(validate_ticket_prefix("ABCDEFG").is_err());
        assert!(validate_ticket_prefix("1AB").is_err());
        assert!(validate_ticket_prefix("AB-1").is_err());
    }
}
