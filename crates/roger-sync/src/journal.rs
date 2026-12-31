use crate::catalog::{Catalog, Home, Table};
use crate::change::{Change, Page};
use crate::marks::Mark;
use crate::{rows, Result, SyncError};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience<'a> {
    Hub,
    Machine(&'a str),
}

#[derive(Debug, Clone)]
pub struct Journal {
    pub(crate) catalog: Catalog,
    pub(crate) machine: String,
}

#[derive(Debug, Clone)]
pub(crate) struct Entry {
    pub home: String,
    pub source: String,
    pub seq: i64,
    pub deleted: bool,
    pub parent: Option<String>,
}

pub(crate) const NOW: &str = "(SELECT value FROM sync_state WHERE key='seq')";
const TICK: &str = "UPDATE sync_state SET value=value+1 WHERE key='seq'";

impl Journal {
    pub fn install(conn: &Connection, catalog: Catalog, machine: &str) -> Result<Self> {
        let journal = Self {
            catalog,
            machine: machine.to_string(),
        };
        journal.in_transaction(conn, || {
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS sync_state(key TEXT PRIMARY KEY, value) WITHOUT ROWID;
                 CREATE TABLE IF NOT EXISTS sync_rows(
                    tbl TEXT NOT NULL, row_id TEXT NOT NULL, home TEXT NOT NULL,
                    source TEXT NOT NULL DEFAULT '', seq INTEGER NOT NULL,
                    deleted INTEGER NOT NULL DEFAULT 0, parent_id TEXT,
                    changed_at TEXT NOT NULL DEFAULT '',
                    PRIMARY KEY(tbl, row_id)) WITHOUT ROWID;
                 CREATE INDEX IF NOT EXISTS idx_sync_rows_seq ON sync_rows(seq);
                 CREATE TABLE IF NOT EXISTS sync_shared(
                    tbl TEXT NOT NULL, row_id TEXT NOT NULL, base_json TEXT NOT NULL,
                    PRIMARY KEY(tbl, row_id)) WITHOUT ROWID;
                 CREATE TABLE IF NOT EXISTS sync_marks(
                    n INTEGER PRIMARY KEY AUTOINCREMENT, machine TEXT NOT NULL,
                    kind TEXT NOT NULL, mark TEXT NOT NULL UNIQUE);
                 INSERT OR IGNORE INTO sync_state VALUES
                    ('seq',0),('muted',0),('pulled',0),('pushed',0);",
            )?;
            journal.claim_database(conn)?;
            for table in catalog.tables {
                journal.record_existing(conn, table)?;
                journal.watch(conn, table)?;
            }
            Ok(())
        })?;
        Ok(journal)
    }

    pub fn machine(&self) -> &str {
        &self.machine
    }

    /// why: a copied database still carries the first machine's name and position.
    fn claim_database(&self, conn: &Connection) -> Result<()> {
        let before = text_state(conn, "machine")?;
        if let Some(before) = before.as_deref().filter(|name| *name != self.machine) {
            conn.execute("UPDATE sync_state SET value=1 WHERE key='muted'", [])?;
            for table in self.catalog.tables {
                if let Home::Column(column) = table.home {
                    conn.execute(
                        &format!(
                            "UPDATE {} SET {column}=?1 WHERE {column} IS NULL",
                            table.name
                        ),
                        [before],
                    )?;
                    conn.execute(
                        &format!("UPDATE {} SET {column}=NULL WHERE {column}=?1", table.name),
                        [&self.machine],
                    )?;
                }
            }
            conn.execute_batch(
                "DELETE FROM sync_rows; DELETE FROM sync_shared; DELETE FROM sync_marks;
                 DELETE FROM sync_state WHERE key IN ('hub','pull_mark','push_mark');
                 UPDATE sync_state SET value=0 WHERE key IN ('muted','pulled','pushed');",
            )?;
        }
        conn.execute(
            "INSERT OR REPLACE INTO sync_state VALUES('machine',?1)",
            [&self.machine],
        )?;
        Ok(())
    }

    fn me(&self) -> String {
        format!("'{}'", self.machine.replace('\'', "''"))
    }

    fn home_sql(&self, table: &Table, row: &str) -> String {
        match table.home {
            Home::Column(column) => format!("COALESCE({row}{column},{})", self.me()),
            Home::Parent {
                table: parent,
                column,
            } => format!(
                "COALESCE((SELECT home FROM sync_rows WHERE tbl='{parent}' AND row_id={row}{column}),{})",
                self.me()
            ),
            Home::Shared => "''".to_string(),
        }
    }

    fn record_existing(&self, conn: &Connection, table: &Table) -> Result<()> {
        conn.execute(
            &format!(
                "INSERT INTO sync_rows(tbl,row_id,home,parent_id,seq,changed_at)
                 SELECT '{name}', {id}, {home}, {parent}, {NOW} + row_number() OVER (ORDER BY rowid),
                        strftime('%Y-%m-%dT%H:%M:%fZ','now')
                 FROM {name} WHERE NOT EXISTS
                    (SELECT 1 FROM sync_rows s WHERE s.tbl='{name}' AND s.row_id={outer} AND s.deleted=0)
                 ON CONFLICT(tbl,row_id) DO UPDATE SET home=excluded.home, seq=excluded.seq,
                    parent_id=excluded.parent_id, source='', deleted=0, changed_at=excluded.changed_at",
                name = table.name,
                id = table.id_sql(""),
                outer = table.id_sql(&format!("{}.", table.name)),
                home = self.home_sql(table, &format!("{}.", table.name)),
                parent = parent_sql(table, ""),
            ),
            [],
        )?;
        conn.execute(
            "UPDATE sync_state SET value=max(value,(SELECT COALESCE(max(seq),0) FROM sync_rows))
             WHERE key='seq'",
            [],
        )?;
        Ok(())
    }

    fn watch(&self, conn: &Connection, table: &Table) -> Result<()> {
        let name = table.name;
        let columns = table.synced_columns(conn)?;
        let recording = "(SELECT value FROM sync_state WHERE key='muted')=0";
        let changed = columns
            .iter()
            .map(|column| format!("OLD.{column} IS NOT NEW.{column}"))
            .collect::<Vec<_>>()
            .join(" OR ");
        let save = |row: &str, deleted: u8| {
            format!(
                "{TICK};
                 INSERT INTO sync_rows(tbl,row_id,home,parent_id,seq,deleted,changed_at)
                 VALUES('{name}',{id},{home},{parent},{NOW},{deleted},strftime('%Y-%m-%dT%H:%M:%fZ','now'))
                 ON CONFLICT(tbl,row_id) DO UPDATE SET seq=excluded.seq, source='',
                    parent_id=excluded.parent_id, home=CASE WHEN sync_rows.deleted THEN excluded.home ELSE sync_rows.home END,
                    deleted=excluded.deleted, changed_at=excluded.changed_at
                 WHERE sync_rows.deleted OR sync_rows.home IN ('',{me});",
                id = table.id_sql(row),
                home = self.home_sql(table, row),
                parent = parent_sql(table, row),
                me = self.me(),
            )
        };
        conn.execute_batch(&format!(
            "DROP TRIGGER IF EXISTS sync_{name}_insert;
             DROP TRIGGER IF EXISTS sync_{name}_update;
             DROP TRIGGER IF EXISTS sync_{name}_delete;
             CREATE TRIGGER sync_{name}_insert AFTER INSERT ON {name} WHEN {recording} BEGIN {insert} END;
             CREATE TRIGGER sync_{name}_update AFTER UPDATE ON {name} WHEN {recording} AND ({changed}) BEGIN {update} END;
             CREATE TRIGGER sync_{name}_delete AFTER DELETE ON {name} WHEN {recording} BEGIN {delete} END;",
            insert = save("NEW.", 0),
            update = save("NEW.", 0),
            delete = save("OLD.", 1),
        ))?;
        Ok(())
    }

    pub fn changes_since(
        &self,
        conn: &Connection,
        audience: Audience<'_>,
        after: i64,
        max_rows: usize,
        max_bytes: usize,
    ) -> Result<Page> {
        let (filter, name) = match audience {
            Audience::Hub => ("source=?2 AND home IN ('',?3)", ""),
            Audience::Machine(name) => (
                "source<>?2 AND home<>?2 AND (source<>'' OR home IN ('',?3))",
                name,
            ),
        };
        let latest = int_state(conn, "seq")?;
        if !name.is_empty() && after > 0 && after < int_state(conn, "forgotten")? {
            return Ok(Page {
                upto: 0,
                restart: true,
                ..Default::default()
            });
        }
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT tbl,row_id,seq FROM sync_rows WHERE seq>?1 AND {filter} ORDER BY seq LIMIT ?4"
        ))?;
        let found = stmt
            .query_map(
                params![after, name, self.machine, max_rows as i64 + 1],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut page = Page {
            upto: latest,
            more: found.len() > max_rows,
            ..Default::default()
        };
        let (mut seen, mut bytes, mut last) = (HashSet::new(), 0, after);
        for (index, (table, id, seq)) in found.into_iter().take(max_rows).enumerate() {
            if index > 0 && bytes > max_bytes {
                page.more = true;
                break;
            }
            self.add_with_parents(conn, &table, &id, &mut seen, &mut page.changes, &mut bytes)?;
            last = seq;
        }
        if page.more {
            page.upto = last;
        }
        Ok(page)
    }

    /// why: a parent edited after its child sits on a later page, and the child needs it first.
    fn add_with_parents(
        &self,
        conn: &Connection,
        table: &str,
        id: &str,
        seen: &mut HashSet<(String, String)>,
        changes: &mut Vec<Change>,
        bytes: &mut usize,
    ) -> Result<()> {
        if !seen.insert((table.to_string(), id.to_string())) {
            return Ok(());
        }
        let spec = self.catalog.table(table)?;
        let Some(entry) = entry(conn, table, id)? else {
            return Ok(());
        };
        let mut row = if entry.deleted {
            // why: whoever keeps a deleted thread must hear about it before losing its messages.
            if let (Home::Parent { table: parent, .. }, Some(id)) = (spec.home, &entry.parent) {
                if self::entry(conn, parent, id)?.is_some_and(|above| above.deleted) {
                    self.add_with_parents(conn, parent, id, seen, changes, bytes)?;
                }
            }
            None
        } else {
            rows::read(conn, spec, id)?
        };
        if let Some(row) = row.as_mut() {
            match spec.home {
                Home::Column(column) => {
                    row.insert(column.to_string(), entry.home.clone().into());
                }
                Home::Parent {
                    table: parent,
                    column,
                } => {
                    if let Some(parent_id) = row.get(column).and_then(|value| value.as_str()) {
                        let parent_id = parent_id.to_string();
                        self.add_with_parents(conn, parent, &parent_id, seen, changes, bytes)?;
                    }
                }
                Home::Shared => {}
            }
        }
        *bytes += serde_json::to_string(&row)?.len();
        changes.push(Change {
            table: table.to_string(),
            id: id.to_string(),
            home: entry.home,
            row,
        });
        Ok(())
    }

    pub fn home_of(&self, conn: &Connection, table: &str, id: &str) -> Result<Option<String>> {
        Ok(entry(conn, table, id)?.map(|entry| entry.home))
    }

    pub fn latest(&self, conn: &Connection) -> Result<i64> {
        int_state(conn, "seq")
    }

    pub fn waiting(&self, conn: &Connection) -> Result<i64> {
        Ok(conn.query_row(
            "SELECT count(*) FROM sync_rows WHERE source='' AND home IN ('',?1)
             AND seq>(SELECT value FROM sync_state WHERE key='pushed')",
            [&self.machine],
            |row| row.get(0),
        )?)
    }

    pub fn hub(&self, conn: &Connection) -> Result<Option<String>> {
        Ok(text_state(conn, "hub")?.filter(|hub| !hub.is_empty()))
    }

    pub fn pulled(&self, conn: &Connection) -> Result<i64> {
        int_state(conn, "pulled")
    }

    pub fn pushed(&self, conn: &Connection) -> Result<i64> {
        int_state(conn, "pushed")
    }

    pub fn set_pushed(&self, conn: &Connection, seq: i64) -> Result<()> {
        set_state(conn, "pushed", seq)
    }

    /// why: positions belong to one hub's database; another hub, or a replaced one, starts from zero.
    pub fn follow_hub(&self, conn: &Connection, hub: &str) -> Result<bool> {
        if text_state(conn, "hub")?.as_deref() == Some(hub) {
            return Ok(false);
        }
        self.in_transaction(conn, || {
            conn.execute("INSERT OR REPLACE INTO sync_state VALUES('hub',?1)", [hub])?;
            set_state(conn, "pulled", 0)?;
            set_state(conn, "pushed", 0)?;
            self.keep_mark(conn, Mark::Pull, "")?;
            self.keep_mark(conn, Mark::Push, "")?;
            conn.execute("DELETE FROM sync_shared", [])?;
            conn.execute(
                "UPDATE sync_rows SET source='' WHERE home IN ('',?1)",
                [&self.machine],
            )?;
            Ok(())
        })?;
        Ok(true)
    }

    pub fn republish(&self, conn: &Connection, table: &str, id: &str) -> Result<()> {
        self.in_transaction(conn, || self.stamp_tree(conn, table, id, None))
    }

    pub fn adopt(&self, conn: &Connection, table: &str, id: &str) -> Result<()> {
        let spec = self.catalog.table(table)?;
        let Home::Column(column) = spec.home else {
            return Err(SyncError::Domain(format!("{table} has no home to change")));
        };
        self.without_recording(conn, || {
            conn.execute(
                &format!(
                    "UPDATE {table} SET {column}=NULL WHERE {}=?1",
                    spec.id_sql("")
                ),
                [id],
            )?;
            self.stamp_tree(conn, table, id, Some(&self.machine))
        })
    }

    /// why: the row becomes another machine's without being sent there, which already has it.
    pub fn hand_to(&self, conn: &Connection, table: &str, id: &str, machine: &str) -> Result<()> {
        let spec = self.catalog.table(table)?;
        let Home::Column(column) = spec.home else {
            return Err(SyncError::Domain(format!("{table} has no home to change")));
        };
        self.without_recording(conn, || {
            conn.execute(
                &format!(
                    "UPDATE {table} SET {column}=?2 WHERE {}=?1",
                    spec.id_sql("")
                ),
                [id, machine],
            )?;
            self.stamp_tree(conn, table, id, Some(machine))
        })
    }

    /// why: another Mac kept this thread first, so its version replaces the one here.
    pub fn give_up(&self, conn: &Connection, table: &str, id: &str) -> Result<()> {
        let spec = self.catalog.table(table)?;
        self.without_recording(conn, || {
            self.forget_tree(conn, table, id)?;
            rows::delete(conn, spec, id)?;
            self.keep_mark(conn, Mark::Pull, "")?;
            set_state(conn, "pulled", 0)
        })
    }

    fn forget_tree(&self, conn: &Connection, table: &str, id: &str) -> Result<()> {
        for (child, _) in self.catalog.children(table) {
            let ids = conn
                .prepare_cached("SELECT row_id FROM sync_rows WHERE tbl=?1 AND parent_id=?2")?
                .query_map([child.name, id], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for child_id in ids {
                self.forget_tree(conn, child.name, &child_id)?;
            }
        }
        conn.execute(
            "DELETE FROM sync_rows WHERE tbl=?1 AND row_id=?2",
            [table, id],
        )?;
        Ok(())
    }

    fn stamp_tree(
        &self,
        conn: &Connection,
        table: &str,
        id: &str,
        home: Option<&str>,
    ) -> Result<()> {
        conn.execute(TICK, [])?;
        conn.execute(
            &format!(
                "UPDATE sync_rows SET seq={NOW}, source='', home=COALESCE(?3,home)
                 WHERE tbl=?1 AND row_id=?2"
            ),
            params![table, id, home],
        )?;
        for (child, column) in self.catalog.children(table) {
            let ids = conn
                .prepare_cached(&format!(
                    "SELECT {} FROM {} WHERE {column}=?1 ORDER BY rowid",
                    child.id_sql(""),
                    child.name
                ))?
                .query_map([id], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for child_id in ids {
                self.stamp_tree(conn, child.name, &child_id, home)?;
            }
        }
        Ok(())
    }

    /// why: a machine that was away longer than this cannot learn what was deleted, so it starts over.
    pub fn forget_deleted_before(&self, conn: &Connection, when: &str) -> Result<usize> {
        // why: a deletion made while away must still reach the hub, however long that took.
        let unsent = match text_state(conn, "hub")? {
            Some(_) => {
                " AND NOT (source='' AND seq>(SELECT value FROM sync_state WHERE key='pushed'))"
            }
            None => "",
        };
        let old = format!("deleted=1 AND changed_at<>'' AND changed_at<?1{unsent}");
        self.in_transaction(conn, || {
            let newest: Option<i64> = conn.query_row(
                &format!("SELECT max(seq) FROM sync_rows WHERE {old}"),
                [when],
                |row| row.get(0),
            )?;
            if let Some(newest) = newest {
                set_state(conn, "forgotten", newest)?;
            }
            Ok(conn.execute(&format!("DELETE FROM sync_rows WHERE {old}"), [when])?)
        })
    }

    pub fn without_recording<T>(
        &self,
        conn: &Connection,
        run: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        self.in_transaction(conn, || {
            let before = int_state(conn, "muted")?;
            set_state(conn, "muted", 1)?;
            let result = run()?;
            set_state(conn, "muted", before)?;
            Ok(result)
        })
    }

    pub(crate) fn recording<T>(
        &self,
        conn: &Connection,
        run: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let before = int_state(conn, "muted")?;
        set_state(conn, "muted", 0)?;
        let result = run()?;
        set_state(conn, "muted", before)?;
        Ok(result)
    }

    pub fn in_transaction<T>(
        &self,
        conn: &Connection,
        run: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        conn.execute_batch("SAVEPOINT sync_step")?;
        match run() {
            Ok(value) => {
                conn.execute_batch("RELEASE sync_step")?;
                Ok(value)
            }
            Err(error) => {
                conn.execute_batch("ROLLBACK TO sync_step; RELEASE sync_step")?;
                Err(error)
            }
        }
    }
}

pub(crate) fn entry(conn: &Connection, table: &str, id: &str) -> Result<Option<Entry>> {
    Ok(conn
        .prepare_cached(
            "SELECT home,source,seq,deleted,parent_id FROM sync_rows WHERE tbl=?1 AND row_id=?2",
        )?
        .query_row([table, id], |row| {
            Ok(Entry {
                home: row.get(0)?,
                source: row.get(1)?,
                seq: row.get(2)?,
                deleted: row.get(3)?,
                parent: row.get(4)?,
            })
        })
        .optional()?)
}

pub(crate) struct Stamp<'a> {
    pub home: &'a str,
    pub source: &'a str,
    pub deleted: bool,
    pub parent: Option<&'a str>,
}

