use super::arrivals::{finish_joining, give_way, Arrivals};
use super::link::{Link, LinkError};
use super::wire::{Marks, PullAsk, SyncState};
use super::{arrived, caller, files, hold, take_asks};
use crate::app::ServerState;
use roger_sync::{Applied, Audience, Journal, Mark};
use rusqlite::Connection;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinHandle;

const CHECK_EVERY: Duration = Duration::from_millis(400);
const RETRY: [u64; 5] = [1, 2, 5, 15, 30];
pub const PAGE_ROWS: usize = 400;
pub const PAGE_BYTES: usize = 6 * 1024 * 1024;

pub fn start(state: &ServerState, link: Link) -> Vec<JoinHandle<()>> {
    // why: until everything at the hub has arrived, numbers and projects here may still have to move.
    let caught_up = Arc::new(AtomicBool::new(false));
    vec![
        tokio::spawn(keep_pulling(state.clone(), link.clone(), caught_up.clone())),
        tokio::spawn(keep_pushing(state.clone(), link, caught_up)),
        tokio::spawn(super::workers::keep_syncing_workers(state.clone())),
    ]
}

async fn keep_pulling(state: ServerState, link: Link, caught_up: Arc<AtomicBool>) {
    let mut failures = 0;
    loop {
        match pull_once(&state, &link, caught_up.load(Ordering::SeqCst)).await {
            Ok(more) => {
                failures = 0;
                if !more {
                    caught_up.store(true, Ordering::SeqCst);
                    state.sync.set_state(SyncState::UpToDate, None);
                }
            }
            Err(error) => {
                caught_up.store(false, Ordering::SeqCst);
                state.sync.failed(&error);
                let wait = RETRY[failures.min(RETRY.len() - 1)];
                failures += 1;
                tokio::select! {
                    () = tokio::time::sleep(Duration::from_secs(wait)) => {}
                    () = state.sync.nudged.notified() => {
                        tokio::time::sleep(Duration::from_millis(250)).await;
                    }
                }
            }
        }
    }
}

fn internal(error: String) -> LinkError {
    LinkError::Refused(error)
}

fn marks(journal: &Journal, conn: &Connection) -> roger_sync::Result<Marks> {
    Ok(Marks {
        pull: journal.mark(conn, Mark::Pull)?,
        push: journal.mark(conn, Mark::Push)?,
    })
}

/// why: everything is sent and fetched again, because nobody knows what the hub has lost.
fn start_over(state: &ServerState, journal: &Journal) -> Result<(), LinkError> {
    state.sync.forget_shared_files();
    state
        .db
        .with_conn(|conn| {
            journal
                .follow_hub(conn, "")
                .map(|_| ())
                .map_err(|e| e.to_string())
        })
        .map_err(internal)
}

/// why: the wait happens outside the lock, so changes made here still go out during it.
async fn pull_once(state: &ServerState, link: &Link, wait: bool) -> Result<bool, LinkError> {
    let journal = state.sync.journal().map_err(internal)?;
    let (since, marks) = state
        .db
        .with_conn(|conn| {
            let read = || Ok((journal.pulled(conn)?, marks(&journal, conn)?));
            read().map_err(|e: roger_sync::SyncError| e.to_string())
        })
        .map_err(internal)?;
    let ask = PullAsk {
        caller: caller(state, &journal).map_err(internal)?,
        since,
        marks: marks.clone(),
        asks_seen: hold(&state.sync.asks).mark(),
        repo_updates_since: state.sync.repo_updates_seen(),
        wait,
    };
    let reply = link.pull(&ask).await?;

    let _step = state.sync.exchanging.lock().await;
    if reply.lost_track {
        let now = state
            .db
            .with_conn(|conn| self::marks(&journal, conn).map_err(|e| e.to_string()))
            .map_err(internal)?;
        // why: a push during the wait can make the marks sent with this question out of date.
        if now == ask.marks {
            start_over(state, &journal)?;
        }
        return Ok(true);
    }
    // why: a push during the wait can send this Mac back to the start, and then the page is stale.
    if state
        .db
        .with_conn(|conn| journal.pulled(conn).map_err(|e| e.to_string()))
        .map_err(internal)?
        != ask.since
    {
        return Ok(true);
    }
    hold(&state.sync.status).hub_name = Some(reply.hub_name.clone());
    *hold(&state.sync.hub_id) = Some(reply.hub.clone());
    *hold(&state.sync.seen) = reply
        .machines
        .into_iter()
        .map(|mut machine| {
            machine.this = machine.id == journal.machine();
            (machine.id.clone(), machine)
        })
        .collect();
    let is_new_hub = state
        .db
        .with_conn(|conn| {
            journal
                .follow_hub(conn, &reply.hub)
                .map_err(|e| e.to_string())
        })
        .map_err(internal)?;
    if is_new_hub {
        state.sync.forget_shared_files();
        if ask.since != 0 {
            return Ok(true);
        }
    }
    // why: files first, so nothing on screen or in a prompt points at one that is missing.
    if let Err(error) =
        files::fetch(state, link, files::named_in_changes(&reply.page.changes)).await
    {
        if matches!(error, LinkError::Unreachable(_)) {
            return Err(error);
        }
        eprintln!("[sync] could not fetch a file: {}", error.text());
    }
    let applied: Applied = state
        .db
        .with_conn(|conn| {
            journal
                .in_transaction(conn, || {
                    let applied =
                        journal.apply_from_hub(conn, &reply.hub, &reply.page, &Arrivals)?;
                    journal.keep_mark(conn, Mark::Pull, &reply.mark)?;
                    finish_joining(conn, true)?;
                    Ok(applied)
                })
                .map_err(|e| e.to_string())
        })
        .map_err(internal)?;
    take_asks(state, reply.asks);
    state.sync.set_repo_updates_seen(reply.repo_updates_seq);
    if !reply.repo_updates.is_empty() {
        for signal in reply.repo_updates {
            let st = state.clone();
            tokio::spawn(async move {
                let has_local_dir = st
                    .db
                    .get_project(&signal.project_id)
                    .ok()
                    .flatten()
                    .is_some_and(|p| {
                        let path = p.path.trim();
                        !path.is_empty() && std::path::Path::new(path).is_dir()
                    });
                if !has_local_dir {
                    return;
                }
                if let Err(err) =
                    crate::coordination::orchestrator::origin_sync::sync_project_origin_for_branch(
                        &st,
                        &signal.project_id,
                        Some(&signal.base_branch),
                    )
                    .await
                {
                    eprintln!(
                        "[sync] member origin sync for {} failed: {err}",
                        signal.project_id
                    );
                }
            });
        }
    }
    if !applied.changes.is_empty() || !applied.kept.is_empty() {
        arrived(state, &applied).await.map_err(internal)?;
    }
    Ok(reply.page.more || reply.page.restart)
}

