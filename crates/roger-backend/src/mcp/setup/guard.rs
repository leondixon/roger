//! What Roger refuses to show, run or keep: unsafe addresses and anything that looks like a key.

use reqwest::Url;

const KEY_PREFIXES: &[&str] = &[
    "lin_api_",
    "lin_oauth_",
    "sk-",
    "sk_live_",
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "github_pat_",
    "xoxb-",
    "xoxp-",
    "xoxa-",
    "xoxs-",
    "ntn_",
    "glpat-",
    "AKIA",
    "eyJhbGci",
];

pub const KEY_IN_ADDRESS: &str =
    "That looks like it includes a key or password. Leave it out: Roger asks for keys separately and stores them safely.";

pub fn looks_like_key(text: &str) -> bool {
    text.to_ascii_lowercase().contains("bearer ")
        || text
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
            .any(|token| {
                KEY_PREFIXES
                    .iter()
                    .any(|p| token.starts_with(p) && token.len() >= p.len() + 6)
            })
}

/// Control characters and invisible direction marks would make the shown text differ from what runs.
pub fn is_hidden_char(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
}

pub fn is_sensitive_name(name: &str) -> bool {
    name.to_ascii_uppercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|part| {
            matches!(
                part,
                "PAT"
                    | "PASS"
                    | "PWD"
                    | "AUTH"
                    | "AUTHORIZATION"
                    | "COOKIE"
                    | "CREDENTIAL"
                    | "CREDENTIALS"
                    | "DSN"
            ) || ["KEY", "TOKEN", "SECRET", "PASSWORD"]
                .iter()
                .any(|suffix| part.ends_with(suffix))
        })
}

fn is_random_token(value: &str) -> bool {
    value.len() >= 32
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+' | '='))
        && (value.chars().all(|c| c.is_ascii_hexdigit())
            || (value.chars().any(|c| c.is_ascii_digit())
                && value.chars().any(|c| c.is_ascii_uppercase())
                && value.chars().any(|c| c.is_ascii_lowercase())))
}

fn names_a_secret(label: &str) -> bool {
    let label = label.trim_start_matches('-');
    let lower = label.to_ascii_lowercase();
    is_sensitive_name(label) && !lower.ends_with("file") && !lower.ends_with("path")
}

/// Which arguments carry a key, one flag per argument.
pub fn key_args(args: &[String]) -> Vec<bool> {
    let mut carries: Vec<bool> = args
        .iter()
        .map(|arg| {
            let assigned = arg
                .split_once('=')
                .or_else(|| arg.split_once(':').filter(|(_, v)| v.starts_with(' ')));
            looks_like_key(arg)
                || is_random_token(arg)
                || url_carries_key(arg)
                || arg.to_ascii_lowercase().starts_with("authorization:")
                || assigned.is_some_and(|(label, value)| {
                    let value = value.trim();
                    (names_a_secret(label) && value.len() >= 8) || is_random_token(value)
                })
        })
        .collect();
    for i in 1..args.len() {
        let flag = &args[i - 1];
        if flag.starts_with('-')
            && !flag.contains('=')
            && names_a_secret(flag)
            && args[i].len() >= 8
            && !args[i].starts_with('-')
        {
            carries[i] = true;
        }
    }
    carries
}

pub fn url_carries_key(text: &str) -> bool {
    let Ok(url) = Url::parse(text) else {
        return false;
    };
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    !url.username().is_empty()
        || url.password().is_some()
        || looks_like_key(text)
        || url
            .query_pairs()
            .any(|(name, value)| is_sensitive_name(&name) && !value.is_empty())
}

/// An address safe to show: a saved one may hold a key that was put there outside the card.
pub fn redact_url(text: &str) -> String {
    if !url_carries_key(text) {
        return text.to_string();
    }
    let Ok(url) = Url::parse(text) else {
        return "[hidden]".to_string();
    };
    let origin = url.origin().ascii_serialization();
    if looks_like_key(url.path()) {
        format!("{origin}/[hidden]")
    } else {
        format!("{origin}{}?[hidden]", url.path())
    }
}

/// `https` only, except on this machine, and nothing that reads differently from where it goes.
pub fn check_url(text: &str) -> Result<(), String> {
    const UNREADABLE: &str =
        "That address can't be used. Enter a full web address such as https://mcp.example.com/mcp.";
    if text.contains('{') || text.contains('}') {
        return Err(
            "That address has a blank to fill in. Enter the finished address instead.".into(),
        );
    }
    if !text.is_ascii()
        || text
            .chars()
            .any(|c| c.is_whitespace() || is_hidden_char(c) || c == '\\')
    {
        return Err(UNREADABLE.into());
    }
    let (scheme, rest) = text.split_once("://").ok_or(UNREADABLE)?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.contains('@') {
        return Err(KEY_IN_ADDRESS.into());
    }
    let raw_host = match authority.strip_prefix('[') {
        Some(v6) => format!("[{}]", v6.split(']').next().unwrap_or_default()),
        None => authority.split(':').next().unwrap_or_default().to_string(),
    };
    let url = Url::parse(text).map_err(|_| UNREADABLE)?;
    let host = url.host_str().ok_or(UNREADABLE)?;
    if !host.eq_ignore_ascii_case(&raw_host) {
        return Err(UNREADABLE.into());
    }
    let loopback = matches!(host, "localhost" | "127.0.0.1" | "[::1]");
    match scheme.to_ascii_lowercase().as_str() {
        "https" => {}
        "http" if loopback => {}
        "http" => {
            return Err("Roger only connects over https, so that nothing can be read on the way. Use the https address.".into())
        }
        _ => return Err(UNREADABLE.into()),
    }
    if url_carries_key(text) {
        return Err(KEY_IN_ADDRESS.into());
    }
    Ok(())
}
