use crate::coordination::orchestrator::nodes::defaults_to_no_project_work;
use crate::db::Database;
use crate::worker::protocol::WorkerTelemetry;
use rusqlite::Connection;

const CHOICE_KEY: &str = "hub_project_work";
const UNDECIDED: &str = "\"undecided\"";
const DECIDED: &str = "\"decided\"";

/// why: a hub moved to another machine must be judged by that machine, not by the one it left.
pub(crate) fn leave_to_new_hub(conn: &Connection) -> Result<(), String> {
    Database::save_setting_value(conn, CHOICE_KEY, UNDECIDED)
}

/// why: only the first start picks for the user, so a later change in Settings is never undone.
pub(crate) fn pick_default(db: &Database, ram_total_gb: f32) -> Result<(), String> {
    let choice = db.with_conn(|conn| Database::setting_value(conn, CHOICE_KEY))?;
    if choice.as_deref() == Some(DECIDED) || ram_total_gb <= 0.0 {
        return Ok(());
    }
    let mut settings = db.get_settings()?;
    let chosen_before = choice.is_none() && settings.local_no_project_work;
    if !chosen_before {
        settings.local_no_project_work = defaults_to_no_project_work(&WorkerTelemetry {
            ram_total_gb,
            ..Default::default()
        });
        db.save_settings(&settings)?;
        eprintln!(
            "[hub] project work is {} on this machine ({ram_total_gb:.0} GB of memory). Change it in Settings, Workers, Hub.",
            if settings.local_no_project_work { "off" } else { "on" }
        );
    }
    db.with_conn(|conn| Database::save_setting_value(conn, CHOICE_KEY, DECIDED))
}

pub(crate) fn ram_total_gb() -> f32 {
    let mut system = sysinfo::System::new();
    system.refresh_memory();
    (system.total_memory() as f64 / (1024.0 * 1024.0 * 1024.0)) as f32
}

#[cfg(test)]
#[path = "project_work_tests.rs"]
mod tests;