async fn keep_pushing(state: ServerState, link: Link, caught_up: Arc<AtomicBool>) {
    let mut failures = 0;
    loop {
        tokio::select! {
            () = tokio::time::sleep(CHECK_EVERY) => {}
            () = state.sync.nudged.notified() => {}
        }
        if !caught_up.load(Ordering::SeqCst) {
            continue;
        }
        match push_once(&state, &link).await {
            Ok(refused) => {
                failures = if refused { failures + 1 } else { 0 };
                if refused {
                    let wait = RETRY[failures.min(RETRY.len()) - 1];
                    tokio::time::sleep(Duration::from_secs(wait)).await;
                }
            }
            Err(error) => {
                caught_up.store(false, Ordering::SeqCst);
                state.sync.failed(&error);
            }
        }
    }
}

/// why: returns whether anything was refused, so the next try waits for the hub's version to arrive.
async fn push_once(state: &ServerState, link: &Link) -> Result<bool, LinkError> {
    let journal = state.sync.journal().map_err(internal)?;
    let _step = state.sync.exchanging.lock().await;
    let (page, pulled, marks) = state
        .db
        .with_conn(|conn| {
            let read = || -> roger_sync::Result<_> {
                if journal.waiting(conn)? == 0 {
                    return Ok(None);
                }
                let after = journal.pushed(conn)?;
                let page =
                    journal.changes_since(conn, Audience::Hub, after, PAGE_ROWS, PAGE_BYTES)?;
                Ok(Some((page, journal.pulled(conn)?, marks(&journal, conn)?)))
            };
            read().map_err(|e| e.to_string())
        })
        .map_err(internal)?
        .unwrap_or_default();
    if page.changes.is_empty() {
        return Ok(false);
    }
    files::send(state, link, files::named_in_changes(&page.changes)).await?;
    let reply = link
        .push(
            caller(state, &journal).map_err(internal)?,
            pulled,
            marks,
            page.changes.clone(),
        )
        .await?;
    if reply.lost_track {
        start_over(state, &journal)?;
        return Err(LinkError::Unreachable(
            "The hub was restored from a backup.".to_string(),
        ));
    }
    state
        .db
        .with_conn(|conn| {
            journal
                .in_transaction(conn, || {
                    journal.sent(conn, &page, &reply.refusals)?;
                    journal.keep_mark(conn, Mark::Push, &reply.mark)?;
                    give_way(&journal, conn, &reply.refusals)
                })
                .map_err(|e| e.to_string())
        })
        .map_err(internal)?;
    for refused in &reply.refusals {
        eprintln!(
            "[sync] the hub refused {} {}: {:?} {}",
            refused.table, refused.id, refused.reason, refused.detail
        );
    }
    Ok(!reply.refusals.is_empty())
}
