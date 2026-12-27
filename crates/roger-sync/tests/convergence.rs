#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use roger_sync::{
    Audience, Catalog, Change, Home, Hooks, Journal, Mark, RefusalReason, Result, Table,
};
use rusqlite::{params, Connection};

const CATALOG: Catalog = Catalog {
    tables: &[
        Table {
            name: "projects",
            key: &["id"],
            home: Home::Shared,
            local: &[("path", "''")],
        },
        Table {
            name: "threads",
            key: &["id"],
            home: Home::Column("home"),
            local: &[("folder", "NULL")],
        },
        Table {
            name: "messages",
            key: &["id"],
            home: Home::Parent {
                table: "threads",
                column: "thread_id",
            },
            local: &[],
        },
        Table {
            name: "replies",
            key: &["message_id", "n"],
            home: Home::Parent {
                table: "messages",
                column: "message_id",
            },
            local: &[],
        },
    ],
};

struct Machine {
    name: &'static str,
    conn: Connection,
    journal: Journal,
    keep: Keep,
}

struct Keep(Vec<String>);

impl Hooks for Keep {
    fn make_room(&self, conn: &Connection, change: &Change) -> Result<()> {
        if let Some(number) = change.row.as_ref().and_then(|row| row.get("number")) {
            conn.execute(
                "UPDATE threads SET number=(SELECT max(max(number),?1) FROM threads)+1 WHERE number=?1 AND id<>?2",
                params![number.as_i64(), change.id],
            )?;
        }
        Ok(())
    }

    fn keep_deleted(&self, _: &Connection, change: &Change) -> Result<bool> {
        Ok(self.0.contains(&change.id))
    }
}

fn machine(name: &'static str) -> Machine {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "PRAGMA foreign_keys=ON;
         CREATE TABLE projects(id TEXT PRIMARY KEY, name TEXT, color TEXT, updated_at TEXT, path TEXT NOT NULL);
         CREATE TABLE threads(id TEXT PRIMARY KEY, home TEXT, title TEXT, number INTEGER UNIQUE, folder TEXT, score REAL);
         CREATE TABLE messages(id TEXT PRIMARY KEY, thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE, body TEXT);
         CREATE TABLE replies(message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE, n INTEGER, body TEXT, PRIMARY KEY(message_id,n));",
    )
    .unwrap();
    let journal = Journal::install(&conn, CATALOG, name).unwrap();
    Machine {
        name,
        conn,
        journal,
        keep: Keep(Vec::new()),
    }
}

impl Machine {
    fn run(&self, sql: &str) {
        self.conn.execute(sql, []).unwrap();
    }

    fn text(&self, sql: &str) -> String {
        self.conn
            .prepare(sql)
            .unwrap()
            .query_map([], |row| row.get::<_, Option<String>>(0))
            .unwrap()
            .map(|value| value.unwrap().unwrap_or_default())
            .collect::<Vec<_>>()
            .join(",")
    }

    fn everything(&self) -> String {
        [
            "SELECT 'P '||id||'|'||name||'|'||color||'|'||updated_at FROM projects ORDER BY id".to_string(),
            format!("SELECT 'T '||id||'|'||COALESCE(home,'{}')||'|'||title||'|'||number||'|'||COALESCE(score,'') FROM threads ORDER BY id", self.name),
            "SELECT 'M '||id||'|'||thread_id||'|'||body FROM messages ORDER BY id".to_string(),
            "SELECT 'R '||message_id||'|'||n||'|'||body FROM replies ORDER BY message_id,n".to_string(),
        ]
        .iter()
        .map(|sql| self.text(sql))
        .collect::<Vec<_>>()
        .join("\n")
    }

    fn sound(&self) {
        assert_eq!(
            self.text("SELECT 'broken '||\"table\" FROM pragma_foreign_key_check"),
            ""
        );
        assert_eq!(
            self.text("SELECT 'muted' FROM sync_state WHERE key='muted' AND value<>0"),
            ""
        );
    }
}

fn pull(from: &Machine, to: &mut Machine, rows: usize) {
    to.journal.follow_hub(&to.conn, from.name).unwrap();
    loop {
        let after = to.journal.pulled(&to.conn).unwrap();
        let page = from
            .journal
            .changes_since(&from.conn, Audience::Machine(to.name), after, rows, 200)
            .unwrap();
        let more = page.more || page.restart;
        to.journal
            .apply_from_hub(&to.conn, from.name, &page, &to.keep)
            .unwrap();
        to.sound();
        if !more {
            break;
        }
    }
}

