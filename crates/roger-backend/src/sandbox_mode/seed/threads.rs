//! About a dozen Orchestrator threads, one or more in every state a card can show.

use super::repo::{self, commit, git, write_files, Files};
use super::SETTINGS_MODEL;
use crate::coordination::orchestrator::blockers;
use crate::coordination::orchestrator::store::{
    self, CreateOrchArtifactParams, CreateOrchDecisionParams, CreateOrchTaskParams,
    UpdateOrchTaskParams,
};
use crate::coordination::orchestrator::types::{
    OrchDecisionOption, OrchDecisionQuestion, OrchSuggestedAction, OrchTaskStatus, RoutingSlot,
};
use crate::events::ServerEvent;
use crate::app::AppState;
use crate::models::{PermissionOption, PermissionRequestEvent};
use crate::workspace::git_diff;
use chrono::{Duration, Utc};
use std::path::{Path, PathBuf};

struct Seeder<'a> {
    state: &'a AppState,
    project_id: &'a str,
    repo_dir: &'a Path,
}

struct Thread<'a> {
    title: &'a str,
    ask: &'a str,
    /// What the agent last said.
    reply: &'a str,
    work_key: Option<&'a str>,
    hours_ago: i64,
}

fn option(id: &str, label: &str, description: &str, recommended: bool) -> OrchDecisionOption {
    OrchDecisionOption {
        id: id.to_string(),
        label: label.to_string(),
        description: Some(description.to_string()),
        recommended,
        terminal_command: None,
        routing: None,
    }
}

