use std::collections::HashMap;

use leptos::prelude::*;
use leptos::task::spawn_local;
use roger_protocol::{
    OrchArtifact, OrchDecision, OrchDecisionQuestion, PermissionRequestEvent, ResolveDecisionBody,
};

use super::{api, markdown, Store};

fn is_plan(decision: &OrchDecision) -> bool {
    decision.kind == "plan"
}

fn plan_answer(
    questions: &[OrchDecisionQuestion],
    picks: &HashMap<String, String>,
    note: &str,
    revising: bool,
) -> String {
    let mut lines = Vec::new();
    if !questions.is_empty() {
        lines.push("Settled decisions:".to_string());
        for (index, q) in questions.iter().enumerate() {
            let heading = q
                .section_heading
                .as_deref()
                .map(str::trim)
                .filter(|h| !h.is_empty())
                .map(|h| format!(" [Section: {h}]"))
                .unwrap_or_default();
            let answer = picks
                .get(&q.id)
                .and_then(|id| q.options.iter().find(|o| &o.id == id))
                .map_or("Use your judgment", |o| o.label.as_str());
            lines.push(format!("{}. {}{heading}", index + 1, q.prompt));
            lines.push(format!("   Answer: {answer}"));
        }
    }
    let note = note.trim();
    if !note.is_empty() {
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.push(if revising {
            "Requested plan revisions:".into()
        } else {
            "Additional guidance:".into()
        });
        lines.push(note.to_string());
    }
    if lines.is_empty() {
        return if revising {
            "Please revise the plan."
        } else {
            "Approved plan — proceed to build."
        }
        .to_string();
    }
    lines.join("\n")
}

fn submit(
    store: Store,
    busy: RwSignal<bool>,
    error: RwSignal<Option<String>>,
    decision: OrchDecision,
    body: ResolveDecisionBody,
) {
    busy.set(true);
    error.set(None);
    spawn_local(async move {
        match api::resolve_decision(&decision.id, body).await {
            Ok(()) => {
                store.touch(&decision.task_id);
                store.refresh_tasks();
            }
            Err(err) => {
                error.set(Some(err));
                busy.set(false);
            }
        }
    });
}