fn push(from: &mut Machine, to: &Machine, rows: usize, answer_lost: bool) -> usize {
    let mut refused = 0;
    loop {
        let after = from.journal.pushed(&from.conn).unwrap();
        let page = from
            .journal
            .changes_since(&from.conn, Audience::Hub, after, rows, 200)
            .unwrap();
        let pulled = from.journal.pulled(&from.conn).unwrap();
        let refusals = to
            .journal
            .accept(&to.conn, from.name, pulled, &page.changes, &to.keep)
            .unwrap()
            .refusals;
        to.sound();
        if answer_lost {
            return refusals.len();
        }
        assert!(
            refusals.iter().all(|r| r.reason != RefusalReason::NotYours),
            "{refusals:?}"
        );
        from.journal.sent(&from.conn, &page, &refusals).unwrap();
        refused += refusals.len();
        if !page.more {
            return refused;
        }
    }
}

fn meet(machine: &mut Machine, hub: &Machine) {
    for _ in 0..10 {
        pull(hub, machine, 3);
        if push(machine, hub, 3, false) == 0 && machine.journal.waiting(&machine.conn).unwrap() == 0
        {
            return;
        }
    }
    panic!("{} never settled", machine.name);
}

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % sides
    }
}

fn act(machine: &Machine, dice: &mut Dice, step: usize) {
    let own = "home IS NULL";
    let conn = &machine.conn;
    let pick = |sql: &str, dice: &mut Dice| -> Option<String> {
        let ids: Vec<String> = conn
            .prepare(sql)
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        (!ids.is_empty()).then(|| ids[dice.roll(ids.len() as u64) as usize].clone())
    };
    let thread = pick(
        &format!("SELECT id FROM threads WHERE {own} ORDER BY id"),
        dice,
    );
    let message = pick(
        &format!("SELECT m.id FROM messages m JOIN threads t ON t.id=thread_id WHERE {own} ORDER BY m.id"),
        dice,
    );
    let project = pick("SELECT id FROM projects ORDER BY id", dice);
    let tag = format!("{}-{step}", machine.name);
    match (dice.roll(12), thread, message, project) {
        (0, ..) => {
            conn.execute(
                "INSERT INTO projects VALUES(?1,?1,'red',?2,'/here')",
                params![tag, format!("{step:06}")],
            )
            .unwrap();
        }
        (1 | 2, ..) => {
            conn.execute(
                "INSERT INTO threads(id,title,number,folder,score) VALUES(?1,?1,(SELECT COALESCE(max(number),0)+1 FROM threads),'/wt',?2)",
                params![tag, step as f64 / 4.0],
            )
            .unwrap();
        }
        (3..=5, Some(thread), ..) => {
            conn.execute("INSERT INTO messages VALUES(?1,?2,'hi')", [&tag, &thread])
                .unwrap();
        }
        (6, Some(thread), ..) => {
            conn.execute("UPDATE threads SET title=?1 WHERE id=?2", [&tag, &thread])
                .unwrap();
        }
        (7, _, Some(message), _) => {
            conn.execute(
                "INSERT INTO replies VALUES(?1,(SELECT COALESCE(max(n),0)+1 FROM replies WHERE message_id=?1),?2)",
                [&message, &tag],
            )
            .unwrap();
        }
        (8, _, Some(message), _) => {
            conn.execute(
                "UPDATE messages SET body=body||?1 WHERE id=?2",
                [&tag, &message],
            )
            .unwrap();
        }
        (9, _, Some(message), _) => {
            conn.execute("DELETE FROM messages WHERE id=?1", [&message])
                .unwrap();
        }
        (10, Some(thread), ..) if dice.roll(3) == 0 => {
            conn.execute("DELETE FROM threads WHERE id=?1", [&thread])
                .unwrap();
        }
        (11, _, _, Some(project)) => {
            let column = ["name", "color"][dice.roll(2) as usize];
            conn.execute(
                &format!("UPDATE projects SET {column}=?1, updated_at=?2 WHERE id=?3"),
                params![tag, format!("{step:06}"), project],
            )
            .unwrap();
        }
        _ => {}
    }
}

