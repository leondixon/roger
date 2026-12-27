use crate::rows::Row;
use crate::{Result, SyncError};
use rusqlite::Connection;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Home {
    /// why: NULL means this machine, so rows need no rewriting before the first sync.
    Column(&'static str),
    Parent {
        table: &'static str,
        column: &'static str,
    },
    Shared,
}

#[derive(Debug, Clone, Copy)]
pub struct Table {
    pub name: &'static str,
    pub key: &'static [&'static str],
    pub home: Home,
    /// why: a new row needs a value here on machines that have not set their own.
    pub local: &'static [(&'static str, &'static str)],
}

#[derive(Debug, Clone, Copy)]
pub struct Catalog {
    /// why: parents come before their children, so foreign keys hold while rows are saved.
    pub tables: &'static [Table],
}

impl Catalog {
    pub fn table(&self, name: &str) -> Result<&'static Table> {
        self.tables
            .iter()
            .find(|table| table.name == name)
            .ok_or_else(|| SyncError::UnknownTable(name.to_string()))
    }

    pub(crate) fn position(&self, name: &str) -> usize {
        self.tables
            .iter()
            .position(|table| table.name == name)
            .unwrap_or(self.tables.len())
    }

    pub(crate) fn children(
        &self,
        parent: &str,
    ) -> impl Iterator<Item = (&'static Table, &'static str)> + '_ {
        let parent = parent.to_string();
        self.tables
            .iter()
            .filter_map(move |table| match table.home {
                Home::Parent { table: of, column } if of == parent => Some((table, column)),
                _ => None,
            })
    }

    pub fn fingerprint(&self, conn: &Connection) -> Result<String> {
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for table in self.tables {
            let mut columns = table.synced_columns(conn)?;
            columns.sort();
            for part in std::iter::once(table.name).chain(columns.iter().map(String::as_str)) {
                for byte in part.bytes().chain([0]) {
                    hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
                }
            }
        }
        Ok(format!("{}-{hash:016x}", crate::PROTOCOL))
    }
}

impl Table {
    pub(crate) fn synced_columns(&self, conn: &Connection) -> Result<Vec<String>> {
        let mut stmt = conn.prepare_cached("SELECT name FROM pragma_table_info(?1)")?;
        let columns = stmt
            .query_map([self.name], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if columns.is_empty() {
            return Err(SyncError::UnknownTable(self.name.to_string()));
        }
        Ok(columns
            .into_iter()
            .filter(|column| !self.local.iter().any(|(local, _)| local == column))
            .collect())
    }

    pub(crate) fn id_of(&self, row: &Row) -> Option<String> {
        match self.key {
            [only] => row.get(*only)?.as_str().map(str::to_string),
            many => {
                let parts: Option<Vec<_>> = many.iter().map(|column| row.get(*column)).collect();
                serde_json::to_string(&parts?).ok()
            }
        }
    }

    pub(crate) fn id_sql(&self, row: &str) -> String {
        match self.key {
            [only] => format!("{row}{only}"),
            many => format!(
                "json_array({})",
                many.iter()
                    .map(|column| format!("{row}{column}"))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
        }
    }
}