#[component]
pub fn DecisionCard(decision: OrchDecision, artifacts: Vec<OrchArtifact>) -> impl IntoView {
    let store = expect_context::<Store>();
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let note = RwSignal::new(String::new());
    let note_input: NodeRef<leptos::html::Textarea> = NodeRef::new();
    Effect::new(move || {
        if let Some(el) = note_input.get() {
            let _ = el.set_attribute("autocorrect", "on");
        }
    });
    let picks = RwSignal::new(HashMap::<String, String>::new());
    let plan = is_plan(&decision);
    let spec = artifacts
        .into_iter()
        .find(|a| a.decision_id.as_deref() == Some(decision.id.as_str()) && a.content.is_some())
        .and_then(|a| a.content.map(|c| (a.title, c)));
    let questions: Vec<OrchDecisionQuestion> = decision
        .questions
        .iter()
        .filter(|q| !q.prompt.trim().is_empty())
        .cloned()
        .collect();
    let kind_label = if plan { "Plan" } else { "Decision" };
    let title = if decision.title.is_empty() {
        kind_label.to_string()
    } else {
        decision.title.clone()
    };
    let body = if decision.summary.trim().is_empty() {
        decision.question.clone()
    } else {
        decision.summary.clone()
    };

    let question_views = questions
        .iter()
        .cloned()
        .map(|q| {
            let qid = q.id.clone();
            let options = q
                .options
                .into_iter()
                .map(|o| {
                    let oid = o.id.clone();
                    let qid = qid.clone();
                    let selected = {
                        let (qid, oid) = (qid.clone(), oid.clone());
                        move || picks.with(|p| p.get(&qid) == Some(&oid))
                    };
                    view! {
                        <button
                            class="choice"
                            class:selected=selected
                            class:recommended=o.recommended
                            on:click=move |_| picks.update(|p| { p.insert(qid.clone(), oid.clone()); })
                        >
                            <span class="choice-label">{o.label}</span>
                            {o.description.map(|d| view! { <span class="choice-desc">{d}</span> })}
                        </button>
                    }
                })
                .collect_view();
            view! {
                <div class="question">
                    <div class="q-prompt">{q.prompt}</div>
                    <div class="choices">{options}</div>
                </div>
            }
        })
        .collect_view();

    let option_views = (!plan).then(|| {
        decision
            .options
            .iter()
            .cloned()
            .map(|o| {
                let decision = decision.clone();
                let label = o.label.clone();
                view! {
                    <button
                        class="choice"
                        class:recommended=o.recommended
                        disabled=move || busy.get()
                        on:click=move |_| {
                            let typed = note.get_untracked();
                            let typed = typed.trim();
                            let answer = if typed.is_empty() {
                                label.clone()
                            } else {
                                format!("{label}\n\nAdditional guidance:\n{typed}")
                            };
                            let body = ResolveDecisionBody {
                                answer: Some(answer),
                                option_id: Some(o.id.clone()),
                                resume: Some(true),
                                ..Default::default()
                            };
                            submit(store, busy, error, decision.clone(), body);
                        }
                    >
                        <span class="choice-label">{o.label.clone()}</span>
                        {o.description.clone().map(|d| view! { <span class="choice-desc">{d}</span> })}
                    </button>
                }
            })
            .collect_view()
    });

    let plan_action = {
        let decision = decision.clone();
        let questions = questions.clone();
        move |revising: bool| {
            let answer = plan_answer(
                &questions,
                &picks.get_untracked(),
                &note.get_untracked(),
                revising,
            );
            let body = ResolveDecisionBody {
                answer: Some(answer),
                action: Some(if revising { "revise" } else { "approve" }.into()),
                resume: Some(true),
                ..Default::default()
            };
            submit(store, busy, error, decision.clone(), body);
        }
    };
    let custom_answer = {
        let decision = decision.clone();
        move || {
            let typed = note.get_untracked().trim().to_string();
            if typed.is_empty() {
                return;
            }
            let body = ResolveDecisionBody {
                answer: Some(typed),
                resume: Some(true),
                ..Default::default()
            };
            submit(store, busy, error, decision.clone(), body);
        }
    };
    let approve = plan_action.clone();
    let revise = plan_action;

    view! {
        <section class="card" class:plan=plan data-kind=decision.kind.clone() data-decision=decision.id.clone()>
            <div class="card-kind">{kind_label}</div>
            <h3 class="card-title">{title}</h3>
            {(!body.trim().is_empty()).then(|| markdown::render(&body))}
            {spec.map(|(name, content)| view! {
                <details class="spec">
                    <summary>{if name.is_empty() { "Plan".to_string() } else { name }}</summary>
                    {markdown::render(&content)}
                </details>
            })}
            {question_views}
            {option_views.map(|v| view! { <div class="choices">{v}</div> })}
            {view! {
                <textarea
                    class="card-note"
                    node_ref=note_input
                    rows="2"
                    placeholder=if plan { "Add guidance or ask for changes" } else { "Or write your own answer" }
                    autocapitalize="sentences"
                    spellcheck="true"
                    prop:value=move || note.get()
                    on:input=move |ev| note.set(event_target_value(&ev))
                ></textarea>
            }}
            {move || error.get().map(|e| view! { <div class="error-line" role="alert">{e}</div> })}
            <div class="card-actions">
                {if plan {
                    view! {
                        <button class="btn secondary" disabled=move || busy.get() on:click=move |_| revise(true)>"Revise"</button>
                        <button class="btn primary" disabled=move || busy.get() on:click=move |_| approve(false)>"Approve"</button>
                    }.into_any()
                } else {
                    view! {
                        <button
                            class="btn primary"
                            disabled=move || busy.get() || note.with(|n| n.trim().is_empty())
                            on:click=move |_| custom_answer()
                        >"Send answer"</button>
                    }.into_any()
                }}
            </div>
        </section>
    }
}

fn permission_card(store: Store, permission: PermissionRequestEvent) -> impl IntoView {
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let respond = move |id: String, option: Option<String>| {
        busy.set(true);
        spawn_local(async move {
            match api::respond_permission(&id, option).await {
                Ok(()) => store.refresh_permissions(),
                Err(err) => {
                    error.set(Some(err));
                    busy.set(false);
                }
            }
        });
    };
    let title = if permission.title.is_empty() {
        "Permission needed".to_string()
    } else {
        permission.title.clone()
    };
    let options = permission
        .options
        .iter()
        .cloned()
        .map(|o| {
            let id = permission.id.clone();
            let class = if o.kind.starts_with("allow") {
                "btn primary"
            } else {
                "btn secondary"
            };
            view! {
                <button class=class disabled=move || busy.get() on:click=move |_| respond(id.clone(), Some(o.option_id.clone()))>
                    {o.name.clone()}
                </button>
            }
        })
        .collect_view();
    let deny_id = permission.id.clone();
    let has_options = !permission.options.is_empty();
    view! {
        <section class="card permission" data-kind="permission" data-permission=permission.id.clone()>
            <div class="card-kind">"Permission"</div>
            <h3 class="card-title">{title}</h3>
            {(!permission.kind.is_empty()).then(|| view! { <div class="card-sub">{permission.kind.clone()}</div> })}
            {move || error.get().map(|e| view! { <div class="error-line" role="alert">{e}</div> })}
            <div class="card-actions wrap">
                {options}
                {(!has_options).then(|| view! {
                    <button class="btn secondary" disabled=move || busy.get() on:click=move |_| respond(deny_id.clone(), None)>"Deny"</button>
                })}
            </div>
        </section>
    }
}

#[component]
pub fn PermissionCards() -> impl IntoView {
    let store = expect_context::<Store>();
    view! {
        <For
            each=move || store.permissions.get()
            key=|p| p.id.clone()
            children=move |p| permission_card(store, p)
        />
    }
}
