//! Issue-key parsing, and the tables of the retired work board, whose saved items are kept.

use rusqlite::Connection;
use std::collections::HashSet;

/// Extract Linear-style issue keys (`ENG-123`, `PRD-42`) from free text, branches, or titles.
pub fn extract_linear_keys(text: &str) -> Vec<String> {
    const IGNORED_PREFIXES: &[&str] = &[
        "UTF", "SHA", "MD", "HTTP", "HTTPS", "TLS", "SSL", "AES", "RSA", "ECDSA", "ISO", "RFC",
        "CVE", "CWE", "BASE", "INT", "UINT", "FLOAT", "ARM", "X86", "AMD", "WIN", "MAC", "IOS",
        "API", "SQL", "TCP", "UDP", "DNS", "SSH", "JWT", "OAuth", "AC",
    ];
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut keys = Vec::new();
    let mut seen = HashSet::new();
    let mut i = 0;

    while i < len {
        if bytes[i].is_ascii_alphabetic() {
            // Require word boundary before prefix (not preceded by ASCII alphanumeric)
            let boundary_before = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            if boundary_before {
                let start = i;
                while i < len && bytes[i].is_ascii_alphanumeric() {
                    i += 1;
                }
                let prefix_end = i;
                let prefix_len = prefix_end - start;
                if (2..=8).contains(&prefix_len)
                    && bytes[start].is_ascii_alphabetic()
                    && i < len
                    && bytes[i] == b'-'
                {
                    let dash_idx = i;
                    let num_start = dash_idx + 1;
                    let mut num_end = num_start;
                    while num_end < len && bytes[num_end].is_ascii_digit() {
                        num_end += 1;
                    }
                    let num_len = num_end - num_start;
                    let boundary_after =
                        num_end == len || !bytes[num_end].is_ascii_alphanumeric();
                    if (1..=6).contains(&num_len) && boundary_after {
                        let prefix_raw = &text[start..prefix_end];
                        let digits = &text[num_start..num_end];
                        // Require either uppercase prefix in text OR branch-like lowercase prefix
                        // followed by >= 2 digits (or uppercase prefix with >= 1 digit).
                        let is_upper = prefix_raw
                            .bytes()
                            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
                        let is_lower_branch = prefix_raw
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                            && prefix_len >= 2
                            && prefix_len <= 5
                            && num_len >= 2;
                        let prefix_upper = prefix_raw.to_ascii_uppercase();
                        let ignored = IGNORED_PREFIXES
                            .iter()
                            .any(|p| p.eq_ignore_ascii_case(&prefix_upper));
                        let nonzero_digits = digits.bytes().any(|b| b != b'0');
                        if (is_upper || is_lower_branch) && !ignored && nonzero_digits {
                            let key = format!("{prefix_upper}-{digits}");
                            if seen.insert(key.clone()) {
                                keys.push(key);
                            }
                        }
                        i = num_end;
                        continue;
                    }
                }
                continue;
            }
        }
        i += 1;
    }

    keys
}

pub fn init_work_tables(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS work_items (
            id TEXT PRIMARY KEY,
            title TEXT NOT NULL,
            summary TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL DEFAULT 'in_flight',
            project_id TEXT,
            branch TEXT,
            chat_id TEXT,
            swarm_id TEXT,
            linear_keys_json TEXT NOT NULL DEFAULT '[]',
            areas_json TEXT NOT NULL DEFAULT '[]',
            owner TEXT NOT NULL DEFAULT 'user',
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS work_notes (
            id TEXT PRIMARY KEY,
            work_item_id TEXT NOT NULL,
            author TEXT NOT NULL DEFAULT 'user',
            text TEXT NOT NULL,
            created_at TEXT NOT NULL,
            FOREIGN KEY (work_item_id) REFERENCES work_items(id) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS work_tasks (
            id TEXT PRIMARY KEY,
            work_item_id TEXT NOT NULL REFERENCES work_items(id) ON DELETE CASCADE,
            seq INTEGER NOT NULL DEFAULT 1,
            title TEXT NOT NULL,
            instructions TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL DEFAULT 'queued',
            requires_decision INTEGER NOT NULL DEFAULT 0,
            depends_on_task_id TEXT,
            summary TEXT NOT NULL DEFAULT '',
            decision_prompt TEXT,
            decision_answer TEXT,
            artifacts_json TEXT NOT NULL DEFAULT '[]',
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE UNIQUE INDEX IF NOT EXISTS idx_work_items_chat_id
            ON work_items(chat_id) WHERE chat_id IS NOT NULL;
        CREATE UNIQUE INDEX IF NOT EXISTS idx_work_items_swarm_id
            ON work_items(swarm_id) WHERE swarm_id IS NOT NULL;
        CREATE INDEX IF NOT EXISTS idx_work_items_status_updated
            ON work_items(status, updated_at DESC);
        CREATE INDEX IF NOT EXISTS idx_work_notes_item_created
            ON work_notes(work_item_id, created_at DESC);
        CREATE INDEX IF NOT EXISTS idx_work_tasks_item_seq
            ON work_tasks(work_item_id, seq);
        CREATE INDEX IF NOT EXISTS idx_work_tasks_status_updated
            ON work_tasks(status, updated_at);
        ",
    )
    .map_err(|e| format!("init work tables: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_linear_keys_and_ignores_noise() {
        let keys = extract_linear_keys(
            "Fix ENG-123 and prd-456 with UTF-8 and SHA-256 on branch feat/eng-789-login",
        );
        assert_eq!(keys, vec!["ENG-123", "PRD-456", "ENG-789"]);
    }
}
