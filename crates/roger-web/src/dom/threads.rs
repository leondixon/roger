use leptos::prelude::*;
use roger_protocol::{OrchTask, OrchTaskStatus};

use super::{cards, open_thread, Store};

fn status_class(status: OrchTaskStatus) -> &'static str {
    if status.needs_attention() {
        "dot attention"
    } else if status.is_live() {
        "dot live"
    } else {
        match status {
            OrchTaskStatus::Completed | OrchTaskStatus::ReadyToShip => "dot done",
            OrchTaskStatus::Failed => "dot failed",
            _ => "dot idle",
        }
    }
}

fn rank(task: &OrchTask) -> u8 {
    if task.status.needs_attention() {
        0
    } else if task.status.is_active() {
        1
    } else if matches!(
        task.status,
        OrchTaskStatus::Completed | OrchTaskStatus::Cancelled
    ) {
        3
    } else {
        2
    }
}

fn row(task: OrchTask, activity: Option<String>) -> impl IntoView {
    let id = task.id.clone();
    let title = if task.title.is_empty() {
        task.goal.clone()
    } else {
        task.title.clone()
    };
    let sub = activity
        .or(task.current_activity.clone())
        .filter(|a| !a.is_empty())
        .unwrap_or_else(|| task.latest_summary.lines().next().unwrap_or("").to_string());
    let key = task.work_key.clone();
    view! {
        <button class="thread-row" data-task=task.id.clone() on:click=move |_| open_thread(Some(&id))>
            <span class=status_class(task.status)></span>
            <span class="row-main">
                <span class="row-title">{title}</span>
                <span class="row-sub">{sub}</span>
            </span>
            <span class="row-meta">
                {key.map(|k| view! { <span class="key">{k}</span> })}
                <span class="status">{task.status.label()}</span>
            </span>
        </button>
    }
}

#[component]
pub fn ThreadList() -> impl IntoView {
    let store = expect_context::<Store>();
    let rows = move || {
        let mut tasks = store.tasks.get();
        tasks.retain(|t| t.merged_at.is_none() && t.status != OrchTaskStatus::Cancelled);
        tasks.sort_by_key(rank);
        let activity = store.activity.get();
        tasks
            .into_iter()
            .map(|t| {
                let a = activity.get(&t.id).cloned();
                (t, a)
            })
            .collect::<Vec<_>>()
    };
    view! {
        <header class="bar">
            <div class="bar-title">
                <div class="title big">"Threads"</div>
            </div>
            <a class="pill-btn" href="?canvas" id="open-canvas">"Canvas"</a>
        </header>
        <div class="scroll list" id="thread-list">
            {move || store.error.get().map(|e| view! { <div class="error-line" role="alert">{e}</div> })}
            <cards::PermissionCards />
            {move || (store.loaded.get() && rows().is_empty()).then(|| view! { <div class="empty">"No open threads"</div> })}
            <For
                each=rows
                key=|(t, a)| (t.id.clone(), t.status.label(), t.title.clone(), t.latest_summary.len(), a.clone())
                children=|(t, a)| row(t, a)
            />
        </div>
    }
}
