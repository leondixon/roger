#[cfg(test)]
mod onboarding_completion_checks {
    use super::*;
    use serde_json::{json, Value};

    const STAMP: &str = "2026-12-22T13:00:00+00:00";

    // Goes through JSON, as the HTTP PATCH does, so any field type that meets the contract compiles.
    fn patch(db: &Database, body: Value) {
        db.patch_settings(serde_json::from_value(body).unwrap())
            .unwrap();
    }

    fn settings(db: &Database) -> Value {
        serde_json::to_value(db.get_settings().unwrap()).unwrap()
    }

    #[test]
    fn onboarding_time_is_empty_until_set() {
        let db = Database::open_in_memory().unwrap();
        assert_eq!(settings(&db)["onboarding_completed_at"], json!(""));
    }

    #[test]
    fn onboarding_time_is_saved_through_the_settings_patch_and_trimmed() {
        let db = Database::open_in_memory().unwrap();
        patch(
            &db,
            json!({ "onboarding_completed_at": format!("  {STAMP}\n ") }),
        );
        assert_eq!(settings(&db)["onboarding_completed_at"], json!(STAMP));
    }

    #[test]
    fn other_settings_changes_keep_the_onboarding_time() {
        let db = Database::open_in_memory().unwrap();
        patch(&db, json!({ "onboarding_completed_at": STAMP }));
        patch(&db, json!({ "theme": "light", "user_name": "Ada" }));
        assert_eq!(settings(&db)["onboarding_completed_at"], json!(STAMP));
    }

    #[test]
    fn settings_saved_before_the_field_existed_still_load() {
        let db = Database::open_in_memory().unwrap();
        patch(&db, json!({ "user_name": "Ada" }));
        {
            let conn = db.conn.lock().unwrap();
            let raw: String = conn
                .query_row(
                    "SELECT value_json FROM settings WHERE key = 'app'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            let mut saved: Value = serde_json::from_str(&raw).unwrap();
            saved
                .as_object_mut()
                .unwrap()
                .remove("onboarding_completed_at");
            conn.execute(
                "UPDATE settings SET value_json = ?1 WHERE key = 'app'",
                [saved.to_string()],
            )
            .unwrap();
        }
        let loaded = settings(&db);
        assert_eq!(loaded["user_name"], json!("Ada"));
        assert_eq!(loaded["onboarding_completed_at"], json!(""));
    }
}
