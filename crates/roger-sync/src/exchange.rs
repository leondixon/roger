use crate::catalog::{Home, Table};
use crate::change::{Change, Page, Refusal, RefusalReason};
use crate::journal::{entry, int_state, set_state, stamp, Entry, Journal, Stamp};
use crate::merge::merge_shared;
use crate::rows::{self, Row};
use crate::{Result, SyncError};
use rusqlite::{params, Connection, ErrorCode, OptionalExtension};
use std::collections::HashSet;

pub trait Hooks {
    /// why: runs before a row is saved, to free values that must be unique, such as a number.
    fn make_room(&self, conn: &Connection, change: &Change) -> Result<()>;
    /// why: a thread deleted at home may have waiting changes here that must not vanish with it.
    fn keep_deleted(&self, conn: &Connection, change: &Change) -> Result<bool>;
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Accepted {
    pub refusals: Vec<Refusal>,
    pub kept: Vec<Change>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Applied {
    pub changes: Vec<Change>,
    pub kept: Vec<Change>,
}

impl Journal {
    pub fn apply_from_hub(
        &self,
        conn: &Connection,
        hub: &str,
        page: &Page,
        hooks: &dyn Hooks,
    ) -> Result<Applied> {
        self.without_recording(conn, || {
            if page.restart {
                set_state(conn, "pulled", 0)?;
                let from = int_state(conn, "seq")?.max(1);
                set_state(conn, "sweep", from)?;
                return Ok(Applied::default());
            }
            let mut applied = Applied::default();
            let (deleted, saved) = self.in_saving_order(&page.changes);
            for change in saved {
                if self.save_from_hub(conn, hub, change, hooks)? {
                    applied.changes.push(change.clone());
                }
            }
            let roots: HashSet<&str> = deleted.iter().map(|change| change.id.as_str()).collect();
            for change in &deleted {
                self.delete_from_hub(conn, hub, change, &roots, hooks, &mut applied)?;
            }
            set_state(conn, "pulled", page.upto)?;
            if !page.more {
                self.sweep_unseen(conn, hooks, &mut applied)?;
            }
            Ok(applied)
        })
    }

    fn in_saving_order<'a>(&self, changes: &'a [Change]) -> (Vec<&'a Change>, Vec<&'a Change>) {
        let (mut deleted, mut saved): (Vec<_>, Vec<_>) =
            changes.iter().partition(|change| change.row.is_none());
        deleted.sort_by_key(|change| std::cmp::Reverse(self.catalog.position(&change.table)));
        saved.sort_by_key(|change| self.catalog.position(&change.table));
        (deleted, saved)
    }

    fn save_from_hub(
        &self,
        conn: &Connection,
        hub: &str,
        change: &Change,
        hooks: &dyn Hooks,
    ) -> Result<bool> {
        let table = self.catalog.table(&change.table)?;
        let Some(theirs) = change.row.as_ref() else {
            return Ok(false);
        };
        if change.home == self.machine {
            return Ok(false);
        }
        let known = entry(conn, table.name, &change.id)?;
        if known
            .as_ref()
            .is_some_and(|e| e.home == self.machine && !e.deleted)
        {
            return Ok(false);
        }
        self.recording(conn, || hooks.make_room(conn, change))?;
        if table.home != Home::Shared {
            save(conn, table, change, theirs)?;
            stamp(
                conn,
                table.name,
                &change.id,
                Stamp {
                    home: &change.home,
                    source: hub,
                    deleted: false,
                    parent: parent_id(table, change),
                },
            )?;
            return Ok(true);
        }
        let mine = rows::read(conn, table, &change.id)?;
        let merged = match (&mine, self.changed_here(conn, known.as_ref())?) {
            (Some(mine), true) => {
                merge_shared(base(conn, table, &change.id)?.as_ref(), mine, theirs)
            }
            _ => theirs.clone(),
        };
        save(conn, table, change, &merged)?;
        set_base(conn, table, &change.id, Some(theirs))?;
        let source = if merged == *theirs { hub } else { "" };
        stamp(
            conn,
            table.name,
            &change.id,
            Stamp {
                home: "",
                source,
                deleted: false,
                parent: None,
            },
        )?;
        Ok(mine.as_ref() != Some(&merged))
    }

    fn delete_from_hub(
        &self,
        conn: &Connection,
        hub: &str,
        change: &Change,
        deleted: &HashSet<&str>,
        hooks: &dyn Hooks,
        applied: &mut Applied,
    ) -> Result<()> {
        let table = self.catalog.table(&change.table)?;
        let known = entry(conn, table.name, &change.id)?;
        if known.as_ref().is_some_and(|e| e.home == self.machine) {
            return Ok(());
        }
        if !rows::exists(conn, table, &change.id)? {
            stamp(
                conn,
                table.name,
                &change.id,
                Stamp {
                    home: &change.home,
                    source: hub,
                    deleted: true,
                    parent: None,
                },
            )?;
            return Ok(());
        }
        match table.home {
            Home::Shared if self.changed_here(conn, known.as_ref())? => {
                set_base(conn, table, &change.id, None)?;
                return Ok(());
            }
            Home::Column(_) if hooks.keep_deleted(conn, change)? => {
                self.adopt(conn, table.name, &change.id)?;
                applied.kept.push(change.clone());
                return Ok(());
            }
            // why: the root is deleted last, so its children must wait for its answer.
            Home::Parent { .. }
                if self.root_is_kept(conn, table, &change.id, deleted, hooks)? =>
            {
                return Ok(());
            }
            _ => {}
        }
        rows::delete(conn, table, &change.id)?;
        set_base(conn, table, &change.id, None)?;
        stamp(
            conn,
            table.name,
            &change.id,
            Stamp {
                home: &change.home,
                source: hub,
                deleted: true,
                parent: None,
            },
        )?;
        applied.changes.push(change.clone());
        Ok(())
    }

    fn changed_here(&self, conn: &Connection, known: Option<&Entry>) -> Result<bool> {
        let pushed = int_state(conn, "pushed")?;
        Ok(known.is_some_and(|e| e.source.is_empty() && e.seq > pushed))
    }

    fn sweep_unseen(
        &self,
        conn: &Connection,
        hooks: &dyn Hooks,
        applied: &mut Applied,
    ) -> Result<()> {
        let from = int_state(conn, "sweep")?;
        if from == 0 {
            return Ok(());
        }
        let unseen = |table: &Table| -> Result<Vec<(String, String)>> {
            Ok(conn
                .prepare_cached(
                    "SELECT row_id,home FROM sync_rows
                     WHERE tbl=?1 AND seq<=?2 AND source<>'' AND deleted=0",
                )?
                .query_map(params![table.name, from], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })?
                .collect::<rusqlite::Result<_>>()?)
        };
        for table in self.catalog.tables {
            if !matches!(table.home, Home::Column(_)) {
                continue;
            }
            for (id, home) in unseen(table)? {
                let root = Change {
                    table: table.name.to_string(),
                    id,
                    home,
                    row: None,
                };
                if hooks.keep_deleted(conn, &root)? {
                    self.adopt(conn, table.name, &root.id)?;
                    applied.kept.push(root);
                }
            }
        }
        for table in self.catalog.tables.iter().rev() {
            for (id, home) in unseen(table)? {
                rows::delete(conn, table, &id)?;
                conn.execute(
                    "DELETE FROM sync_rows WHERE tbl=?1 AND row_id=?2",
                    [table.name, &id],
                )?;
                applied.changes.push(Change {
                    table: table.name.to_string(),
                    id,
                    home,
                    row: None,
                });
            }
        }
        set_state(conn, "sweep", 0)
    }

