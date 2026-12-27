use crate::journal::{set_text_state, text_state, Journal};
use crate::Result;
use rusqlite::{params, Connection, OptionalExtension};

/// why: a restored backup reuses positions, so each one handed out also carries a random mark that
/// the backup cannot know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Pull,
    Push,
}

impl Mark {
    fn key(self) -> &'static str {
        match self {
            Self::Pull => "pull_mark",
            Self::Push => "push_mark",
        }
    }
}

impl Journal {
    pub fn issue_mark(&self, conn: &Connection, to: &str, kind: Mark) -> Result<String> {
        Ok(conn.query_row(
            "INSERT INTO sync_marks(machine,kind,mark) VALUES(?1,?2,lower(hex(randomblob(16))))
             RETURNING mark",
            [to, kind.key()],
            |row| row.get(0),
        )?)
    }

    /// why: older marks go only once a newer one has come back, since any answer may be lost.
    pub fn knows_mark(
        &self,
        conn: &Connection,
        from: &str,
        kind: Mark,
        mark: &str,
    ) -> Result<bool> {
        let found: Option<i64> = conn
            .query_row(
                "SELECT n FROM sync_marks WHERE machine=?1 AND kind=?2 AND mark=?3",
                [from, kind.key(), mark],
                |row| row.get(0),
            )
            .optional()?;
        let Some(found) = found else {
            return Ok(false);
        };
        conn.execute(
            "DELETE FROM sync_marks WHERE machine=?1 AND kind=?2 AND n<?3",
            params![from, kind.key(), found],
        )?;
        Ok(true)
    }

    pub fn mark(&self, conn: &Connection, kind: Mark) -> Result<String> {
        Ok(text_state(conn, kind.key())?.unwrap_or_default())
    }

    pub fn keep_mark(&self, conn: &Connection, kind: Mark, mark: &str) -> Result<()> {
        set_text_state(conn, kind.key(), mark)
    }
}