pub(crate) fn stamp(conn: &Connection, table: &str, id: &str, stamp: Stamp<'_>) -> Result<()> {
    conn.execute(TICK, [])?;
    conn.prepare_cached(&format!(
        "INSERT INTO sync_rows(tbl,row_id,home,source,seq,deleted,parent_id,changed_at)
         VALUES(?1,?2,?3,?4,{NOW},?5,?6,strftime('%Y-%m-%dT%H:%M:%fZ','now'))
         ON CONFLICT(tbl,row_id) DO UPDATE SET home=excluded.home, source=excluded.source,
            seq=excluded.seq, deleted=excluded.deleted, changed_at=excluded.changed_at,
            parent_id=COALESCE(excluded.parent_id,sync_rows.parent_id)"
    ))?
    .execute(params![
        table,
        id,
        stamp.home,
        stamp.source,
        stamp.deleted,
        stamp.parent
    ])?;
    Ok(())
}

fn parent_sql(table: &Table, row: &str) -> String {
    match table.home {
        Home::Parent { column, .. } => format!("{row}{column}"),
        _ => "NULL".to_string(),
    }
}

pub(crate) fn int_state(conn: &Connection, key: &str) -> Result<i64> {
    Ok(conn
        .prepare_cached("SELECT value FROM sync_state WHERE key=?1")?
        .query_row([key], |row| row.get(0))
        .optional()?
        .unwrap_or(0))
}

pub(crate) fn text_state(conn: &Connection, key: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row("SELECT value FROM sync_state WHERE key=?1", [key], |row| {
            row.get(0)
        })
        .optional()?)
}

pub(crate) fn set_state(conn: &Connection, key: &str, value: i64) -> Result<()> {
    conn.prepare_cached("INSERT OR REPLACE INTO sync_state VALUES(?1,?2)")?
        .execute(params![key, value])?;
    Ok(())
}

pub(crate) fn set_text_state(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO sync_state VALUES(?1,?2)",
        [key, value],
    )?;
    Ok(())
}