    pub fn accept(
        &self,
        conn: &Connection,
        from: &str,
        pulled: i64,
        changes: &[Change],
        hooks: &dyn Hooks,
    ) -> Result<Accepted> {
        self.without_recording(conn, || {
            let mut accepted = Accepted::default();
            let (deleted, saved) = self.in_saving_order(changes);
            let roots: HashSet<&str> = deleted.iter().map(|change| change.id.as_str()).collect();
            for change in saved.into_iter().chain(deleted) {
                let table = self.catalog.table(&change.table)?;
                let outcome = self.in_transaction(conn, || {
                    if let Some(refused) = self.not_theirs(conn, from, pulled, table, change)? {
                        return Ok(Some(refused));
                    }
                    if change.row.is_none()
                        && self.keeps(conn, table, change, &roots, hooks, &mut accepted.kept)?
                    {
                        return Ok(None);
                    }
                    self.accept_one(conn, from, table, change)?;
                    Ok(None)
                });
                match outcome {
                    Ok(None) => {}
                    Ok(Some((reason, detail))) => {
                        accepted.refusals.push(refusal(change, reason, detail));
                    }
                    Err(error) => match refusal_for(&error) {
                        Some(reason) => {
                            accepted
                                .refusals
                                .push(refusal(change, reason, error.to_string()));
                        }
                        None => return Err(error),
                    },
                }
            }
            Ok(accepted)
        })
    }