#[test]
fn machines_that_work_apart_end_up_the_same() {
    for seed in 1..=150_u64 {
        let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let hub = machine("mini");
        let mut macs = [machine("book"), machine("tower")];
        for step in 0..120 {
            match dice.roll(3) {
                0 => act(&hub, &mut dice, step),
                n => act(&macs[n as usize - 1], &mut dice, step),
            }
            let who = &mut macs[dice.roll(2) as usize];
            match dice.roll(14) {
                0 => meet(who, &hub),
                1 => pull(&hub, who, 2),
                2 => {
                    pull(&hub, who, 5);
                    push(who, &hub, 2, true);
                }
                3 => {
                    who.journal = Journal::install(&who.conn, CATALOG, who.name).unwrap();
                }
                _ => {}
            }
        }
        for _ in 0..3 {
            for mac in &mut macs {
                meet(mac, &hub);
            }
        }
        let expected = hub.everything();
        for mac in &macs {
            assert_eq!(mac.everything(), expected, "seed {seed}, {}", mac.name);
            assert_eq!(
                mac.text("SELECT path FROM projects WHERE id LIKE '%mini%' AND path<>''"),
                ""
            );
        }
    }
}

#[test]
fn a_thread_deleted_at_home_is_kept_where_it_has_waiting_changes() {
    let hub = machine("mini");
    let mut book = machine("book");
    hub.run("INSERT INTO threads(id,title,number) VALUES('t','plan',1)");
    for n in 0..9 {
        hub.run(&format!("INSERT INTO messages VALUES('m{n}','t','hello')"));
    }
    hub.run("INSERT INTO replies VALUES('m1',1,'yes')");
    meet(&mut book, &hub);
    hub.run("DELETE FROM threads WHERE id='t'");
    book.keep.0.push("t".into());
    meet(&mut book, &hub);
    assert_eq!(
        book.text("SELECT COALESCE(home,'mine') FROM threads"),
        "mine"
    );
    assert_eq!(hub.text("SELECT home FROM threads"), "book");
    assert_eq!(hub.text("SELECT body FROM replies"), "yes");
    assert_eq!(hub.text("SELECT 'x' FROM messages").matches('x').count(), 9);
}

#[test]
fn a_message_removed_at_home_goes_even_while_changes_wait() {
    let hub = machine("mini");
    let mut book = machine("book");
    hub.run("INSERT INTO threads(id,title,number) VALUES('t','plan',1)");
    hub.run("INSERT INTO messages VALUES('m','t','hello')");
    meet(&mut book, &hub);
    book.keep.0.push("t".into());
    hub.run("DELETE FROM messages");
    meet(&mut book, &hub);
    assert_eq!(book.text("SELECT id FROM messages"), "");
}

#[test]
fn a_machine_cannot_change_a_thread_that_lives_elsewhere() {
    let hub = machine("mini");
    let mut book = machine("book");
    hub.run("INSERT INTO threads(id,title,number) VALUES('t','plan',1)");
    meet(&mut book, &hub);
    book.run("UPDATE threads SET title='mine now'");
    assert_eq!(book.journal.waiting(&book.conn).unwrap(), 0);
    let mut row = serde_json::Map::new();
    row.insert("id".into(), "t".into());
    row.insert("home".into(), "book".into());
    row.insert("title".into(), "stolen".into());
    let change = Change {
        table: "threads".into(),
        id: "t".into(),
        home: "book".into(),
        row: Some(row.clone()),
    };
    let refused = hub
        .journal
        .accept(
            &hub.conn,
            "book",
            99,
            std::slice::from_ref(&change),
            &hub.keep,
        )
        .unwrap()
        .refusals;
    assert_eq!(refused[0].reason, RefusalReason::NotYours);
    assert_eq!(hub.text("SELECT title FROM threads"), "plan");
    row.insert("title=1; DROP TABLE threads; --".into(), "x".into());
    row.insert("id".into(), "new".into());
    let odd = Change {
        id: "new".into(),
        row: Some(row.clone()),
        ..change
    };
    assert!(hub
        .journal
        .accept(&hub.conn, "book", 99, &[odd], &hub.keep)
        .is_err());
    row.remove("title=1; DROP TABLE threads; --");
    row.insert("id".into(), "t".into());
    let disguised = Change {
        table: "threads".into(),
        id: "new".into(),
        home: "book".into(),
        row: Some(row),
    };
    let refused = hub
        .journal
        .accept(&hub.conn, "book", 99, &[disguised], &hub.keep)
        .unwrap()
        .refusals;
    assert_eq!(refused[0].reason, RefusalReason::NotYours);
    assert_eq!(hub.text("SELECT title FROM threads"), "plan");
}

