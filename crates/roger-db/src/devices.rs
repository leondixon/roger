use super::Database;
use rusqlite::{params, Connection, OptionalExtension};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceRecord {
    pub id: String,
    pub name: String,
    pub scope: String,
    pub created_at: i64,
    pub last_seen_at: Option<i64>,
    pub revoked_at: Option<i64>,
    pub machine_id: Option<String>,
}

pub(super) fn init_schema(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS devices (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            token_hash BLOB NOT NULL UNIQUE,
            scope TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            last_seen_at INTEGER,
            revoked_at INTEGER
        );",
    )
    .map_err(|e| format!("init devices: {e}"))?;
    Database::ensure_columns(conn, "devices", &[("machine_id", "TEXT")])
}

const COLS: &str = "id, name, scope, created_at, last_seen_at, revoked_at, machine_id";

fn map_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<DeviceRecord> {
    Ok(DeviceRecord {
        id: r.get(0)?,
        name: r.get(1)?,
        scope: r.get(2)?,
        created_at: r.get(3)?,
        last_seen_at: r.get(4)?,
        revoked_at: r.get(5)?,
        machine_id: r.get(6)?,
    })
}

impl Database {
    pub fn insert_device(
        &self,
        id: &str,
        name: &str,
        token_hash: &[u8],
        scope: &str,
        now: i64,
    ) -> Result<(), String> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO devices (id, name, token_hash, scope, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, name, token_hash, scope, now],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
        })
    }

    pub fn insert_member_device(
        &self,
        id: &str,
        name: &str,
        token_hash: &[u8],
        machine_id: &str,
        now: i64,
    ) -> Result<(), String> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO devices (id, name, token_hash, scope, created_at, machine_id) VALUES (?1, ?2, ?3, 'member', ?4, ?5)",
                params![id, name, token_hash, now, machine_id],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
        })
    }

    pub fn revoke_member_devices_for_machine(
        &self,
        machine_id: &str,
        now: i64,
    ) -> Result<Vec<String>, String> {
        self.with_conn(|conn| {
            let mut stmt = conn
                .prepare(
                    "UPDATE devices SET revoked_at = ?2 WHERE scope = 'member' AND machine_id = ?1 AND revoked_at IS NULL RETURNING id",
                )
                .map_err(|e| e.to_string())?;
            let ids = stmt
                .query_map(params![machine_id, now], |r| r.get::<_, String>(0))
                .map_err(|e| e.to_string())?;
            ids.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
        })
    }

    pub fn list_devices(&self) -> Result<Vec<DeviceRecord>, String> {
        self.with_conn(|conn| {
            let mut stmt = conn
                .prepare(&format!(
                    "SELECT {COLS} FROM devices ORDER BY created_at DESC, id"
                ))
                .map_err(|e| e.to_string())?;
            let rows = stmt.query_map([], map_row).map_err(|e| e.to_string())?;
            rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
        })
    }

    pub fn get_device(&self, id: &str) -> Result<Option<DeviceRecord>, String> {
        self.with_conn(|conn| {
            conn.query_row(
                &format!("SELECT {COLS} FROM devices WHERE id = ?1"),
                params![id],
                map_row,
            )
            .optional()
            .map_err(|e| e.to_string())
        })
    }

    pub fn find_active_device_by_token_hash(
        &self,
        token_hash: &[u8],
    ) -> Result<Option<DeviceRecord>, String> {
        self.with_conn(|conn| {
            conn.query_row(
                &format!(
                    "SELECT {COLS} FROM devices WHERE token_hash = ?1 AND revoked_at IS NULL"
                ),
                params![token_hash],
                map_row,
            )
            .optional()
            .map_err(|e| e.to_string())
        })
    }

    pub fn touch_device(&self, id: &str, now: i64) -> Result<(), String> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE devices SET last_seen_at = ?2 WHERE id = ?1",
                params![id, now],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
        })
    }

    pub fn revoke_device(&self, id: &str, now: i64) -> Result<bool, String> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE devices SET revoked_at = ?2 WHERE id = ?1 AND revoked_at IS NULL",
                params![id, now],
            )
            .map(|n| n > 0)
            .map_err(|e| e.to_string())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_lookup_ignores_revoked() {
        let db = Database::open_in_memory().unwrap();
        db.insert_device("d1", "Phone", &[1, 2, 3], "mobile", 10).unwrap();
        assert_eq!(
            db.find_active_device_by_token_hash(&[1, 2, 3]).unwrap().unwrap().id,
            "d1"
        );
        assert!(db.revoke_device("d1", 20).unwrap());
        assert!(!db.revoke_device("d1", 30).unwrap());
        assert!(db.find_active_device_by_token_hash(&[1, 2, 3]).unwrap().is_none());
        assert_eq!(db.get_device("d1").unwrap().unwrap().revoked_at, Some(20));
    }

    #[test]
    fn one_live_member_credential_per_machine() {
        let db = Database::open_in_memory().unwrap();
        db.insert_member_device("m1", "Mac", &[1], "machine-a", 10).unwrap();
        db.insert_member_device("m2", "Mac", &[2], "machine-b", 10).unwrap();
        assert_eq!(
            db.revoke_member_devices_for_machine("machine-a", 20).unwrap(),
            vec!["m1".to_string()]
        );
        assert!(db.find_active_device_by_token_hash(&[1]).unwrap().is_none());
        let other = db.find_active_device_by_token_hash(&[2]).unwrap().unwrap();
        assert_eq!(other.machine_id.as_deref(), Some("machine-b"));
        assert_eq!(other.scope, "member");
    }
}