impl Seeder<'_> {
    /// A queued thread with its opening exchange; callers move it to the state they need.
    fn thread(&self, thread: Thread) -> Result<String, String> {
        let db = &self.state.db;
        let task = store::create_task(
            db,
            CreateOrchTaskParams {
                title: thread.title.to_string(),
                goal: thread.ask.to_string(),
                project_id: Some(self.project_id.to_string()),
                base_branch: Some("main".to_string()),
                agent_id: "claude".to_string(),
                model: SETTINGS_MODEL.to_string(),
                work_key: thread.work_key.map(str::to_string),
                ..Default::default()
            },
        )?;
        store::add_task_message(db, &task.id, "user", thread.ask, vec![], vec![])?;
        if !thread.reply.is_empty() {
            store::add_task_message(db, &task.id, "assistant", thread.reply, vec![], vec![])?;
        }
        self.backdate(&task.id, thread.hours_ago)?;
        Ok(task.id)
    }

    fn update(&self, id: &str, patch: UpdateOrchTaskParams) -> Result<(), String> {
        store::update_task(&self.state.db, id, patch)?
            .map(|_| ())
            .ok_or_else(|| format!("Seeded thread '{id}' vanished"))
    }

    fn set(
        &self,
        id: &str,
        status: OrchTaskStatus,
        activity: Option<&str>,
        summary: &str,
    ) -> Result<(), String> {
        self.update(
            id,
            UpdateOrchTaskParams {
                status: Some(status),
                current_activity: Some(activity.map(str::to_string)),
                latest_summary: Some(summary.to_string()),
                ..Default::default()
            },
        )
    }

    /// The store stamps everything "now"; a believable list spreads over the last two days.
    fn backdate(&self, id: &str, hours_ago: i64) -> Result<(), String> {
        let at = (Utc::now() - Duration::hours(hours_ago)).to_rfc3339();
        self.state.db.with_conn(|conn| {
            for sql in [
                "UPDATE orch_tasks SET created_at = ?1, updated_at = ?1 WHERE id = ?2",
                "UPDATE orch_tasks SET merged_at = ?1 WHERE id = ?2 AND merged_at IS NOT NULL",
                "UPDATE orch_task_messages SET created_at = ?1 WHERE task_id = ?2",
                "UPDATE orch_decisions SET created_at = ?1 WHERE task_id = ?2",
                "UPDATE orch_artifacts SET created_at = ?1, updated_at = ?1 WHERE task_id = ?2",
            ] {
                conn.execute(sql, rusqlite::params![at, id])
                    .map_err(|e| e.to_string())?;
            }
            Ok(())
        })
    }

    /// The same worktree and branch Roger makes for a thread's first turn.
    async fn worktree(&self, id: &str, hint: &str) -> Result<(PathBuf, String), String> {
        let worktree = git_diff::create_git_worktree(
            self.repo_dir,
            &self.state.db.worktrees_dir,
            "pixel-fruit-shop",
            Some("main"),
            Some(hint),
        )
        .await?;
        self.update(
            id,
            UpdateOrchTaskParams {
                branch: Some(Some(worktree.branch.clone())),
                worktree_path: Some(Some(worktree.path.to_string_lossy().into_owned())),
                ..Default::default()
            },
        )?;
        store::mark_files_changed(&self.state.db, id)?;
        Ok((worktree.path, worktree.branch))
    }

    async fn ready_for_review(
        &self,
        thread: Thread<'_>,
        hint: &str,
        files: Files,
        message: &str,
    ) -> Result<String, String> {
        let (summary, hours_ago) = (thread.reply.to_string(), thread.hours_ago);
        let id = self.thread(thread)?;
        let (worktree, _) = self.worktree(&id, hint).await?;
        write_files(&worktree, files)?;
        commit(&worktree, message, hours_ago).await?;
        self.set(&id, OrchTaskStatus::ReadyToShip, None, &summary)?;
        self.backdate(&id, hours_ago)?;
        Ok(id)
    }

    /// Merged through the real merge, so history holds the commit Roger looks for.
    async fn merged(&self, thread: Thread<'_>) -> Result<(), String> {
        let (title, summary) = (thread.title.to_string(), thread.reply.to_string());
        let hours_ago = thread.hours_ago;
        let id = self.thread(thread)?;
        let (worktree, branch) = self.worktree(&id, "shop-front-notes").await?;
        let readme = worktree.join("README.md");
        let mut text = std::fs::read_to_string(&readme)
            .map_err(|e| format!("read {}: {e}", readme.display()))?;
        text.push_str("\n## Delivery\n\nDelivery costs £2.95 and is free from £15.\n");
        std::fs::write(&readme, text).map_err(|e| format!("write {}: {e}", readme.display()))?;
        commit(&worktree, "docs: say what delivery costs", hours_ago).await?;
        git_diff::merge_worktree_to_base(
            self.repo_dir,
            &self.state.db.worktrees_dir,
            &worktree,
            &branch,
            Some("main"),
            &title,
        )
        .await
        .map_err(|e| format!("could not merge the seeded thread: {e:?}"))?;
        git(self.repo_dir, &["push", "-q", "origin", "main"]).await?;
        git_diff::remove_git_worktree(
            self.repo_dir,
            &self.state.db.worktrees_dir,
            &worktree,
            Some(&branch),
        )
        .await?;
        self.update(
            &id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Completed),
                latest_summary: Some(summary),
                worktree_path: Some(None),
                merged_at: Some(Some(Utc::now().to_rfc3339())),
                ..Default::default()
            },
        )?;
        self.backdate(&id, hours_ago)
    }

    /// No agent runs behind a seeded thread. Holding its turn open keeps the watchdog from calling
    /// it dead, and Stop or Cancel end it like any other.
    async fn hold_turn(&self, id: &str) {
        let (run_id, stopped) = self.state.orchestrator.register_active_task(id).await;
        let (state, id) = (self.state.clone(), id.to_string());
        tokio::spawn(async move {
            let _ = stopped.await;
            state.orchestrator.finish_active_task(&id, &run_id).await;
        });
    }

    /// A permission card. Answering it pauses the thread, ready for Resume to start a real turn.
    async fn ask_permission(&self, id: &str, title: &str) -> Result<(), String> {
        let permission = PermissionRequestEvent {
            id: format!("perm-{}", uuid::Uuid::new_v4()),
            chat_id: id.to_string(),
            agent_id: "claude".to_string(),
            tool_call_id: "sandbox-demo".to_string(),
            title: title.to_string(),
            kind: "execute".to_string(),
            options: [
                ("allow_once", "Allow", "allow_once"),
                ("reject_once", "Reject", "reject_once"),
            ]
            .map(|(option_id, name, kind)| PermissionOption {
                option_id: option_id.to_string(),
                name: name.to_string(),
                kind: kind.to_string(),
            })
            .to_vec(),
            created_at: Utc::now().to_rfc3339(),
        };
        self.set(
            id,
            OrchTaskStatus::NeedsApproval,
            Some(&format!("Waiting for permission: {title}")),
            "",
        )?;
        let (run_id, stopped) = self.state.orchestrator.register_active_task(id).await;
        let permission_id = permission.id.clone();
        let answered = self
            .state
            .acp_manager
            .hold_demo_permission(permission)
            .await;
        tokio::spawn(answer_demo_permission(
            self.state.clone(),
            id.to_string(),
            run_id,
            permission_id,
            answered,
            stopped,
        ));
        Ok(())
    }
}

