use super::*;

const PI: f32 = 7.6;
const MINI: f32 = 32.0;

fn project_work(db: &Database) -> bool {
    !db.get_settings().unwrap().local_no_project_work
}

fn set_project_work(db: &Database, on: bool) {
    let mut settings = db.get_settings().unwrap();
    settings.local_no_project_work = !on;
    db.save_settings(&settings).unwrap();
}

#[test]
fn a_new_hub_does_project_work_only_when_the_machine_is_big_enough() {
    for (ram, expected) in [(PI, false), (MINI, true)] {
        let db = Database::open_in_memory().unwrap();
        pick_default(&db, ram).unwrap();
        assert_eq!(project_work(&db), expected, "{ram} GB");
    }
}

#[test]
fn a_restart_keeps_what_the_user_changed() {
    let db = Database::open_in_memory().unwrap();
    pick_default(&db, PI).unwrap();
    set_project_work(&db, true);
    pick_default(&db, PI).unwrap();
    assert!(project_work(&db));

    let db = Database::open_in_memory().unwrap();
    pick_default(&db, MINI).unwrap();
    set_project_work(&db, false);
    pick_default(&db, MINI).unwrap();
    assert!(!project_work(&db));
}

#[test]
fn project_work_turned_off_before_the_first_hub_start_stays_off() {
    let db = Database::open_in_memory().unwrap();
    set_project_work(&db, false);
    pick_default(&db, MINI).unwrap();
    assert!(!project_work(&db));
}

#[test]
fn a_moved_hub_is_judged_by_its_new_machine() {
    let db = Database::open_in_memory().unwrap();
    pick_default(&db, PI).unwrap();
    db.with_conn(leave_to_new_hub).unwrap();
    pick_default(&db, MINI).unwrap();
    assert!(project_work(&db));
}

#[test]
fn an_unreadable_memory_size_decides_nothing_yet() {
    let db = Database::open_in_memory().unwrap();
    pick_default(&db, 0.0).unwrap();
    pick_default(&db, PI).unwrap();
    assert!(!project_work(&db));
}
