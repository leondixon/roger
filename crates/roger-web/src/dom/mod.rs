mod api;
mod cards;
mod markdown;
mod thread;
mod threads;

use std::collections::HashMap;

use leptos::prelude::*;
use leptos::task::spawn_local;
use roger_protocol::{OrchEvent, OrchTask, PermissionRequestEvent, ServerEvent};
use wasm_bindgen::JsCast;

#[derive(Clone, Copy)]
pub(crate) struct Store {
    pub tasks: RwSignal<Vec<OrchTask>>,
    pub loaded: RwSignal<bool>,
    pub error: RwSignal<Option<String>>,
    pub permissions: RwSignal<Vec<PermissionRequestEvent>>,
    pub activity: RwSignal<HashMap<String, String>>,
    pub changed: RwSignal<(String, u64)>,
    pub route: RwSignal<Option<String>>,
}

impl Store {
    pub fn refresh_tasks(self) {
        spawn_local(async move {
            match api::tasks().await {
                Ok(tasks) => {
                    self.tasks.set(tasks);
                    self.error.set(None);
                }
                Err(err) => self.error.set(Some(err)),
            }
            self.loaded.set(true);
        });
    }

    pub fn refresh_permissions(self) {
        spawn_local(async move {
            if let Ok(list) = api::permissions().await {
                self.permissions.set(list);
            }
        });
    }

    fn touch(self, task_id: &str) {
        self.changed.update(|(id, n)| {
            *id = task_id.to_string();
            *n += 1;
        });
    }

    fn upsert(self, task: OrchTask) {
        self.touch(&task.id);
        self.tasks
            .update(|tasks| match tasks.iter_mut().find(|t| t.id == task.id) {
                Some(slot) => *slot = task,
                None => tasks.insert(0, task),
            });
    }

    fn apply(self, event: OrchEvent) {
        match event {
            OrchEvent::TaskCreated { task } | OrchEvent::TaskUpdated { task } => self.upsert(task),
            OrchEvent::TaskProgress {
                task_id, activity, ..
            } => {
                if !activity.is_empty() {
                    self.activity.update(|map| {
                        map.insert(task_id, activity);
                    });
                }
            }
            OrchEvent::TaskDeleted { task_id, .. } => {
                self.tasks.update(|tasks| tasks.retain(|t| t.id != task_id));
            }
            OrchEvent::TaskTurnFinished { task_id, .. }
            | OrchEvent::TaskCompleted { task_id, .. }
            | OrchEvent::TaskFailed { task_id, .. }
            | OrchEvent::TaskCancelled { task_id, .. } => {
                self.activity.update(|map| {
                    map.remove(&task_id);
                });
                self.touch(&task_id);
                self.refresh_tasks();
            }
            OrchEvent::DecisionRequested { decision, .. }
            | OrchEvent::DecisionUpdated { decision, .. }
            | OrchEvent::DecisionResolved { decision, .. } => {
                self.touch(&decision.task_id);
                self.refresh_tasks();
            }
            OrchEvent::PermissionRequested { .. } | OrchEvent::PermissionResolved { .. } => {
                self.refresh_permissions();
            }
            _ => {}
        }
    }

    fn on_event(self, event: Option<ServerEvent>) {
        match event {
            None => {
                self.refresh_tasks();
                self.refresh_permissions();
                let open = self.route.get_untracked();
                if let Some(id) = open {
                    self.touch(&id);
                }
            }
            Some(ServerEvent::OrchestratorEvent(event)) => self.apply(event),
            Some(ServerEvent::PermissionRequested(_) | ServerEvent::PermissionResolved { .. }) => {
                self.refresh_permissions();
            }
            Some(_) => {}
        }
    }
}

fn route_from_hash() -> Option<String> {
    let hash = web_sys::window()?.location().hash().ok()?;
    let id = hash.strip_prefix("#/t/")?;
    let id: String = js_sys::decode_uri_component(id).ok()?.into();
    (!id.is_empty()).then_some(id)
}

pub(crate) fn open_thread(id: Option<&str>) {
    let Some(location) = web_sys::window().map(|w| w.location()) else {
        return;
    };
    let hash = id.map_or(String::from("#/"), |id| {
        format!("#/t/{}", String::from(js_sys::encode_uri_component(id)))
    });
    let _ = location.set_hash(&hash);
}

fn track_viewport() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(viewport) = window.visual_viewport() else {
        return;
    };
    let root = window
        .document()
        .and_then(|d| d.document_element())
        .and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok());
    let Some(root) = root else {
        return;
    };
    let update = {
        let viewport = viewport.clone();
        let window = window.clone();
        move || {
            let style = root.style();
            let _ = style.set_property("--vvh", &format!("{}px", viewport.height()));
            let _ = style.set_property("--vv-top", &format!("{}px", viewport.offset_top()));
            let keyboard = window
                .inner_height()
                .ok()
                .and_then(|h| h.as_f64())
                .is_some_and(|h| h - viewport.height() > 120.0);
            let _ = root
                .class_list()
                .toggle_with_force("keyboard-open", keyboard);
            // why: iOS scrolls the layout viewport to reveal a focused field, which would push the fixed app off screen.
            if window.scroll_y().unwrap_or(0.0) != 0.0 {
                window.scroll_to_with_x_and_y(0.0, 0.0);
            }
        }
    };
    update();
    let target: &web_sys::EventTarget = viewport.as_ref();
    for name in ["resize", "scroll"] {
        let update = update.clone();
        let _ = crate::host::listen(target, name, move |_: web_sys::Event| update());
    }
}

#[component]
fn App() -> impl IntoView {
    let store = Store {
        tasks: RwSignal::new(Vec::new()),
        loaded: RwSignal::new(false),
        error: RwSignal::new(None),
        permissions: RwSignal::new(Vec::new()),
        activity: RwSignal::new(HashMap::new()),
        changed: RwSignal::new((String::new(), 0)),
        route: RwSignal::new(route_from_hash()),
    };
    provide_context(store);
    if let Some(window) = web_sys::window() {
        let _ = crate::host::listen(window.as_ref(), "hashchange", move |_: web_sys::Event| {
            store.route.set(route_from_hash());
        });
    }
    store.refresh_tasks();
    store.refresh_permissions();
    spawn_local(api::listen(move |event| store.on_event(event)));
    view! {
        <div id="dom-app" class="app">
            {move || match store.route.get() {
                Some(id) => view! { <thread::Thread id=id /> }.into_any(),
                None => view! { <threads::ThreadList /> }.into_any(),
            }}
        </div>
    }
}

pub fn mount() {
    if let Some(canvas) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id("roger-canvas"))
    {
        canvas.remove();
    }
    track_viewport();
    leptos::mount::mount_to_body(App);
}
