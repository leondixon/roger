use super::link::{Link, LinkError};
use crate::app::AppState;
use roger_sync::Change;
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::PathBuf;
use uuid::Uuid;

const PREFIX: &str = "/api/attachments/";
pub const MAX_FILE_BYTES: usize = 256 * 1024 * 1024;

pub fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('.')
        && !name.contains("..")
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

pub fn path_of(state: &AppState, name: &str) -> Option<PathBuf> {
    is_plain_name(name).then(|| state.db.attachments_dir.join(name))
}

pub fn named_in(text: &str, names: &mut BTreeSet<String>) {
    for rest in text.split(PREFIX).skip(1) {
        let end = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')))
            .unwrap_or(rest.len());
        if is_plain_name(&rest[..end]) {
            names.insert(rest[..end].to_string());
        }
    }
}

pub fn named_in_changes(changes: &[Change]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for row in changes.iter().filter_map(|change| change.row.as_ref()) {
        for text in row.values().filter_map(Value::as_str) {
            named_in(text, &mut names);
        }
    }
    names
}

/// why: the hub needs a message's files before the message, or an agent there would miss them.
pub async fn send(state: &AppState, link: &Link, names: BTreeSet<String>) -> Result<(), LinkError> {
    for name in names {
        if state.sync.file_is_shared(&name) {
            continue;
        }
        let Some(path) = path_of(state, &name) else {
            continue;
        };
        let Ok(bytes) = tokio::fs::read(&path).await else {
            continue;
        };
        if bytes.len() > MAX_FILE_BYTES {
            eprintln!("[sync] an attachment is too large to send to the hub");
            continue;
        }
        if !link.has_file(&name).await? {
            link.send_file(&name, bytes).await?;
        }
        state.sync.mark_file_shared(name);
    }
    Ok(())
}

pub async fn fetch(
    state: &AppState,
    link: &Link,
    names: BTreeSet<String>,
) -> Result<(), LinkError> {
    for name in names {
        let Some(path) = path_of(state, &name) else {
            continue;
        };
        if path.exists() {
            continue;
        }
        if let Some(bytes) = link.fetch_file(&name).await? {
            save(state, &name, &bytes)
                .await
                .map_err(LinkError::Refused)?;
            state.sync.mark_file_shared(name);
        }
    }
    Ok(())
}

/// why: written aside and then renamed, so a half-received file is never served or run.
pub async fn save(state: &AppState, name: &str, bytes: &[u8]) -> Result<(), String> {
    let path = path_of(state, name).ok_or("That file name is not allowed.")?;
    if path.exists() {
        return Ok(());
    }
    let part = path.with_file_name(format!(".part-{}", Uuid::new_v4()));
    let failed = |e: std::io::Error| format!("save the file: {e}");
    tokio::fs::write(&part, bytes).await.map_err(failed)?;
    if let Err(e) = tokio::fs::rename(&part, &path).await {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(failed(e));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_names_are_taken_from_text() {
        let mut names = BTreeSet::new();
        named_in(
            r#"[{"url":"/api/attachments/a-1.png"},{"url":"/api/attachments/../../etc/passwd"}] see /api/attachments/.env /api/attachments/b_2.pdf)"#,
            &mut names,
        );
        assert_eq!(
            names.into_iter().collect::<Vec<_>>(),
            ["a-1.png", "b_2.pdf"]
        );
        assert!(!is_plain_name("a/b"));
        assert!(!is_plain_name(""));
    }
}
