use crate::mcp::secrets::write_private;
use roger_protocol::TransferReport;
use serde_json::json;
use std::fs;
use std::path::Path;

pub const FILE: &str = "hub-transfer-checks.jsonl";
pub const KEPT: usize = 50;
/// why: replacing a very short value would garble ordinary words.
const SHORTEST_SECRET: usize = 8;

pub fn append<'a>(
    data_dir: &Path,
    report: &TransferReport,
    secrets: impl Iterator<Item = &'a String>,
) -> Result<(), String> {
    let mut line = serde_json::to_string(&json!({
        "at": chrono::Utc::now().to_rfc3339(),
        "target": report.target,
        "node_id": report.node_id,
        "checks": report.checks,
        "warnings": report.warnings,
    }))
    .map_err(|e| e.to_string())?;
    // why: details quote errors and thread titles, either of which could carry a key.
    for secret in secrets.map(|s| s.trim()) {
        if secret.len() >= SHORTEST_SECRET {
            let quoted = serde_json::to_string(secret).map_err(|e| e.to_string())?;
            line = line.replace(&quoted[1..quoted.len() - 1], "[redacted]");
        }
    }

    let path = data_dir.join(FILE);
    let earlier = match fs::read_to_string(&path) {
        Ok(earlier) => earlier,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("read {}: {e}", path.display())),
    };
    let mut lines: Vec<&str> = earlier.lines().collect();
    lines.push(&line);
    let kept = lines[lines.len().saturating_sub(KEPT)..].join("\n");
    write_private(&path, format!("{kept}\n").as_bytes())
}
