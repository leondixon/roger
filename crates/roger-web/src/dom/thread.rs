use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use roger_protocol::{OrchTaskMessage, TaskDetailResponse};

use super::{api, cards, markdown, open_thread, Store};

const STICK_PX: i32 = 120;

fn near_bottom(el: &web_sys::HtmlElement) -> bool {
    el.scroll_height() - el.scroll_top() - el.client_height() < STICK_PX
}

fn to_bottom(el: &web_sys::HtmlElement) {
    el.set_scroll_top(el.scroll_height());
}

fn message_view(message: OrchTaskMessage) -> impl IntoView {
    let from_user = message.role == "user";
    let tools = message.tool_calls.len();
    let class = if from_user { "msg user" } else { "msg agent" };
    view! {
        <div class=class data-role=message.role.clone()>
            <div class="bubble">{markdown::render(&message.content)}</div>
            {(tools > 0).then(|| {
                let label = if tools == 1 { "1 tool call".to_string() } else { format!("{tools} tool calls") };
                view! { <div class="tools">{label}</div> }
            })}
        </div>
    }
}

#[component]
pub fn Thread(id: String) -> impl IntoView {
    let store = expect_context::<Store>();
    let detail = RwSignal::new(None::<TaskDetailResponse>);
    let error = RwSignal::new(None::<String>);
    let draft = RwSignal::new(String::new());
    let sending = RwSignal::new(false);
    let list: NodeRef<html::Div> = NodeRef::new();
    let input: NodeRef<html::Textarea> = NodeRef::new();

    let load = {
        let id = id.clone();
        move || {
            let id = id.clone();
            spawn_local(async move {
                match api::task(&id).await {
                    Ok(next) => {
                        detail.set(Some(next));
                        error.set(None);
                    }
                    Err(err) => error.set(Some(err)),
                }
            });
        }
    };
    load();
    {
        let id = id.clone();
        let load = load.clone();
        Effect::new(move |prev: Option<u64>| {
            let (changed, n) = store.changed.get();
            if prev.is_some() && changed == id {
                load();
            }
            n
        });
    }

    Effect::new(move |count: Option<usize>| {
        let now = detail.with(|d| d.as_ref().map_or(0, |d| d.messages.len()));
        if let Some(el) = list.get() {
            let first = count.is_none_or(|c| c == 0);
            if first || near_bottom(&el) {
                request_animation_frame(move || to_bottom(&el));
            }
        }
        now
    });

    Effect::new(move || {
        if let Some(el) = input.get() {
            let _ = el.set_attribute("autocorrect", "on");
        }
    });

    let send = {
        let id = id.clone();
        let load = load.clone();
        move || {
            let text = draft.get_untracked().trim().to_string();
            if text.is_empty() || sending.get_untracked() {
                return;
            }
            sending.set(true);
            detail.update(|d| {
                if let Some(d) = d.as_mut() {
                    d.messages.push(OrchTaskMessage {
                        id: format!("pending-{}", d.messages.len()),
                        role: "user".into(),
                        content: text.clone(),
                        ..Default::default()
                    });
                }
            });
            draft.set(String::new());
            if let Some(el) = input.get_untracked() {
                el.set_value("");
                let _ = el.style(("height", "auto"));
            }
            if let Some(el) = list.get_untracked() {
                request_animation_frame(move || to_bottom(&el));
            }
            let id = id.clone();
            let load = load.clone();
            spawn_local(async move {
                if let Err(err) = api::send(&id, text.clone()).await {
                    error.set(Some(err));
                    draft.set(text);
                }
                sending.set(false);
                load();
            });
        }
    };

    let title = move || {
        detail.with(|d| {
            d.as_ref()
                .map(|d| d.task.title.clone())
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| "Thread".into())
        })
    };
    let status = move || detail.with(|d| d.as_ref().map(|d| d.task.status.label()).unwrap_or(""));
    let activity = {
        let id = id.clone();
        move || store.activity.with(|map| map.get(&id).cloned())
    };
    let messages =
        move || detail.with(|d| d.as_ref().map(|d| d.messages.clone()).unwrap_or_default());
    let pending = move || {
        detail.with(|d| {
            d.as_ref()
                .map(|d| {
                    d.decisions
                        .iter()
                        .filter(|x| x.status == "pending")
                        .map(|x| (x.clone(), d.artifacts.clone()))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
    };
    let send_click = send.clone();
    let on_key = move |ev: web_sys::KeyboardEvent| {
        let desktop_enter = ev.key() == "Enter" && (ev.meta_key() || ev.ctrl_key());
        if desktop_enter {
            ev.prevent_default();
            send();
        }
    };

    view! {
        <header class="bar">
            <button class="icon-btn back" aria-label="Threads" on:click=move |_| open_thread(None)>
                "‹"
            </button>
            <div class="bar-title">
                <div class="title">{title}</div>
                <div class="sub">{status}</div>
            </div>
            <a class="pill-btn" href="?canvas" id="open-canvas">"Canvas"</a>
        </header>
        <div class="scroll messages" node_ref=list id="messages">
            {move || detail.with(|d| d.is_none()).then(|| view! { <div class="empty">"Loading…"</div> })}
            <For each=messages key=|m| (m.id.clone(), m.content.len()) children=message_view />
            <cards::PermissionCards />
            <For
                each=pending
                key=|(d, _)| (d.id.clone(), d.status.clone())
                children=move |(decision, artifacts)| view! { <cards::DecisionCard decision artifacts /> }
            />
            {move || activity().map(|a| view! { <div class="activity">{a}</div> })}
        </div>
        {move || error.get().map(|e| view! { <div class="error-line" role="alert">{e}</div> })}
        <form class="composer" on:submit=move |ev| {
            ev.prevent_default();
            send_click();
        }>
            <textarea
                id="composer-input"
                node_ref=input
                rows="1"
                placeholder="Message"
                autocapitalize="sentences"
                spellcheck="true"
                autocomplete="on"
                enterkeyhint="enter"
                prop:value=move || draft.get()
                on:input=move |ev| {
                    draft.set(event_target_value(&ev));
                    if let Some(el) = input.get_untracked() {
                        let _ = el.style(("height", "auto"));
                        let h = el.scroll_height().min(160);
                        let _ = el.style(("height", format!("{h}px")));
                    }
                }
                on:keydown=on_key
            ></textarea>
            <button
                type="submit"
                class="send"
                id="composer-send"
                aria-label="Send"
                on:mousedown=|ev| ev.prevent_default()
                disabled=move || draft.with(|d| d.trim().is_empty()) || sending.get()
            >
                "↑"
            </button>
        </form>
    }
}
