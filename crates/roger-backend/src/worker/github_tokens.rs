use crate::db::Database;
use crate::mcp::secrets::SecretStore;
use crate::worker::protocol::is_tailscale_ip;
use chrono::{DateTime, NaiveDateTime, Utc};
use roger_protocol::{WorkerGithubTokenStatus, WorkerGithubTokenView};
use std::collections::BTreeMap;
use std::net::IpAddr;
use std::path::Path;

pub const GITHUB_SECRET_PREFIX: &str = "github/";
pub const WORKER_GITHUB_TOKENS_META_KEY: &str = "worker_github_tokens_meta";

pub fn normalize_owner(owner: &str) -> String {
    owner.trim().to_ascii_lowercase()
}

pub fn secret_key_for_owner(owner: &str) -> String {
    format!("{GITHUB_SECRET_PREFIX}{}", normalize_owner(owner))
}

pub fn collect_worker_git_credentials(data_dir: &Path) -> BTreeMap<String, String> {
    let store = SecretStore::open(data_dir);
    let Ok(raw) = store.export_prefix(GITHUB_SECRET_PREFIX) else {
        return BTreeMap::new();
    };
    let mut out = BTreeMap::new();
    for (key, token) in raw {
        let Some(owner) = key.strip_prefix(GITHUB_SECRET_PREFIX) else {
            continue;
        };
        let owner = normalize_owner(owner);
        if !owner.is_empty() && !token.trim().is_empty() {
            out.insert(owner, token);
        }
    }
    out
}

pub fn replace_worker_git_credentials(
    secrets: &SecretStore,
    credentials: &BTreeMap<String, String>,
) -> Result<usize, String> {
    let mut prefixed = BTreeMap::new();
    for (raw_owner, token) in credentials {
        let trimmed_key = raw_owner.trim();
        let stripped = trimmed_key
            .strip_prefix(GITHUB_SECRET_PREFIX)
            .unwrap_or(trimmed_key);
        let owner = normalize_owner(stripped);
        let token = token.trim();
        if owner.is_empty() || token.is_empty() {
            continue;
        }
        prefixed.insert(format!("{GITHUB_SECRET_PREFIX}{owner}"), token.to_string());
    }
    secrets.replace_prefix(GITHUB_SECRET_PREFIX, &prefixed)
}

pub fn is_safe_worker_credential_url(worker_url: &str) -> bool {
    let trimmed = worker_url.trim();
    let Ok(parsed) = reqwest::Url::parse(trimmed) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    match parsed.scheme() {
        "https" => true,
        "http" => {
            let bare = host.trim_start_matches('[').trim_end_matches(']');
            if let Ok(ip) = bare.parse::<IpAddr>() {
                return is_tailscale_ip(ip);
            }
            let lower = bare.trim_end_matches('.').to_ascii_lowercase();
            lower
                .strip_suffix(".ts.net")
                .is_some_and(|prefix| !prefix.is_empty() && !prefix.ends_with('.'))
        }
        _ => false,
    }
}

pub fn parse_github_expiry(raw: &str) -> Option<DateTime<Utc>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt.with_timezone(&Utc));
    }
    if let Ok(ndt) = NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S UTC") {
        return Some(ndt.and_utc());
    }
    if let Ok(dt) = DateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S %z") {
        return Some(dt.with_timezone(&Utc));
    }
    if let Ok(ndt) = NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S") {
        return Some(ndt.and_utc());
    }
    None
}

pub fn is_expiry_in_past(expires_at: Option<&str>) -> bool {
    expires_at
        .and_then(parse_github_expiry)
        .is_some_and(|dt| dt <= Utc::now())
}

fn load_raw_token_views(db: &Database) -> Result<Vec<WorkerGithubTokenView>, String> {
    let raw = db.with_conn(|conn| Database::setting_value(conn, WORKER_GITHUB_TOKENS_META_KEY))?;
    let Some(json) = raw else {
        return Ok(Vec::new());
    };
    if json.trim().is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_str::<Vec<WorkerGithubTokenView>>(&json)
        .map_err(|e| format!("Failed to parse worker GitHub token metadata: {e}"))
}

fn save_raw_token_views(db: &Database, views: &[WorkerGithubTokenView]) -> Result<(), String> {
    let json = serde_json::to_string(views).map_err(|e| e.to_string())?;
    db.with_conn(|conn| Database::save_setting_value(conn, WORKER_GITHUB_TOKENS_META_KEY, &json))
}

pub fn list_token_views(db: &Database) -> Result<Vec<WorkerGithubTokenView>, String> {
    let mut views = load_raw_token_views(db)?;
    for view in &mut views {
        if view.status == WorkerGithubTokenStatus::Valid
            && is_expiry_in_past(view.expires_at.as_deref())
        {
            view.status = WorkerGithubTokenStatus::Expired;
        }
    }
    views.sort_by_key(|v| normalize_owner(&v.owner));
    Ok(views)
}

