use super::ClankSlice;
use crate::orchestrator::types::OrchTask;
use std::fmt::Write;

const LEAD_CONTRACT: &str = "### Clank
Clank runs independent slices of this job in parallel on small models, merges each into your branch as it finishes, and resumes you once all are merged or handed back. Use it when two or more parts can each be owned by their own files and finished without the others.
1. **Settle first:** Shared contracts (types, routes, schemas, lockfiles, `Cargo.toml`, `mod.rs`, `lib.rs`, migrations) are yours. Change them and commit before you split.
2. **Split:** Call `task_run_writers` once with one item per slice: `key`, `title`, `prompt`, `work_type` (an easy or medium slug only), `owns` (files or globs only that slice may change), `depends_on` (keys that must be merged first) and `checks` (commands for that slice). Owned files must not overlap, no slice may own a file listed above, dependencies must not loop, and at least 2 slices must be able to start at once. Each prompt must stand alone: the slice sees only its prompt and the repository. Then END YOUR TURN.
3. **Retries:** Roger reruns a failed slice once on the same slot and once on the next slot up, then hands it back to you. A merge conflict reruns the slice once from your latest commit, then hands it back.
4. **Finish:** When you are resumed, integrate what merged, fix or rerun handed-back slices, run the project's full checks and call `task_complete`. Its `summary` names every handed-back slice.
Do not split shared contract changes you have not committed, a single root-cause investigation, a one-way-door decision, a cross-cutting rename, or a job touching fewer than 3 files. Do those yourself. Clank mode `off` refuses `task_run_writers` with keys; mode `on` means you must try to split. Never write an open slice's code yourself.";

const DISPATCHER_RULE: &str = "- **Clank:** When a request has 2 or more parts that can be owned by separate files and finished without each other, classify it as `swarm_plan`; Roger then splits it and runs the slices in parallel automatically. Do not use `swarm_plan` for a single root-cause fix, a one-way-door decision, a cross-cutting rename, or a job of fewer than 3 files. If the user's message starts with `[Clank: on]`, prefer `swarm_plan` whenever the work can be split at all; if it starts with `[Clank: off]`, do not use `swarm_plan`.";

pub fn lead_contract() -> &'static str {
    LEAD_CONTRACT
}

pub fn dispatcher_rule() -> &'static str {
    DISPATCHER_RULE
}

pub fn slice_brief(slice: &ClankSlice, retry_note: Option<&str>) -> String {
    let mut text = format!("### {}\n\n{}\n\n", slice.title, slice.prompt.trim());
    let _ = writeln!(text, "You own only: {}.", slice.owns.join(", "));
    if slice.checks.is_empty() {
        text.push_str("No checks were given for this slice; run whatever the repository uses for the files you change.\n");
    } else {
        let _ = writeln!(text, "Run these checks: {}.", slice.checks.join("; "));
    }
    text.push_str("Do not edit other files; if you must, say so in your summary.\n");
    if let Some(note) = retry_note {
        let _ = writeln!(text, "\n### Previous attempt\n{}", note.trim());
    }
    text
}

pub fn lead_resume_prompt(lead: &OrchTask, slices: &[ClankSlice]) -> String {
    let mut text = format!(
        "Clank finished the slices of \u{201c}{}\u{201d}. Each is merged into your branch or handed back to you.\n\n### Slices\n",
        lead.title
    );
    for slice in slices {
        let _ = write!(
            text,
            "- `{}` ({}): {}, attempt {}, slot {}",
            slice.key,
            slice.title,
            slice.state.as_str(),
            slice.attempt,
            slice.slot.as_str()
        );
        if let Some(error) = slice.last_error.as_deref().filter(|e| !e.trim().is_empty()) {
            let _ = write!(text, "; last error: {}", error.trim());
        }
        if !slice.stray_files.is_empty() {
            let _ = write!(text, "; edited files it did not own: {}", slice.stray_files.join(", "));
        }
        text.push('\n');
    }
    text.push_str(
        "\n### Next\n1. Read what merged and integrate it across slices.\n2. Do each handed-back slice yourself, or rerun it with `task_run_writers` if it can still be owned on its own.\n3. Check any stray files listed above and keep or revert them.\n4. Run the project's full checks.\n5. Call `task_complete`. Its `summary` says which checks passed and names every handed-back slice.",
    );
    text
}