#[test]
fn a_machine_away_for_too_long_starts_over() {
    let hub = machine("mini");
    let mut book = machine("book");
    hub.run("INSERT INTO threads(id,title,number) VALUES('gone','a',1),('kept','b',2)");
    book.run("INSERT INTO threads(id,title,number) VALUES('own','c',7)");
    meet(&mut book, &hub);
    hub.run("DELETE FROM threads WHERE id='gone'");
    hub.run("INSERT INTO threads(id,title,number) VALUES('later','d',9)");
    assert_eq!(
        hub.journal
            .forget_deleted_before(&hub.conn, "9999")
            .unwrap(),
        1
    );
    meet(&mut book, &hub);
    assert_eq!(
        book.text("SELECT id FROM threads ORDER BY id"),
        "kept,later,own"
    );
}

#[test]
fn a_copied_database_keeps_threads_with_the_machine_they_came_from() {
    let book = machine("book");
    book.run("INSERT INTO threads(id,title,number) VALUES('t','plan',1)");
    let hub = Machine {
        name: "mini",
        journal: Journal::install(&book.conn, CATALOG, "mini").unwrap(),
        conn: book.conn,
        keep: Keep(Vec::new()),
    };
    assert_eq!(hub.text("SELECT home FROM threads"), "book");
}

#[test]
fn edits_to_a_shared_project_from_every_machine_are_kept() {
    let hub = machine("mini");
    let (mut book, mut tower) = (machine("book"), machine("tower"));
    hub.run("INSERT INTO projects VALUES('p','old','red','1','/hub')");
    meet(&mut book, &hub);
    meet(&mut tower, &hub);
    pull(&hub, &mut book, 9);
    tower.run("UPDATE projects SET name='new', updated_at='2', path='/tower'");
    meet(&mut tower, &hub);
    book.run("UPDATE projects SET color='blue', updated_at='3'");
    assert_eq!(
        push(&mut book, &hub, 9, false),
        1,
        "the hub has a newer row"
    );
    assert_eq!(hub.text("SELECT name||color FROM projects"), "newred");
    for _ in 0..2 {
        meet(&mut book, &hub);
        meet(&mut tower, &hub);
    }
    for machine in [&hub, &book, &tower] {
        assert_eq!(machine.text("SELECT name||color FROM projects"), "newblue");
    }
    assert_eq!(hub.text("SELECT path FROM projects"), "/hub");
    assert_eq!(tower.text("SELECT path FROM projects"), "/tower");
}

#[test]
fn a_shared_edit_survives_a_change_that_arrives_before_it_is_sent() {
    let hub = machine("mini");
    let mut book = machine("book");
    hub.run("INSERT INTO projects VALUES('p','old','red','1','')");
    meet(&mut book, &hub);
    book.run("UPDATE projects SET name='mine', updated_at='2'");
    hub.run("UPDATE projects SET color='blue', updated_at='3'");
    meet(&mut book, &hub);
    assert_eq!(book.text("SELECT name||color FROM projects"), "mineblue");
    assert_eq!(hub.text("SELECT name||color FROM projects"), "mineblue");
}

#[test]
fn the_hub_never_passes_on_its_own_writes_to_a_thread_that_lives_elsewhere() {
    let hub = machine("mini");
    let (mut book, mut tower) = (machine("book"), machine("tower"));
    book.run("INSERT INTO threads(id,title,number) VALUES('t','plan',1)");
    meet(&mut book, &hub);
    hub.run("INSERT INTO messages VALUES('stray','t','not from book')");
    hub.run("UPDATE threads SET title='not from book'");
    meet(&mut tower, &hub);
    assert_eq!(tower.text("SELECT id FROM messages"), "");
    assert_eq!(hub.journal.waiting(&hub.conn).unwrap(), 0);
}

#[test]
fn a_deletion_made_while_away_reaches_the_hub_however_late() {
    let hub = machine("mini");
    let mut book = machine("book");
    book.run("INSERT INTO threads(id,title,number) VALUES('t','plan',1)");
    meet(&mut book, &hub);
    book.run("DELETE FROM threads WHERE id='t'");
    book.journal
        .forget_deleted_before(&book.conn, "9999")
        .unwrap();
    meet(&mut book, &hub);
    assert_eq!(hub.text("SELECT id FROM threads"), "");
    book.journal
        .forget_deleted_before(&book.conn, "9999")
        .unwrap();
    assert_eq!(book.text("SELECT row_id FROM sync_rows"), "");
}

