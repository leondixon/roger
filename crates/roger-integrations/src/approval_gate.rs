use roger_backend_models::events::{CoreEvent, CoreEventPublisher};
use roger_backend_models::models::{ApprovalDecisionReq, ApprovalRequestRecord};
use roger_db::Database;
use chrono::Utc;
use serde_json::Value;
use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::sync::oneshot;
use uuid::Uuid;

tokio::task_local! {
    static CALLER: Caller;
}

/// why: a caller on another machine can go away while its call runs here.
#[derive(Clone, Default)]
pub struct Caller {
    gone: Arc<AtomicBool>,
}

impl Caller {
    pub async fn run<F: Future>(&self, work: F) -> F::Output {
        CALLER.scope(self.clone(), work).await
    }

    fn is(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.gone, &other.gone)
    }
}

struct PendingApproval {
    record: ApprovalRequestRecord,
    caller: Option<Caller>,
    tx: oneshot::Sender<ApprovalDecisionReq>,
}

const TURBO_REFUSAL: &str = "This thread runs in Turbo with no one to approve it, so it cannot post to Slack, change Linear or open direct messages. Do not try again another way: carry on, and put what should be said in your summary.";

#[derive(Debug, Clone)]
pub enum ApprovalOutcome {
    Approved {
        edited: bool,
        payload: Value,
    },
    Rejected {
        reason: Option<String>,
    },
}

type RefusalCheck = fn(&Database, &str) -> Result<bool, String>;

#[derive(Clone, Default)]
pub struct ApprovalGate {
    pending: Arc<Mutex<HashMap<String, PendingApproval>>>,
    refuses_outside_actions: Option<RefusalCheck>,
}

/// Closes out a request whose caller went away, so no Card is left that would approve nothing.
struct CancelOnDrop<'a> {
    gate: &'a ApprovalGate,
    db: &'a Database,
    events: &'a dyn CoreEventPublisher,
    record: Option<ApprovalRequestRecord>,
}

impl Drop for CancelOnDrop<'_> {
    fn drop(&mut self) {
        let Some(mut record) = self.record.take() else {
            return;
        };
        self.gate.lock_pending().remove(&record.id);
        record.status = "rejected".to_string();
        record.reason = Some("Request cancelled".to_string());
        record.resolved_at = Some(Utc::now().to_rfc3339());
        let _ = self.db.upsert_approval_record(&record);
        self.events.publish_core(CoreEvent::ApprovalResolved(record));
    }
}

