use super::{is_unique_constraint_error, Database};
use roger_backend_models::worker_types::{
    PatchWorkerReq, WorkerCapabilities, WorkerNodeRecord, WorkerNodeStatus, WorkerTelemetry,
};
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};

pub(super) fn init_schema(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS worker_nodes (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            tailscale_url TEXT NOT NULL UNIQUE,
            token_secret_key TEXT NOT NULL,
            enabled INTEGER NOT NULL DEFAULT 1,
            auto_sync_configs INTEGER NOT NULL DEFAULT 1,
            routing_priority INTEGER NOT NULL DEFAULT 100,
            max_slots_override INTEGER,
            status TEXT NOT NULL DEFAULT 'offline',
            capabilities_json TEXT NOT NULL DEFAULT '{}',
            telemetry_json TEXT NOT NULL DEFAULT '{}',
            synced_config_hash TEXT,
            synced_config_at TEXT,
            last_seen_at TEXT,
            last_error TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            worker_build_id TEXT,
            worker_commit TEXT,
            protocol_version INTEGER,
            can_self_update INTEGER,
            no_project_work INTEGER NOT NULL DEFAULT 0,
            worker_id TEXT,
            moved_to_hub TEXT
        );",
    )
    .map_err(|e| format!("init worker_nodes: {e}"))?;
    Database::ensure_columns(
        conn,
        "worker_nodes",
        &[
            ("auto_sync_configs", "INTEGER NOT NULL DEFAULT 1"),
            ("synced_config_hash", "TEXT"),
            ("synced_config_at", "TEXT"),
            ("worker_build_id", "TEXT"),
            ("worker_commit", "TEXT"),
            ("protocol_version", "INTEGER"),
            ("can_self_update", "INTEGER"),
            ("no_project_work", "INTEGER NOT NULL DEFAULT 0"),
            ("worker_id", "TEXT"),
            ("moved_to_hub", "TEXT"),
        ],
    )
}

impl Database {
    fn map_worker_node_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<WorkerNodeRecord> {
        let status_raw: String = r.get(8)?;
        let cap_raw: String = r.get::<_, Option<String>>(9)?.unwrap_or_default();
        let tel_raw: String = r.get::<_, Option<String>>(10)?.unwrap_or_default();
        let mut capabilities: WorkerCapabilities =
            serde_json::from_str(&cap_raw).unwrap_or_default();
        let col_build_id: Option<String> = r.get(17)?;
        let col_commit: Option<String> = r.get(18)?;
        let col_protocol: Option<i64> = r.get(19)?;
        let col_can_self_update: Option<i64> = r.get(20)?;
        if col_build_id.is_some() {
            capabilities.build_id = col_build_id;
        }
        if col_commit.is_some() {
            capabilities.commit = col_commit;
        }
        if let Some(proto) = col_protocol.and_then(|v| u32::try_from(v).ok()) {
            capabilities.protocol_version = Some(proto);
        }
        if let Some(flag) = col_can_self_update {
            capabilities.can_self_update = Some(flag != 0);
        }
        Ok(WorkerNodeRecord {
            id: r.get(0)?,
            worker_id: r.get(22)?,
            moved_to_hub: r.get(23)?,
            name: r.get(1)?,
            tailscale_url: r.get(2)?,
            token_secret_key: r.get(3)?,
            enabled: r.get::<_, i64>(4).unwrap_or(1) != 0,
            no_project_work: r.get::<_, i64>(21).unwrap_or(0) != 0,
            auto_sync_configs: r.get::<_, i64>(5).unwrap_or(1) != 0,
            routing_priority: r.get::<_, i64>(6).unwrap_or(100) as i32,
            max_slots_override: r.get::<_, Option<i64>>(7)?.and_then(|v| u32::try_from(v).ok()),
            status: WorkerNodeStatus::parse(&status_raw),
            capabilities,
            telemetry: serde_json::from_str(&tel_raw).unwrap_or_default(),
            synced_config_hash: r.get(11)?,
            synced_config_at: r.get(12)?,
            last_seen_at: r.get(13)?,
            last_error: r.get(14)?,
            created_at: r.get(15)?,
            updated_at: r.get(16)?,
        })
    }

