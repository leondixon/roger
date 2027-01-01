use super::clank::{ledger, ClankMode, ClankProgress, ClankSlice, ClankSliceState};
use super::lifecycle_fixture::{commit_file, fixture, git, within_deadline, Fixture};
use super::store;
use super::ticket_manager::{release_next_cap_queued, release_next_compute_queued};
use super::turbo_tests::wait_until;
use super::types::{OrchTask, OrchTaskStatus};
use roger_protocol::RoutingSlot;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::task::JoinHandle;

const RESUME: &str = "Clank finished the slices";
const EASY: &str = "small_fix";
const MEDIUM: &str = "bounded_feature";

type Attempts = Arc<Mutex<Vec<(u32, RoutingSlot)>>>;

#[derive(Clone, Copy)]
enum Turn {
    Held,
    Quick,
    Failing,
}

struct Run {
    f: Fixture,
    lead: OrchTask,
    wt: PathBuf,
    releasing: JoinHandle<()>,
}

impl Drop for Run {
    fn drop(&mut self) {
        self.releasing.abort();
    }
}

impl Run {
    async fn start() -> Self {
        let f = fixture().await;
        let mut settings = f.state.db.get_settings().unwrap();
        settings.compute_max_concurrent_tasks = 8;
        settings.compute_max_cpu_pct = u8::MAX;
        settings.compute_max_gpu_pct = u8::MAX;
        settings.compute_max_ram_pct = u8::MAX;
        f.state.db.save_settings(&settings).unwrap();
        let (lead, wt) = f.thread("Ship the feature", Some("swarm_plan")).await;
        let state = f.state.clone();
        let releasing = tokio::spawn(async move {
            loop {
                release_next_cap_queued(&state).await;
                release_next_compute_queued(&state).await;
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        });
        Self { f, lead, wt, releasing }
    }

    fn item(&self, key: &str, work_type: &str, depends_on: &[&str], turn: Turn) -> Value {
        self.item_owning(key, &[&format!("{key}.txt")], work_type, depends_on, turn)
    }

    fn item_owning(
        &self,
        key: &str,
        owns: &[&str],
        work_type: &str,
        depends_on: &[&str],
        turn: Turn,
    ) -> Value {
        let prompt = match turn {
            Turn::Held => format!(
                "writefile: {key}.txt\nholdturn={}",
                self.f.tmp.join(format!("release-{key}")).display()
            ),
            Turn::Quick => format!("writefile: {key}.txt"),
            Turn::Failing => "trigger_transient_error".to_string(),
        };
        json!({
            "key": key,
            "title": key,
            "prompt": prompt,
            "work_type": work_type,
            "owns": owns,
            "depends_on": depends_on,
            "checks": [],
        })
    }

    async fn submit(&self, items: Vec<Value>) -> Value {
        self.f
            .tool(
                "task-worker",
                "task_run_writers",
                json!({ "task_id": self.lead.id, "items": items }),
            )
            .await
            .unwrap()
    }

    fn ledger(&self) -> Vec<ClankSlice> {
        ledger::list(&self.f.state.db, &self.lead.id).unwrap()
    }

    fn slice(&self, key: &str) -> ClankSlice {
        self.ledger()
            .into_iter()
            .find(|s| s.key == key)
            .unwrap_or_else(|| panic!("no slice '{key}' in {:#?}", self.ledger()))
    }

    fn task_of(&self, key: &str) -> OrchTask {
        let id = self.slice(key).task_id.unwrap_or_else(|| panic!("slice '{key}' has no thread"));
        self.f.get(&id)
    }

    async fn wait_state(&self, key: &str, state: ClankSliceState) {
        wait_until(&format!("slice '{key}' to be {}", state.as_str()), || {
            self.ledger().iter().any(|s| s.key == key && s.state == state)
        })
        .await;
    }

    async fn wait_running(&self, key: &str) {
        self.wait_state(key, ClankSliceState::Running).await;
        wait_until(&format!("slice '{key}' to be started"), || {
            self.ledger()
                .iter()
                .find(|s| s.key == key)
                .and_then(|s| s.task_id.as_deref().map(|id| self.f.get(id).status))
                == Some(OrchTaskStatus::Running)
        })
        .await;
    }

    fn release(&self, key: &str) {
        std::fs::write(self.f.tmp.join(format!("release-{key}")), "").unwrap();
    }

    fn in_branch(&self, branch: &str, file: &str) -> bool {
        git(&self.f.repo, &["ls-tree", "--name-only", branch])
            .lines()
            .any(|line| line == file)
    }

    fn in_lead(&self, file: &str) -> bool {
        self.in_branch(self.lead.branch.as_deref().unwrap(), file)
    }

    fn resumes(&self) -> Vec<String> {
        store::list_task_messages(&self.f.state.db, &self.lead.id)
            .unwrap()
            .into_iter()
            .filter(|m| m.role == "user" && m.content.contains(RESUME))
            .map(|m| m.content)
            .collect()
    }

    async fn wait_resumed(&self) -> String {
        wait_until("the lead to be resumed", || !self.resumes().is_empty()).await;
        self.resumes().remove(0)
    }

    fn progress(&self) -> Option<ClankProgress> {
        self.f.get(&self.lead.id).clank
    }

    fn subthreads(&self) -> Vec<OrchTask> {
        store::list_subthreads(&self.f.state.db, &self.lead.id).unwrap()
    }

    fn watch(&self, key: &str) -> (Attempts, JoinHandle<()>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = seen.clone();
        let state = self.f.state.clone();
        let lead = self.lead.id.clone();
        let key = key.to_string();
        let watcher = tokio::spawn(async move {
            loop {
                if let Some(slice) = ledger::list(&state.db, &lead)
                    .unwrap()
                    .into_iter()
                    .find(|s| s.key == key)
                {
                    let mut seen = record.lock().unwrap();
                    if seen.last() != Some(&(slice.attempt, slice.slot)) {
                        seen.push((slice.attempt, slice.slot));
                    }
                }
                tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            }
        });
        (seen, watcher)
    }
}

#[tokio::test]
async fn a_plan_with_overlapping_files_is_refused_and_nothing_starts() {
    within_deadline(async {
        let run = Run::start().await;

        let out = run
            .submit(vec![
                run.item_owning("wide", &["src/**"], MEDIUM, &[], Turn::Held),
                run.item_owning("narrow", &["src/b.rs"], MEDIUM, &[], Turn::Held),
                run.item("other", MEDIUM, &[], Turn::Held),
            ])
            .await;

        assert_eq!(out["accepted"], false, "{out}");
        assert_eq!(out["refusal"]["reason"], "overlapping_ownership", "{out}");
        assert_eq!(out["refusal"]["a"], "wide", "{out}");
        assert_eq!(out["refusal"]["b"], "narrow", "{out}");
        assert_eq!(out["refusal"]["path"], "src/b.rs", "{out}");
        assert!(run.ledger().is_empty());
        assert!(run.subthreads().is_empty());
        assert_eq!(run.progress(), None);
        assert_eq!(run.f.get(&run.lead.id).status, run.lead.status);
    })
    .await;
}

#[tokio::test]
async fn a_plan_that_owns_the_lockfile_is_refused() {
    within_deadline(async {
        let run = Run::start().await;

        let out = run
            .submit(vec![
                run.item_owning("deps", &["Cargo.lock"], MEDIUM, &[], Turn::Held),
                run.item("ui", MEDIUM, &[], Turn::Held),
            ])
            .await;

        assert_eq!(out["accepted"], false, "{out}");
        assert_eq!(out["refusal"]["reason"], "lead_owned_file", "{out}");
        assert_eq!(out["refusal"]["slice"], "deps", "{out}");
        assert_eq!(out["refusal"]["path"], "Cargo.lock", "{out}");
        assert!(run.ledger().is_empty());
        assert!(run.subthreads().is_empty());
    })
    .await;
}

#[tokio::test]
async fn independent_slices_start_together_on_their_own_slots() {
    within_deadline(async {
        let run = Run::start().await;

        let out = run
            .submit(vec![
                run.item("copy", EASY, &[], Turn::Held),
                run.item("api", MEDIUM, &[], Turn::Held),
                run.item("docs", EASY, &[], Turn::Held),
            ])
            .await;

        assert_eq!(out["accepted"], true, "{out}");
        let keys: Vec<&str> = out["ledger"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["key"].as_str().unwrap())
            .collect();
        assert_eq!(keys, ["copy", "api", "docs"], "{out}");
        for key in ["copy", "api", "docs"] {
            run.wait_running(key).await;
        }

        let lead_branch = run.lead.branch.clone().unwrap();
        let mut branches = std::collections::HashSet::new();
        for (key, slot) in [
            ("copy", RoutingSlot::Easy),
            ("api", RoutingSlot::Medium),
            ("docs", RoutingSlot::Easy),
        ] {
            let slice = run.slice(key);
            let task = run.task_of(key);
            assert_eq!(slice.slot, slot, "{slice:#?}");
            assert_eq!(task.routing_slot, Some(slot), "{task:#?}");
            assert_eq!(task.parent_task_id.as_deref(), Some(run.lead.id.as_str()));
            assert!(task.is_writer);
            assert_eq!(task.base_branch.as_deref(), Some(lead_branch.as_str()));
            assert!(branches.insert(task.branch.clone().unwrap()), "{task:#?}");
        }
        assert_eq!(
            run.progress(),
            Some(ClankProgress {
                total: 3,
                waiting: 0,
                running: 3,
                retrying: 0,
                merged: 0,
                handed_back: 0,
            })
        );
    })
    .await;
}

#[tokio::test]
async fn a_dependent_slice_starts_only_after_its_dependency_merges() {
    within_deadline(async {
        let run = Run::start().await;
        let out = run
            .submit(vec![
                run.item("schema", MEDIUM, &[], Turn::Held),
                run.item("copy", MEDIUM, &[], Turn::Held),
                run.item("api", MEDIUM, &["schema"], Turn::Held),
            ])
            .await;
        assert_eq!(out["accepted"], true, "{out}");
        run.wait_running("schema").await;
        run.wait_running("copy").await;

        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let waiting = run.slice("api");
        assert_eq!(waiting.state, ClankSliceState::Waiting, "{waiting:#?}");
        assert_eq!(waiting.task_id, None);
        assert_eq!(run.progress().unwrap().waiting, 1);

        run.release("schema");
        run.wait_running("api").await;

        assert_eq!(run.slice("schema").state, ClankSliceState::Merged);
        assert_eq!(run.slice("copy").state, ClankSliceState::Running);
        let branch = run.task_of("api").branch.unwrap();
        assert!(run.in_branch(&branch, "schema.txt"), "api must start from the lead branch with schema merged");
        assert!(!run.in_branch(&branch, "copy.txt"));
    })
    .await;
}

#[tokio::test]
async fn finished_slices_merge_into_the_lead_branch() {
    within_deadline(async {
        let run = Run::start().await;
        let out = run
            .submit(vec![
                run.item("copy", EASY, &[], Turn::Held),
                run.item("api", MEDIUM, &[], Turn::Held),
            ])
            .await;
        assert_eq!(out["accepted"], true, "{out}");
        run.wait_running("copy").await;
        run.wait_running("api").await;
        assert!(!run.in_lead("copy.txt"));
        assert!(!run.in_lead("api.txt"));

        run.release("api");
        run.wait_state("api", ClankSliceState::Merged).await;

        assert!(run.in_lead("api.txt"));
        assert!(!run.in_lead("copy.txt"));
        assert_eq!(run.slice("copy").state, ClankSliceState::Running);
        assert!(run.task_of("api").acknowledged_at.is_some());

        run.release("copy");
        run.wait_state("copy", ClankSliceState::Merged).await;

        assert!(run.in_lead("copy.txt"));
        assert!(run.in_lead("api.txt"));
        assert!(run.task_of("copy").acknowledged_at.is_some());
        assert_eq!(
            run.progress(),
            Some(ClankProgress {
                total: 2,
                waiting: 0,
                running: 0,
                retrying: 0,
                merged: 2,
                handed_back: 0,
            })
        );
    })
    .await;
}

#[tokio::test]
async fn a_conflicting_slice_is_rerun_from_the_lead_head() {
    within_deadline(async {
        let run = Run::start().await;
        let out = run
            .submit(vec![
                run.item("copy", EASY, &[], Turn::Held),
                run.item("api", MEDIUM, &[], Turn::Held),
            ])
            .await;
        assert_eq!(out["accepted"], true, "{out}");
        run.wait_running("copy").await;
        run.wait_running("api").await;
        commit_file(&run.wt, "copy.txt", "the lead got there first\n");

        run.release("copy");
        run.wait_state("copy", ClankSliceState::Merged).await;

        let copy = run.slice("copy");
        assert_eq!(copy.attempt, 1, "{copy:#?}");
        assert_eq!(copy.slot, RoutingSlot::Easy, "a conflict reruns on the same slot");
        let branch = run.lead.branch.clone().unwrap();
        assert_eq!(
            git(&run.f.repo, &["show", &format!("{branch}:copy.txt")]),
            "written by the mock agent"
        );
        assert_eq!(run.slice("api").state, ClankSliceState::Running);

        run.release("api");
        run.wait_state("api", ClankSliceState::Merged).await;
        assert!(run.in_lead("api.txt"));
        assert_eq!(run.slice("api").attempt, 0);
    })
    .await;
}

#[tokio::test]
async fn a_failing_slice_retries_then_escalates_while_siblings_merge() {
    within_deadline(async {
        let run = Run::start().await;
        let (seen, watcher) = run.watch("flaky");
        let out = run
            .submit(vec![
                run.item("flaky", EASY, &[], Turn::Failing),
                run.item("steady", MEDIUM, &[], Turn::Held),
            ])
            .await;
        assert_eq!(out["accepted"], true, "{out}");

        run.wait_state("flaky", ClankSliceState::HandedBack).await;
        watcher.abort();

        let flaky = run.slice("flaky");
        assert!(flaky.attempt >= 2, "{flaky:#?}");
        assert_eq!(flaky.slot, RoutingSlot::Medium, "the last rerun is on the next slot up: {flaky:#?}");
        assert!(flaky.last_error.as_deref().is_some_and(|e| !e.trim().is_empty()), "{flaky:#?}");
        let seen = seen.lock().unwrap().clone();
        assert_eq!(seen.first(), Some(&(0, RoutingSlot::Easy)), "{seen:?}");
        for (attempt, slot) in &seen {
            match attempt {
                0 | 1 => assert_eq!(*slot, RoutingSlot::Easy, "{seen:?}"),
                _ => assert_eq!(*slot, RoutingSlot::Medium, "{seen:?}"),
            }
        }
        assert_eq!(run.slice("steady").state, ClankSliceState::Running, "a failing sibling must not stop it");
        assert!(run.resumes().is_empty());

        run.release("steady");
        run.wait_state("steady", ClankSliceState::Merged).await;

        assert!(run.in_lead("steady.txt"));
        assert!(!run.in_lead("flaky.txt"));
        let resume = run.wait_resumed().await;
        assert!(resume.contains("`flaky`") && resume.contains("handed_back"), "{resume}");
        assert!(resume.contains("`steady`") && resume.contains("merged"), "{resume}");
    })
    .await;
}

#[tokio::test]
async fn a_slice_failing_three_times_is_handed_back_and_its_dependents_wait() {
    within_deadline(async {
        let run = Run::start().await;
        let out = run
            .submit(vec![
                run.item("flaky", EASY, &[], Turn::Failing),
                run.item("steady", MEDIUM, &[], Turn::Quick),
                run.item("after", MEDIUM, &["flaky"], Turn::Quick),
            ])
            .await;
        assert_eq!(out["accepted"], true, "{out}");

        run.wait_state("flaky", ClankSliceState::HandedBack).await;
        run.wait_state("steady", ClankSliceState::Merged).await;
        let resume = run.wait_resumed().await;

        let flaky = run.slice("flaky");
        assert!(flaky.attempt >= 2, "{flaky:#?}");
        assert!(resume.contains("`flaky`") && resume.contains("handed_back"), "{resume}");
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let after = run.slice("after");
        assert_eq!(after.state, ClankSliceState::Waiting, "{after:#?}");
        assert_eq!(after.task_id, None);
        assert!(!run.in_lead("after.txt"));
        assert!(run.in_lead("steady.txt"));
        assert_eq!(
            run.progress(),
            Some(ClankProgress {
                total: 3,
                waiting: 1,
                running: 0,
                retrying: 0,
                merged: 1,
                handed_back: 1,
            })
        );
    })
    .await;
}

#[tokio::test]
async fn the_lead_resumes_once_when_the_ledger_settles() {
    within_deadline(async {
        let run = Run::start().await;
        let out = run
            .submit(vec![
                run.item("copy", EASY, &[], Turn::Held),
                run.item("api", MEDIUM, &[], Turn::Held),
            ])
            .await;
        assert_eq!(out["accepted"], true, "{out}");

        run.release("copy");
        run.wait_state("copy", ClankSliceState::Merged).await;
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!(run.resumes().is_empty(), "one slice is still open");

        run.release("api");
        run.wait_state("api", ClankSliceState::Merged).await;
        let resume = run.wait_resumed().await;
        assert!(resume.contains("`copy`") && resume.contains("`api`"), "{resume}");
        assert!(resume.contains("merged"), "{resume}");
        run.f
            .wait_for(&run.lead.id, "the resumed lead to rest", |_| true)
            .await;

        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert_eq!(run.resumes().len(), 1);
        assert_eq!(run.progress().unwrap().merged, 2);
    })
    .await;
}

#[tokio::test]
async fn clank_off_refuses_keyed_writers() {
    within_deadline(async {
        let run = Run::start().await;
        ledger::set_mode(&run.f.state.db, &run.lead.id, ClankMode::Off).unwrap();

        let out = run
            .submit(vec![
                run.item("copy", EASY, &[], Turn::Held),
                run.item("api", MEDIUM, &[], Turn::Held),
            ])
            .await;

        assert_eq!(out["accepted"], false, "{out}");
        assert_eq!(out["refusal"]["reason"], "clank_off", "{out}");
        assert!(run.ledger().is_empty());
        assert!(run.subthreads().is_empty());

        let plain = run
            .f
            .tool(
                "task-worker",
                "task_run_writers",
                json!({
                    "task_id": run.lead.id,
                    "items": [{ "title": "plain", "prompt": "writefile: plain.txt" }],
                }),
            )
            .await
            .unwrap();
        assert_eq!(plain["writers"].as_array().unwrap().len(), 1, "{plain}");
        assert!(run.ledger().is_empty());
    })
    .await;
}
