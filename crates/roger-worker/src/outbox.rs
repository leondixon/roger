use roger_backend_models::models::ToolCallRecord;
use crate::protocol::FinishedTurn;
use ring::digest::{digest, SHA256};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub struct TurnTranscript {
    pub content: String,
    pub thought: String,
    pub tool_calls: Vec<ToolCallRecord>,
}

impl TurnTranscript {
    pub fn record_tool_call(&mut self, call: &ToolCallRecord) {
        match self.tool_calls.iter_mut().find(|known| known.id == call.id) {
            Some(known) => *known = call.clone(),
            None => self.tool_calls.push(call.clone()),
        }
    }
}

#[derive(Clone)]
pub struct Outbox {
    dir: PathBuf,
}

impl Outbox {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.join("outbox"),
        }
    }

    fn file(&self, run_id: &str) -> PathBuf {
        let name: String = digest(&SHA256, run_id.as_bytes())
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        self.dir.join(format!("{name}.json"))
    }

    pub fn save(&self, turn: &FinishedTurn) -> Result<(), String> {
        fs::create_dir_all(&self.dir).map_err(|e| format!("create {}: {e}", self.dir.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&self.dir, fs::Permissions::from_mode(0o700))
                .map_err(|e| format!("restrict {}: {e}", self.dir.display()))?;
        }
        let json = serde_json::to_vec(turn).map_err(|e| format!("encode turn result: {e}"))?;
        roger_mcp::secrets::write_private(&self.file(&turn.run_id), &json)
    }

    pub fn load(&self) -> Vec<FinishedTurn> {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut files: Vec<(std::time::SystemTime, PathBuf)> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .filter_map(|path| Some((fs::metadata(&path).ok()?.modified().ok()?, path)))
            .collect();
        files.sort();
        files
            .into_iter()
            .filter_map(|(_, path)| {
                let read = fs::read(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|bytes| serde_json::from_slice(&bytes).map_err(|e| e.to_string()));
                read.map_err(|e| {
                    eprintln!("[worker] unreadable turn result {}: {e}", path.display())
                })
                .ok()
            })
            .collect()
    }

    pub fn remove(&self, run_id: &str) {
        if let Err(e) = fs::remove_file(self.file(run_id)) {
            if e.kind() != std::io::ErrorKind::NotFound {
                eprintln!("[worker] failed to drop turn result for run '{run_id}': {e}");
            }
        }
    }

    pub fn remove_task(&self, task_id: &str) {
        for turn in self.load() {
            if turn.task_id == task_id {
                self.remove(&turn.run_id);
            }
        }
    }
}