    const WORKER_NODE_COLS: &'static str = "id, name, tailscale_url, token_secret_key, enabled, auto_sync_configs, routing_priority, max_slots_override, status, capabilities_json, telemetry_json, synced_config_hash, synced_config_at, last_seen_at, last_error, created_at, updated_at, worker_build_id, worker_commit, protocol_version, can_self_update, no_project_work, worker_id, moved_to_hub";

    pub fn list_worker_nodes(&self) -> Result<Vec<WorkerNodeRecord>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {} FROM worker_nodes ORDER BY routing_priority ASC, name COLLATE NOCASE ASC",
                Self::WORKER_NODE_COLS
            ))
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], Self::map_worker_node_row)
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    pub fn get_worker_node(&self, id: &str) -> Result<Option<WorkerNodeRecord>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            &format!(
                "SELECT {} FROM worker_nodes WHERE id = ?1",
                Self::WORKER_NODE_COLS
            ),
            params![id],
            Self::map_worker_node_row,
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn insert_worker_node(&self, rec: &WorkerNodeRecord) -> Result<(), String> {
        let cap_json = serde_json::to_string(&rec.capabilities).map_err(|e| e.to_string())?;
        let tel_json = serde_json::to_string(&rec.telemetry).map_err(|e| e.to_string())?;
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO worker_nodes (id, name, tailscale_url, token_secret_key, enabled, auto_sync_configs, routing_priority, max_slots_override, status, capabilities_json, telemetry_json, synced_config_hash, synced_config_at, last_seen_at, last_error, created_at, updated_at, worker_build_id, worker_commit, protocol_version, can_self_update, no_project_work, worker_id, moved_to_hub)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24)",
            params![
                rec.id,
                rec.name,
                rec.tailscale_url,
                rec.token_secret_key,
                if rec.enabled { 1i64 } else { 0i64 },
                if rec.auto_sync_configs { 1i64 } else { 0i64 },
                rec.routing_priority as i64,
                rec.max_slots_override.map(|v| v as i64),
                rec.status.as_str(),
                cap_json,
                tel_json,
                rec.synced_config_hash,
                rec.synced_config_at,
                rec.last_seen_at,
                rec.last_error,
                rec.created_at,
                rec.updated_at,
                rec.capabilities.build_id,
                rec.capabilities.commit,
                rec.capabilities.protocol_version.map(|v| v as i64),
                rec.capabilities.can_self_update.map(|v| if v { 1i64 } else { 0i64 }),
                if rec.no_project_work { 1i64 } else { 0i64 },
                rec.worker_id,
                rec.moved_to_hub,
            ],
        )
        .map_err(|e| {
            if is_unique_constraint_error(&e) {
                format!("A worker node is already paired at {}", rec.tailscale_url)
            } else {
                e.to_string()
            }
        })?;
        Ok(())
    }

    pub fn update_worker_node(
        &self,
        id: &str,
        req: &PatchWorkerReq,
    ) -> Result<Option<WorkerNodeRecord>, String> {
        let Some(mut rec) = self.get_worker_node(id)? else {
            return Ok(None);
        };
        if let Some(name) = req.name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            rec.name = name.to_string();
        }
        if let Some(enabled) = req.enabled {
            rec.enabled = enabled;
        }
        if let Some(no_project_work) = req.no_project_work {
            rec.no_project_work = no_project_work;
        }
        if let Some(auto_sync) = req.auto_sync_configs {
            rec.auto_sync_configs = auto_sync;
        }
        if let Some(priority) = req.routing_priority {
            rec.routing_priority = priority;
        }
        if let Some(override_slots) = req.max_slots_override {
            rec.max_slots_override = override_slots.map(|v| v.clamp(1, 32));
        }
        rec.updated_at = Utc::now().to_rfc3339();
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE worker_nodes SET name = ?1, enabled = ?2, auto_sync_configs = ?3, routing_priority = ?4, max_slots_override = ?5, no_project_work = ?6, updated_at = ?7 WHERE id = ?8",
            params![
                rec.name,
                if rec.enabled { 1i64 } else { 0i64 },
                if rec.auto_sync_configs { 1i64 } else { 0i64 },
                rec.routing_priority as i64,
                rec.max_slots_override.map(|v| v as i64),
                if rec.no_project_work { 1i64 } else { 0i64 },
                rec.updated_at,
                rec.id
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(Some(rec))
    }

    #[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
    pub fn update_worker_node_runtime(
        &self,
        id: &str,
        status: WorkerNodeStatus,
        capabilities: Option<&WorkerCapabilities>,
        telemetry: Option<&WorkerTelemetry>,
        synced_config_hash: Option<Option<&str>>,
        synced_config_at: Option<Option<&str>>,
        last_seen_at: Option<&str>,
        last_error: Option<Option<&str>>,
    ) -> Result<Option<WorkerNodeRecord>, String> {
        let Some(mut rec) = self.get_worker_node(id)? else {
            return Ok(None);
        };
        rec.status = status;
        if let Some(cap) = capabilities {
            rec.capabilities = cap.clone();
        }
        if let Some(tel) = telemetry {
            rec.telemetry = tel.clone();
        }
        if let Some(hash) = synced_config_hash {
            rec.synced_config_hash = hash.map(str::to_string);
        }
        if let Some(at) = synced_config_at {
            rec.synced_config_at = at.map(str::to_string);
        }
        if let Some(seen) = last_seen_at {
            rec.last_seen_at = Some(seen.to_string());
        }
        if let Some(err) = last_error {
            rec.last_error = err.map(str::to_string);
        }
        rec.updated_at = Utc::now().to_rfc3339();
        let cap_json = serde_json::to_string(&rec.capabilities).map_err(|e| e.to_string())?;
        let tel_json = serde_json::to_string(&rec.telemetry).map_err(|e| e.to_string())?;
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE worker_nodes SET status = ?1, capabilities_json = ?2, telemetry_json = ?3, synced_config_hash = ?4, synced_config_at = ?5, last_seen_at = ?6, last_error = ?7, updated_at = ?8, worker_build_id = ?9, worker_commit = ?10, protocol_version = ?11, can_self_update = ?12 WHERE id = ?13",
            params![
                rec.status.as_str(),
                cap_json,
                tel_json,
                rec.synced_config_hash,
                rec.synced_config_at,
                rec.last_seen_at,
                rec.last_error,
                rec.updated_at,
                rec.capabilities.build_id,
                rec.capabilities.commit,
                rec.capabilities.protocol_version.map(|v| v as i64),
                rec.capabilities.can_self_update.map(|v| if v { 1i64 } else { 0i64 }),
                rec.id
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(Some(rec))
    }

    pub fn set_worker_node_worker_id(&self, id: &str, worker_id: &str) -> Result<(), String> {
        let trimmed = worker_id.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE worker_nodes SET worker_id = ?1, updated_at = ?2 WHERE id = ?3",
            params![trimmed, now, id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn set_worker_node_moved_to_hub(
        &self,
        id: &str,
        hub_machine_id: Option<&str>,
    ) -> Result<Option<WorkerNodeRecord>, String> {
        let now = Utc::now().to_rfc3339();
        {
            let conn = self.conn.lock().map_err(|e| e.to_string())?;
            if let Some(hub_id) = hub_machine_id {
                conn.execute(
                    "UPDATE worker_nodes SET moved_to_hub = ?1, enabled = 0, updated_at = ?2 WHERE id = ?3",
                    params![hub_id, now, id],
                )
                .map_err(|e| e.to_string())?;
            } else {
                conn.execute(
                    "UPDATE worker_nodes SET moved_to_hub = NULL, updated_at = ?1 WHERE id = ?2",
                    params![now, id],
                )
                .map_err(|e| e.to_string())?;
            }
        }
        self.get_worker_node(id)
    }

    pub fn find_worker_node_by_worker_id(
        &self,
        worker_id: &str,
    ) -> Result<Option<WorkerNodeRecord>, String> {
        let trimmed = worker_id.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            &format!(
                "SELECT {} FROM worker_nodes WHERE worker_id = ?1 LIMIT 1",
                Self::WORKER_NODE_COLS
            ),
            params![trimmed],
            Self::map_worker_node_row,
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn find_worker_node_by_url(
        &self,
        tailscale_url: &str,
    ) -> Result<Option<WorkerNodeRecord>, String> {
        let normalized = tailscale_url.trim().trim_end_matches('/');
        if normalized.is_empty() {
            return Ok(None);
        }
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            &format!(
                "SELECT {} FROM worker_nodes WHERE rtrim(tailscale_url, '/') = ?1 LIMIT 1",
                Self::WORKER_NODE_COLS
            ),
            params![normalized],
            Self::map_worker_node_row,
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn delete_worker_node(&self, id: &str) -> Result<Option<WorkerNodeRecord>, String> {
        let existing = self.get_worker_node(id)?;
        if existing.is_some() {
            let conn = self.conn.lock().map_err(|e| e.to_string())?;
            conn.execute("DELETE FROM worker_nodes WHERE id = ?1", params![id])
                .map_err(|e| e.to_string())?;
        }
        Ok(existing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn worker_node_persists_build_commit_protocol_and_self_update_columns() {
        let dir = std::env::temp_dir().join(format!("roger-db-worker-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();

        let rec = WorkerNodeRecord {
            id: "node_persist".into(),
            worker_id: Some("wrk_123".into()),
            moved_to_hub: None,
            name: "Mac Mini".into(),
            tailscale_url: "http://100.64.0.2:47822".into(),
            token_secret_key: "worker/node_persist/token".into(),
            enabled: true,
            no_project_work: false,
            auto_sync_configs: true,
            routing_priority: 100,
            max_slots_override: None,
            status: WorkerNodeStatus::Online,
            capabilities: WorkerCapabilities {
                worker_version: Some("0.1.0".into()),
                hostname: Some("mini".into()),
                os: Some("macos".into()),
                arch: Some("aarch64".into()),
                build_id: Some("build_aaa111".into()),
                commit: Some("abc1234def56".into()),
                protocol_version: Some(2),
                can_self_update: Some(true),
                ..Default::default()
            },
            telemetry: WorkerTelemetry::default(),
            synced_config_hash: None,
            synced_config_at: None,
            last_seen_at: Some("2026-12-28T00:00:00Z".into()),
            last_error: None,
            created_at: "2026-12-28T00:00:00Z".into(),
            updated_at: "2026-12-28T00:00:00Z".into(),
        };
        db.insert_worker_node(&rec).unwrap();

        let loaded = db.get_worker_node("node_persist").unwrap().unwrap();
        assert_eq!(loaded.capabilities.build_id.as_deref(), Some("build_aaa111"));
        assert_eq!(loaded.capabilities.commit.as_deref(), Some("abc1234def56"));
        assert_eq!(loaded.capabilities.protocol_version, Some(2));
        assert_eq!(loaded.capabilities.can_self_update, Some(true));

        let next_caps = WorkerCapabilities {
            build_id: Some("build_bbb222".into()),
            commit: Some("fed9876cba54".into()),
            protocol_version: Some(3),
            can_self_update: Some(false),
            ..loaded.capabilities
        };
        db.update_worker_node_runtime(
            "node_persist",
            WorkerNodeStatus::Online,
            Some(&next_caps),
            None,
            None,
            None,
            Some("2026-12-28T00:05:00Z"),
            None,
        )
        .unwrap();

        let reloaded = db.get_worker_node("node_persist").unwrap().unwrap();
        assert_eq!(reloaded.capabilities.build_id.as_deref(), Some("build_bbb222"));
        assert_eq!(reloaded.capabilities.commit.as_deref(), Some("fed9876cba54"));
        assert_eq!(reloaded.capabilities.protocol_version, Some(3));
        assert_eq!(reloaded.capabilities.can_self_update, Some(false));
        assert!(!reloaded.no_project_work);

        let updated = db
            .update_worker_node(
                "node_persist",
                &PatchWorkerReq {
                    no_project_work: Some(true),
                    ..Default::default()
                },
            )
            .unwrap()
            .unwrap();
        assert!(updated.no_project_work);
        assert!(db.get_worker_node("node_persist").unwrap().unwrap().no_project_work);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