async fn answer_demo_permission(
    state: AppState,
    task_id: String,
    run_id: String,
    permission_id: String,
    answered: tokio::sync::oneshot::Receiver<crate::models::PermissionDecisionReq>,
    stopped: tokio::sync::oneshot::Receiver<()>,
) {
    let decision = tokio::select! {
        decision = answered => decision.ok(),
        _ = stopped => {
            // Stopped or cancelled, so the card goes too. It may already have been answered.
            let cancelled = crate::models::PermissionDecisionReq {
                outcome: "cancelled".to_string(),
                option_id: None,
            };
            let _ = state.acp_manager.resolve_permission(&permission_id, cancelled).await;
            None
        }
    };
    if let Some(decision) = &decision {
        if let Err(e) = pause_after_answer(&state, &task_id, decision) {
            eprintln!("[sandbox] could not pause {task_id} after its permission: {e}");
        }
    }
    state
        .orchestrator
        .finish_active_task(&task_id, &run_id)
        .await;
    state.events.publish(ServerEvent::PermissionResolved {
        id: permission_id,
        chat_id: task_id,
        outcome: decision
            .as_ref()
            .map_or_else(|| "cancelled".to_string(), |d| d.outcome.clone()),
        option_id: decision.and_then(|d| d.option_id),
    });
}

fn pause_after_answer(
    state: &AppState,
    task_id: &str,
    decision: &crate::models::PermissionDecisionReq,
) -> Result<(), String> {
    let reply = if decision.option_id.as_deref() == Some("allow_once") {
        "Thanks. Press Resume and I will carry on."
    } else {
        "Understood, I will not run it. Press Resume and I will carry on without it."
    };
    store::add_task_message(&state.db, task_id, "assistant", reply, vec![], vec![])?;
    let updated = store::update_task(
        &state.db,
        task_id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Paused),
            current_activity: Some(Some("Press Resume to carry on".to_string())),
            ..Default::default()
        },
    )?;
    if let Some(task) = updated {
        state.orchestrator.publish_event(
            state,
            crate::coordination::orchestrator::OrchEvent::TaskUpdated { task },
        );
    }
    Ok(())
}