    /// why: something may be waiting here for a thread that its home has just deleted.
    fn keeps(
        &self,
        conn: &Connection,
        table: &Table,
        change: &Change,
        deleted: &HashSet<&str>,
        hooks: &dyn Hooks,
        kept: &mut Vec<Change>,
    ) -> Result<bool> {
        if !rows::exists(conn, table, &change.id)? {
            return Ok(false);
        }
        match table.home {
            Home::Column(_) if hooks.keep_deleted(conn, change)? => {
                self.adopt(conn, table.name, &change.id)?;
                kept.push(change.clone());
                Ok(true)
            }
            Home::Parent { .. } => self.root_is_kept(conn, table, &change.id, deleted, hooks),
            _ => Ok(false),
        }
    }

    fn not_theirs(
        &self,
        conn: &Connection,
        from: &str,
        pulled: i64,
        table: &'static Table,
        change: &Change,
    ) -> Result<Option<(RefusalReason, String)>> {
        if change
            .row
            .as_ref()
            .is_some_and(|row| table.id_of(row).as_deref() != Some(change.id.as_str()))
        {
            return Ok(Some((
                RefusalReason::NotYours,
                "names another row".to_string(),
            )));
        }
        let known = entry(conn, table.name, &change.id)?;
        if table.home == Home::Shared {
            if known
                .as_ref()
                .is_some_and(|e| e.seq > pulled && e.source != from)
            {
                return Ok(Some((RefusalReason::Stale, String::new())));
            }
        } else {
            let owner = known
                .as_ref()
                .filter(|e| !e.deleted)
                .map(|e| e.home.clone());
            let parent_home = self.parent_home(conn, table, change)?;
            for home in [owner, parent_home, Some(change.home.clone())]
                .into_iter()
                .flatten()
            {
                if home != from {
                    return Ok(Some((
                        RefusalReason::NotYours,
                        format!("belongs to {home}"),
                    )));
                }
            }
        }
        Ok(None)
    }

    fn accept_one(
        &self,
        conn: &Connection,
        from: &str,
        table: &'static Table,
        change: &Change,
    ) -> Result<()> {
        let known = entry(conn, table.name, &change.id)?;
        if table.home != Home::Shared
            && change.row.is_none()
            && known.is_some_and(|e| e.home != from)
        {
            return Ok(());
        }
        let home = if table.home == Home::Shared { "" } else { from };
        match &change.row {
            Some(row) => save(conn, table, change, row)?,
            None => rows::delete(conn, table, &change.id)?,
        }
        stamp(
            conn,
            table.name,
            &change.id,
            Stamp {
                home,
                source: from,
                deleted: change.row.is_none(),
                parent: parent_id(table, change),
            },
        )?;
        Ok(())
    }

    fn parent_home(
        &self,
        conn: &Connection,
        table: &Table,
        change: &Change,
    ) -> Result<Option<String>> {
        let (Home::Parent { table: parent, .. }, Some(id)) = (table.home, parent_id(table, change))
        else {
            return Ok(None);
        };
        Ok(entry(conn, parent, id)?
            .filter(|e| !e.deleted)
            .map(|e| e.home))
    }