#[test]
fn starting_over_keeps_a_deleted_thread_with_waiting_changes() {
    let hub = machine("mini");
    let mut book = machine("book");
    hub.run("INSERT INTO threads(id,title,number) VALUES('t','plan',1)");
    hub.run("INSERT INTO messages VALUES('m','t','hello')");
    meet(&mut book, &hub);
    hub.run("DELETE FROM threads WHERE id='t'");
    hub.run("INSERT INTO threads(id,title,number) VALUES('later','d',9)");
    hub.journal
        .forget_deleted_before(&hub.conn, "9999")
        .unwrap();
    book.keep.0.push("t".into());
    meet(&mut book, &hub);
    assert_eq!(hub.text("SELECT id FROM threads ORDER BY id"), "later,t");
    assert_eq!(hub.text("SELECT body FROM messages"), "hello");
    assert_eq!(hub.everything(), book.everything());
}

#[test]
fn the_hub_keeps_a_thread_its_home_deleted_when_something_waits_for_it() {
    let mut hub = machine("mini");
    let mut book = machine("book");
    book.run("INSERT INTO threads(id,title,number) VALUES('t','plan',1)");
    book.run("INSERT INTO messages VALUES('m','t','hello')");
    meet(&mut book, &hub);
    book.run("DELETE FROM threads WHERE id='t'");
    hub.keep.0.push("t".into());
    push(&mut book, &hub, 9, false);
    meet(&mut book, &hub);
    assert_eq!(
        hub.text("SELECT COALESCE(home,'here') FROM threads"),
        "here"
    );
    assert_eq!(book.text("SELECT home FROM threads"), "mini");
    assert_eq!(book.text("SELECT body FROM messages"), "hello");
}

#[test]
fn the_second_mac_to_keep_a_deleted_thread_takes_the_first_ones_version() {
    let hub = machine("mini");
    let (mut book, mut tower) = (machine("book"), machine("tower"));
    hub.run("INSERT INTO threads(id,title,number) VALUES('t','plan',1)");
    hub.run("INSERT INTO messages VALUES('m','t','hello')");
    meet(&mut book, &hub);
    meet(&mut tower, &hub);
    hub.run("DELETE FROM threads WHERE id='t'");
    book.keep.0.push("t".into());
    tower.keep.0.push("t".into());
    pull(&hub, &mut book, 9);
    pull(&hub, &mut tower, 9);
    push(&mut book, &hub, 9, false);
    let page = tower
        .journal
        .changes_since(&tower.conn, Audience::Hub, 0, 9, 1000)
        .unwrap();
    let refusals = hub
        .journal
        .accept(&hub.conn, "tower", 0, &page.changes, &hub.keep)
        .unwrap()
        .refusals;
    assert!(refusals
        .iter()
        .any(|r| r.id == "t" && r.reason == RefusalReason::NotYours));
    tower.journal.sent(&tower.conn, &page, &refusals).unwrap();
    tower.journal.give_up(&tower.conn, "threads", "t").unwrap();
    tower.keep.0.clear();
    meet(&mut tower, &hub);
    assert_eq!(tower.text("SELECT home FROM threads"), "book");
    assert_eq!(hub.everything(), tower.everything());
}

#[test]
fn a_restored_hub_does_not_know_what_it_handed_out_later() {
    let hub = machine("mini");
    let issue = |kind| hub.journal.issue_mark(&hub.conn, "book", kind).unwrap();
    let knows = |conn: &Connection, kind, mark: &str| {
        hub.journal.knows_mark(conn, "book", kind, mark).unwrap()
    };
    let (first, lost) = (issue(Mark::Pull), issue(Mark::Pull));
    assert!(knows(&hub.conn, Mark::Pull, &first));
    assert!(knows(&hub.conn, Mark::Pull, &lost));
    assert!(!knows(&hub.conn, Mark::Pull, &first));
    assert!(!knows(&hub.conn, Mark::Push, &lost));

    let mut backup = Connection::open_in_memory().unwrap();
    rusqlite::backup::Backup::new(&hub.conn, &mut backup)
        .unwrap()
        .run_to_completion(1000, std::time::Duration::ZERO, None)
        .unwrap();
    let later = issue(Mark::Pull);
    assert!(knows(&backup, Mark::Pull, &lost));
    assert!(!knows(&backup, Mark::Pull, &later));
}