pub async fn create(state: &AppState, project_id: &str, repo_dir: &Path) -> Result<(), String> {
    let seeder = Seeder {
        state,
        project_id,
        repo_dir,
    };
    let db = &state.db;

    // Merged first, so every branch cut below starts from the merged `main`.
    seeder
        .merged(Thread {
            title: "Say what delivery costs in the README",
            ask: "Note in the README what delivery costs and when it is free.",
            reply: "The README now says delivery is £2.95 and free from £15.",
            work_key: None,
            hours_ago: 44,
        })
        .await?;

    seeder
        .ready_for_review(
            Thread {
                title: "Add discount codes to the basket",
                ask: "Let shoppers use PIXEL10 and FRUITY25 to take money off their basket.",
                reply: "The basket now takes PIXEL10 and FRUITY25, ignoring case and spaces. \
                        Free delivery is judged after the discount. Tests cover all three.",
                work_key: Some("FRUIT-1"),
                hours_ago: 3,
            },
            "discount-codes",
            repo::DISCOUNT_CODES,
            "feat: add discount codes to the basket",
        )
        .await?;

    seeder
        .ready_for_review(
            Thread {
                title: "Put a winter harvest banner on the home page",
                ask: "Add a banner above the fruit for winter harvest week.",
                reply: "A berry-coloured banner now sits under the header and fits on phones.",
                work_key: Some("FRUIT-2"),
                hours_ago: 6,
            },
            "seasonal-banner",
            repo::SEASONAL_BANNER,
            "feat: add the winter harvest banner",
        )
        .await?;

    let watermelon = seeder.thread(Thread {
        title: "Add a watermelon to the shop",
        ask: "Add watermelon to the catalogue with its own 16x16 sprite.",
        reply: "The catalogue entry is in. Drawing the sprite next.",
        work_key: Some("FRUIT-3"),
        hours_ago: 1,
    })?;
    let (worktree, _) = seeder.worktree(&watermelon, "new-watermelon").await?;
    write_files(&worktree, repo::NEW_WATERMELON)?;
    seeder.set(
        &watermelon,
        OrchTaskStatus::Running,
        Some("Drawing the watermelon sprite"),
        "",
    )?;
    seeder.hold_turn(&watermelon).await;

    let alt_text = seeder.thread(Thread {
        title: "Describe each fruit sprite for screen readers",
        ask: "Make sure every sprite has a sensible text alternative.",
        reply: "Reading through how the sprites are drawn.",
        work_key: None,
        hours_ago: 2,
    })?;
    seeder.set(
        &alt_text,
        OrchTaskStatus::Running,
        Some("Checking the sprite markup"),
        "",
    )?;
    seeder.hold_turn(&alt_text).await;

    let basket = seeder.thread(Thread {
        title: "Keep the basket after a reload",
        ask: "The basket empties itself when I reload the page. Fix that.",
        reply: "The basket only lives in memory. Before I change it I need to know how long it \
                should be remembered.",
        work_key: Some("FRUIT-4"),
        hours_ago: 8,
    })?;
    store::create_decision(
        db,
        CreateOrchDecisionParams {
            task_id: basket.clone(),
            kind: Some("decision".to_string()),
            title: "How long should the basket be remembered?".to_string(),
            question: "Where should the shop keep the basket?".to_string(),
            summary: "Both work without a server. They differ in what survives closing the tab."
                .to_string(),
            options: vec![
                option("local", "Until they empty it", "Use localStorage.", true),
                option(
                    "session",
                    "Until the tab closes",
                    "Use sessionStorage.",
                    false,
                ),
            ],
            questions: Vec::new(),
        },
    )?;
    seeder.set(&basket, OrchTaskStatus::NeedsDecision, None, "")?;
    seeder.backdate(&basket, 8)?;

    let wrapping = seeder.thread(Thread {
        title: "Plan gift wrapping",
        ask: "Plan a gift wrapping option for the basket before building it.",
        reply: "I have written a short plan with one open question.",
        work_key: Some("FRUIT-5"),
        hours_ago: 11,
    })?;
    let plan = store::create_decision(
        db,
        CreateOrchDecisionParams {
            task_id: wrapping.clone(),
            kind: Some("plan".to_string()),
            title: "Plan: gift wrapping".to_string(),
            question: "Approve the plan and pick a price.".to_string(),
            summary: "A tick box in the basket, priced in the basket rules and tested there."
                .to_string(),
            options: Vec::new(),
            questions: vec![OrchDecisionQuestion {
                id: "price".to_string(),
                prompt: "What should wrapping cost?".to_string(),
                section_heading: Some("Price".to_string()),
                options: vec![
                    option("150", "£1.50", "Covers paper and ribbon.", true),
                    option("free", "Free", "A winter week offer.", false),
                ],
                allow_custom: true,
            }],
        },
    )?;
    store::create_artifact(
        db,
        CreateOrchArtifactParams {
            task_id: wrapping.clone(),
            decision_id: Some(plan.id),
            kind: "spec".to_string(),
            title: "Gift wrapping plan".to_string(),
            content: Some(
                "# Gift wrapping\n\n## Basket\n\nA \"Wrap it as a gift\" tick box above the \
                 totals.\n\n## Price\n\n`totals` in `src/cart.js` adds the fee after any \
                 discount.\n\n## Checks\n\nA test for wrapped and unwrapped baskets.\n"
                    .to_string(),
            ),
            ..Default::default()
        },
    )?;
    seeder.set(&wrapping, OrchTaskStatus::NeedsDecision, None, "")?;
    seeder.backdate(&wrapping, 11)?;

    let wrapping_label = seeder.thread(Thread {
        title: "Draw a gift box sprite",
        ask: "Draw a little gift box sprite to sit next to the wrapping option.",
        reply: "",
        work_key: None,
        hours_ago: 10,
    })?;
    blockers::block(
        state,
        &wrapping_label,
        std::slice::from_ref(&wrapping),
        Some("The box depends on how gift wrapping is planned."),
    )
    .await
    .map_err(|(_, message)| message)?;
    store::hold_prompt(
        db,
        &wrapping_label,
        "Draw a little gift box sprite to sit next to the wrapping option.",
    )?;
    seeder.backdate(&wrapping_label, 10)?;

    let offline = seeder.thread(Thread {
        title: "Check the basket tests still pass",
        ask: "Run the tests and tell me if anything is broken.",
        reply: "I need to run the test command first.",
        work_key: None,
        hours_ago: 1,
    })?;
    seeder.ask_permission(&offline, "Run `npm test`").await?;

    let research = seeder.thread(Thread {
        title: "Find out which fruit sells out first",
        ask: "Look at the catalogue and tell me what we are about to run out of.",
        reply: "Pears are already sold out, and bananas are next if sales stay as they are.",
        work_key: None,
        hours_ago: 20,
    })?;
    store::create_artifact(
        db,
        CreateOrchArtifactParams {
            task_id: research.clone(),
            kind: "doc".to_string(),
            title: "Stock check".to_string(),
            content: Some(
                "# Stock check\n\n- **Pear**: sold out\n- Everything else has stock, but nothing \
                 warns the shopper when it runs low.\n"
                    .to_string(),
            ),
            ..Default::default()
        },
    )?;
    seeder.update(
        &research,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            work_type: Some(Some("codebase_research".to_string())),
            routing_slot: Some(Some(RoutingSlot::Medium)),
            latest_summary: Some(
                "Pears are sold out and nothing warns shoppers about low stock.".to_string(),
            ),
            suggested_actions: Some(vec![OrchSuggestedAction {
                id: "low-stock".to_string(),
                label: "Show \"only a few left\"".to_string(),
                description: Some("Warn shoppers when a fruit is nearly gone.".to_string()),
                prompt: "Show \"Only a few left\" on fruit with fewer than five in stock."
                    .to_string(),
                kind: "plan".to_string(),
                work_key: None,
                project_id: None,
            }]),
            ..Default::default()
        },
    )?;
    seeder.backdate(&research, 20)?;

    let photos = seeder.thread(Thread {
        title: "Host product photos on a CDN",
        ask: "Move the fruit pictures to a CDN.",
        reply: "The upload was refused.",
        work_key: None,
        hours_ago: 30,
    })?;
    seeder.update(
        &photos,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Failed),
            error: Some(Some(
                "The CDN refused the upload because no access key is set.".to_string(),
            )),
            ..Default::default()
        },
    )?;
    seeder.backdate(&photos, 30)?;

    let dark = seeder.thread(Thread {
        title: "Try a dark theme",
        ask: "Sketch a dark theme for the shop.",
        reply: "Started on the colours.",
        work_key: None,
        hours_ago: 38,
    })?;
    seeder.set(&dark, OrchTaskStatus::Cancelled, None, "")?;
    seeder.backdate(&dark, 38)
}