impl ApprovalGate {
    #[cfg(test)]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_refusal_check(check: RefusalCheck) -> Self {
        Self {
            pending: Arc::new(Mutex::new(HashMap::new())),
            refuses_outside_actions: Some(check),
        }
    }

    // A `std` mutex so that `CancelOnDrop` can clean up synchronously.
    fn lock_pending(&self) -> MutexGuard<'_, HashMap<String, PendingApproval>> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub async fn list_pending(&self) -> Vec<ApprovalRequestRecord> {
        let guard = self.lock_pending();
        let mut list: Vec<ApprovalRequestRecord> =
            guard.values().map(|p| p.record.clone()).collect();
        list.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        list
    }

    /// why: only unanswered requests are closed; an approved action must run to its end.
    pub fn withdraw(&self, caller: &Caller, reason: &str) {
        let mut pending = self.lock_pending();
        caller.gone.store(true, Ordering::SeqCst);
        let unanswered = pending.extract_if(|_, entry| {
            entry.caller.as_ref().is_some_and(|by| by.is(caller))
        });
        for (_, entry) in unanswered {
            let _ = entry.tx.send(ApprovalDecisionReq {
                decision: "reject".to_string(),
                edited_payload: None,
                reason: Some(reason.to_string()),
            });
        }
    }

    pub async fn resolve(
        &self,
        id: &str,
        decision: ApprovalDecisionReq,
    ) -> Result<ApprovalRequestRecord, String> {
        let norm = decision.decision.trim().to_ascii_lowercase();
        if norm != "approve" && norm != "reject" {
            return Err("decision must be 'approve' or 'reject'".to_string());
        }

        let pending = self.lock_pending().remove(id);

        let Some(entry) = pending else {
            return Err(format!("No pending approval request found for id '{id}'"));
        };

        let mut updated = entry.record.clone();
        let now = Utc::now().to_rfc3339();
        if norm == "approve" {
            if let Some(ref edited) = decision.edited_payload {
                updated.payload = edited.clone();
            }
            updated.status = "approved".to_string();
        } else {
            updated.status = "rejected".to_string();
            updated.reason = decision.reason.clone();
        }
        updated.resolved_at = Some(now);

        let _ = entry.tx.send(ApprovalDecisionReq {
            decision: norm,
            edited_payload: decision.edited_payload,
            reason: decision.reason,
        });

        Ok(updated)
    }

    #[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
    pub async fn request_approval(
        &self,
        db: &Database,
        events: &dyn CoreEventPublisher,
        chat_id: Option<String>,
        source: &str,
        action: &str,
        summary: String,
        payload: Value,
    ) -> Result<ApprovalOutcome, String> {
        if let (Some(chat_id), Some(check)) = (chat_id.as_deref(), self.refuses_outside_actions) {
            if check(db, chat_id)? {
                return Ok(ApprovalOutcome::Rejected {
                    reason: Some(TURBO_REFUSAL.to_string()),
                });
            }
        }
        let caller = CALLER.try_with(Clone::clone).ok();
        let id = format!("appr-{}", Uuid::new_v4());
        let now = Utc::now().to_rfc3339();
        let mut record = ApprovalRequestRecord {
            id: id.clone(),
            chat_id,
            source: source.to_string(),
            action: action.to_string(),
            summary,
            payload: payload.clone(),
            status: "pending".to_string(),
            reason: None,
            created_at: now,
            resolved_at: None,
        };

        let (tx, rx) = oneshot::channel::<ApprovalDecisionReq>();
        {
            let mut pending = self.lock_pending();
            if caller.as_ref().is_some_and(|by| by.gone.load(Ordering::SeqCst)) {
                return Ok(ApprovalOutcome::Rejected {
                    reason: Some("The caller is gone".to_string()),
                });
            }
            pending.insert(
                id,
                PendingApproval {
                    record: record.clone(),
                    caller,
                    tx,
                },
            );
        }
        let _ = db.upsert_approval_record(&record);
        let mut cancel_guard = CancelOnDrop {
            gate: self,
            db,
            events,
            record: Some(record.clone()),
        };

        events.publish_core(CoreEvent::ApprovalRequested(record.clone()));

        // No deadline: the request waits for the user, or for the caller to drop it.
        let received = rx.await;
        cancel_guard.record = None;
        let decision = received.unwrap_or_else(|_| ApprovalDecisionReq {
            decision: "reject".to_string(),
            edited_payload: None,
            reason: Some("Approval channel closed".to_string()),
        });

        record.resolved_at = Some(Utc::now().to_rfc3339());
        let outcome = if decision.decision == "approve" {
            let edited = decision.edited_payload.is_some();
            let final_payload = decision.edited_payload.unwrap_or(payload);
            record.payload = final_payload.clone();
            record.status = "approved".to_string();
            ApprovalOutcome::Approved {
                edited,
                payload: final_payload,
            }
        } else {
            record.status = "rejected".to_string();
            record.reason = decision.reason.clone();
            ApprovalOutcome::Rejected {
                reason: decision.reason,
            }
        };
        let _ = db.upsert_approval_record(&record);
        events.publish_core(CoreEvent::ApprovalResolved(record));
        Ok(outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_backend_models::events::CoreEventHub;
    use serde_json::json;
    use std::time::Duration;

    #[tokio::test]
    async fn test_approval_gate_approve_with_edit_and_reject() {
        let db = Database::open_in_memory().unwrap();
        let events = CoreEventHub::new();
        let gate = ApprovalGate::new();

        // 1. Approve with edited payload
        let gate_clone = gate.clone();
        let db_clone = db.clone();
        let events_clone = events.clone();
        let handle = tokio::spawn(async move {
            gate_clone
                .request_approval(
                    &db_clone,
                    &events_clone,
                    Some("chat-1".into()),
                    "slack",
                    "slack.post",
                    "Post to #engineering".into(),
                    json!({ "channel": "C01-ENG", "text": "original" }),
                )
                .await
                .unwrap()
        });

        tokio::time::sleep(Duration::from_millis(25)).await;
        let pending = gate.list_pending().await;
        assert_eq!(pending.len(), 1);
        let id = pending[0].id.clone();

        gate.resolve(
            &id,
            ApprovalDecisionReq {
                decision: "approve".into(),
                edited_payload: Some(json!({ "channel": "C01-ENG", "text": "edited by human" })),
                reason: None,
            },
        )
        .await
        .unwrap();

        match handle.await.unwrap() {
            ApprovalOutcome::Approved { edited, payload } => {
                assert!(edited);
                assert_eq!(payload["text"], "edited by human");
            }
            other @ ApprovalOutcome::Rejected { .. } => panic!("expected Approved, got {other:?}"),
        }

        // 2. Reject
        let gate_clone = gate.clone();
        let db_clone = db.clone();
        let events_clone = events.clone();
        let handle2 = tokio::spawn(async move {
            gate_clone
                .request_approval(
                    &db_clone,
                    &events_clone,
                    Some("chat-1".into()),
                    "linear",
                    "linear.comment",
                    "Comment on ENG-101".into(),
                    json!({ "issue_id": "ENG-101", "body": "Ship it" }),
                )
                .await
                .unwrap()
        });

        tokio::time::sleep(Duration::from_millis(25)).await;
        let pending2 = gate.list_pending().await;
        assert_eq!(pending2.len(), 1);
        gate.resolve(
            &pending2[0].id,
            ApprovalDecisionReq {
                decision: "reject".into(),
                edited_payload: None,
                reason: Some("Not ready yet".into()),
            },
        )
        .await
        .unwrap();

        match handle2.await.unwrap() {
            ApprovalOutcome::Rejected { reason } => {
                assert_eq!(reason.as_deref(), Some("Not ready yet"));
            }
            other @ ApprovalOutcome::Approved { .. } => panic!("expected Rejected, got {other:?}"),
        }

        let history = db.list_approval_records(10).unwrap();
        assert_eq!(history.len(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn test_approval_waits_for_a_late_decision() {
        let db = Database::open_in_memory().unwrap();
        let events = CoreEventHub::new();
        let gate = ApprovalGate::new();

        let handle = spawn_slack_post(&gate, &db, &events);
        tokio::time::sleep(Duration::from_secs(60 * 60 * 24 * 7)).await;
        assert!(!handle.is_finished());

        let id = gate.list_pending().await[0].id.clone();
        gate.resolve(
            &id,
            ApprovalDecisionReq {
                decision: "approve".into(),
                edited_payload: None,
                reason: None,
            },
        )
        .await
        .unwrap();

        assert!(matches!(
            handle.await.unwrap(),
            ApprovalOutcome::Approved { edited: false, .. }
        ));
    }

    #[tokio::test]
    async fn test_dropped_request_is_cancelled() {
        let db = Database::open_in_memory().unwrap();
        let events = CoreEventHub::new();
        let gate = ApprovalGate::new();
        let mut rx = events.subscribe();

        let handle = spawn_slack_post(&gate, &db, &events);
        assert!(matches!(
            rx.recv().await.unwrap(),
            CoreEvent::ApprovalRequested(_)
        ));
        handle.abort();
        assert!(handle.await.unwrap_err().is_cancelled());

        assert!(gate.list_pending().await.is_empty());
        let CoreEvent::ApprovalResolved(record) = rx.recv().await.unwrap() else {
            panic!("expected ApprovalResolved");
        };
        assert_eq!(record.status, "rejected");
        assert_eq!(record.reason.as_deref(), Some("Request cancelled"));
        assert_eq!(db.list_approval_records(10).unwrap()[0].status, "rejected");
    }

    #[tokio::test]
    async fn a_withdrawn_caller_can_ask_for_nothing_more() {
        let db = Database::open_in_memory().unwrap();
        let events = CoreEventHub::new();
        let gate = ApprovalGate::new();
        let caller = Caller::default();
        let ask = || {
            gate.request_approval(&db, &events, None, "slack", "slack.post", "Post".into(), json!({}))
        };
        let local = spawn_slack_post(&gate, &db, &events);

        let (asked, ()) = tokio::join!(caller.run(ask()), async {
            while gate.list_pending().await.len() < 2 {
                tokio::task::yield_now().await;
            }
            gate.withdraw(&caller, "lost");
        });
        assert!(matches!(asked, Ok(ApprovalOutcome::Rejected { .. })));
        assert!(matches!(caller.run(ask()).await, Ok(ApprovalOutcome::Rejected { .. })));
        assert_eq!(gate.list_pending().await.len(), 1, "the local request is untouched");
        local.abort();
    }

    fn spawn_slack_post(
        gate: &ApprovalGate,
        db: &Database,
        events: &CoreEventHub,
    ) -> tokio::task::JoinHandle<ApprovalOutcome> {
        let (gate, db, events) = (gate.clone(), db.clone(), events.clone());
        tokio::spawn(async move {
            gate.request_approval(
                &db,
                &events,
                Some("chat-1".into()),
                "slack",
                "slack.post",
                "Post to #engineering".into(),
                json!({ "channel": "C01-ENG", "text": "hello" }),
            )
            .await
            .unwrap()
        })
    }
}