pub fn save_token(
    db: &Database,
    secrets: &SecretStore,
    view: WorkerGithubTokenView,
    token: &str,
) -> Result<Vec<WorkerGithubTokenView>, String> {
    let owner_key = normalize_owner(&view.owner);
    if owner_key.is_empty() {
        return Err("GitHub owner is required".to_string());
    }
    if token.trim().is_empty() {
        return Err("GitHub token is required".to_string());
    }
    secrets.set(&secret_key_for_owner(&owner_key), token.trim())?;

    let mut views = load_raw_token_views(db)?;
    views.retain(|existing| normalize_owner(&existing.owner) != owner_key);
    views.push(view);
    views.sort_by_key(|v| normalize_owner(&v.owner));
    save_raw_token_views(db, &views)?;
    list_token_views(db)
}

pub fn remove_token(
    db: &Database,
    secrets: &SecretStore,
    owner: &str,
) -> Result<Vec<WorkerGithubTokenView>, String> {
    let owner_key = normalize_owner(owner);
    if owner_key.is_empty() {
        return Err("GitHub owner is required".to_string());
    }
    secrets.remove(&secret_key_for_owner(&owner_key))?;

    let mut views = load_raw_token_views(db)?;
    views.retain(|existing| normalize_owner(&existing.owner) != owner_key);
    views.sort_by_key(|v| normalize_owner(&v.owner));
    save_raw_token_views(db, &views)?;
    list_token_views(db)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn safe_worker_credential_url_allows_https_and_tailscale_only() {
        assert!(is_safe_worker_credential_url("https://worker.example.com:47822"));
        assert!(is_safe_worker_credential_url("https://192.168.1.50:47822"));
        assert!(is_safe_worker_credential_url("http://100.64.0.1:47822"));
        assert!(is_safe_worker_credential_url("http://100.127.255.254:47822"));
        assert!(is_safe_worker_credential_url("http://[fd7a:115c:a1e0::42]:47822"));
        assert!(is_safe_worker_credential_url("http://mac-mini.tailnet.ts.net:47822"));
        assert!(is_safe_worker_credential_url("http://worker.ts.net.:47822"));

        assert!(!is_safe_worker_credential_url("http://192.168.1.50:47822"));
        assert!(!is_safe_worker_credential_url("http://127.0.0.1:47822"));
        assert!(!is_safe_worker_credential_url("http://localhost:47822"));
        assert!(!is_safe_worker_credential_url("http://100.63.255.255:47822"));
        assert!(!is_safe_worker_credential_url("http://100.128.0.1:47822"));
        assert!(!is_safe_worker_credential_url("http://worker.example.com:47822"));
        assert!(!is_safe_worker_credential_url("http://.ts.net:47822"));
        assert!(!is_safe_worker_credential_url("http://ts.net:47822"));
        assert!(!is_safe_worker_credential_url("ftp://worker.ts.net:47822"));
        assert!(!is_safe_worker_credential_url("not-a-url"));
    }

    #[test]
    fn save_collect_replace_and_remove_tokens_without_storing_raw_token_in_db() {
        let dir = std::env::temp_dir().join(format!("roger-gh-tok-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        let secrets = SecretStore::open(&dir);

        let raw_token = "ghp_super_secret_token_value_12345";
        let view = WorkerGithubTokenView {
            owner: "AcmeOrg".to_string(),
            expires_at: Some("2099-01-01T00:00:00Z".to_string()),
            updated_at: "2026-12-28T00:00:00Z".to_string(),
            inaccessible_repos: vec!["AcmeOrg/private-repo".to_string()],
            status: WorkerGithubTokenStatus::Valid,
        };

        let saved = save_token(&db, &secrets, view, raw_token).unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].owner, "AcmeOrg");

        let creds = collect_worker_git_credentials(&dir);
        assert_eq!(creds.len(), 1);
        assert_eq!(creds.get("acmeorg").map(String::as_str), Some(raw_token));

        let db_raw = db
            .with_conn(|conn| Database::setting_value(conn, WORKER_GITHUB_TOKENS_META_KEY))
            .unwrap()
            .unwrap();
        assert!(!db_raw.contains(raw_token));

        let updated_token = "ghp_rotated_token_value_67890";
        let updated_view = WorkerGithubTokenView {
            owner: "acmeorg".to_string(),
            expires_at: None,
            updated_at: "2026-12-28T01:00:00Z".to_string(),
            inaccessible_repos: vec![],
            status: WorkerGithubTokenStatus::Valid,
        };
        let after_replace = save_token(&db, &secrets, updated_view, updated_token).unwrap();
        assert_eq!(after_replace.len(), 1);
        let creds_after = collect_worker_git_credentials(&dir);
        assert_eq!(
            creds_after.get("acmeorg").map(String::as_str),
            Some(updated_token)
        );

        let after_remove = remove_token(&db, &secrets, "ACMEORG").unwrap();
        assert!(after_remove.is_empty());
        assert!(collect_worker_git_credentials(&dir).is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}