    /// why: a refused row still has its unsent edit, so it counts as changed again and keeps its base.
    pub fn sent(&self, conn: &Connection, page: &Page, refusals: &[Refusal]) -> Result<()> {
        self.in_transaction(conn, || {
            for change in &page.changes {
                let table = self.catalog.table(&change.table)?;
                let refused = refusals
                    .iter()
                    .any(|r| r.table == change.table && r.id == change.id);
                if refused {
                    if let Some(e) = entry(conn, table.name, &change.id)? {
                        let again = Stamp {
                            home: &e.home,
                            source: "",
                            deleted: e.deleted,
                            parent: None,
                        };
                        stamp(conn, table.name, &change.id, again)?;
                    }
                } else if table.home == Home::Shared {
                    set_base(conn, table, &change.id, change.row.as_ref())?;
                }
            }
            self.set_pushed(conn, page.upto)
        })
    }

    fn root_is_kept(
        &self,
        conn: &Connection,
        table: &Table,
        id: &str,
        deleted: &HashSet<&str>,
        hooks: &dyn Hooks,
    ) -> Result<bool> {
        let (mut table, mut id) = (*table, id.to_string());
        while let Home::Parent {
            table: parent,
            column,
        } = table.home
        {
            let above: Option<String> = conn
                .query_row(
                    &format!(
                        "SELECT {column} FROM {} WHERE {}=?1",
                        table.name,
                        table.id_sql("")
                    ),
                    [&id],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(above) = above else {
                return Ok(false);
            };
            table = *self.catalog.table(parent)?;
            id = above;
        }
        if !deleted.contains(id.as_str()) {
            return Ok(false);
        }
        let root = Change {
            table: table.name.to_string(),
            home: String::new(),
            row: None,
            id,
        };
        hooks.keep_deleted(conn, &root)
    }
}

fn save(conn: &Connection, table: &'static Table, change: &Change, row: &Row) -> Result<()> {
    rows::write(conn, table, row).map_err(|error| match error {
        SyncError::Storage(rusqlite::Error::SqliteFailure(code, message)) => SyncError::Row {
            table: table.name.to_string(),
            id: change.id.clone(),
            reason: format!(
                "{}: {}",
                match code.extended_code {
                    rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY => "missing parent",
                    rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE => "taken",
                    _ if code.code == ErrorCode::ConstraintViolation => "not allowed",
                    _ => "storage",
                },
                message.unwrap_or_default()
            ),
        },
        other => other,
    })
}

fn refusal_for(error: &SyncError) -> Option<RefusalReason> {
    match error {
        SyncError::Row { reason, .. } if reason.starts_with("taken") => Some(RefusalReason::Taken),
        SyncError::Row { reason, .. } if reason.starts_with("missing parent") => {
            Some(RefusalReason::MissingParent)
        }
        _ => None,
    }
}

fn refusal(change: &Change, reason: RefusalReason, detail: String) -> Refusal {
    Refusal {
        table: change.table.clone(),
        id: change.id.clone(),
        reason,
        detail,
    }
}

fn parent_id<'a>(table: &Table, change: &'a Change) -> Option<&'a str> {
    let Home::Parent { column, .. } = table.home else {
        return None;
    };
    change.row.as_ref()?.get(column)?.as_str()
}

fn base(conn: &Connection, table: &Table, id: &str) -> Result<Option<Row>> {
    let json: Option<String> = conn
        .query_row(
            "SELECT base_json FROM sync_shared WHERE tbl=?1 AND row_id=?2",
            [table.name, id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(json.map(|json| serde_json::from_str(&json)).transpose()?)
}

fn set_base(conn: &Connection, table: &Table, id: &str, row: Option<&Row>) -> Result<()> {
    match row {
        Some(row) => conn.execute(
            "INSERT OR REPLACE INTO sync_shared VALUES(?1,?2,?3)",
            params![table.name, id, serde_json::to_string(row)?],
        )?,
        None => conn.execute(
            "DELETE FROM sync_shared WHERE tbl=?1 AND row_id=?2",
            [table.name, id],
        )?,
    };
    Ok(())
}
