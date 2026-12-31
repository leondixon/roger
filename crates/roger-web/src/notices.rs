use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Document, Element, HtmlButtonElement};

const STATUS_ID: &str = "roger-status";

#[derive(Clone, Copy)]
pub(crate) enum Bar {
    Connection,
    Action,
}

impl Bar {
    fn id(self) -> &'static str {
        match self {
            Self::Connection => "roger-connection",
            Self::Action => "roger-action",
        }
    }
}

fn document() -> Option<Document> {
    web_sys::window().and_then(|w| w.document())
}

fn append(id: &str, class: &str, role: &str) -> Option<Element> {
    let document = document()?;
    let node = document.create_element("div").ok()?;
    node.set_id(id);
    node.set_class_name(class);
    let _ = node.set_attribute("role", role);
    document.body()?.append_child(&node).ok()?;
    Some(node)
}

// why: screen readers only announce changes to a live region that is already on the page.
pub(crate) fn install() {
    append(STATUS_ID, "roger-status", "status");
}

pub(crate) fn set_status(text: &str) {
    if let Some(node) = document().and_then(|d| d.get_element_by_id(STATUS_ID)) {
        node.set_text_content(Some(text));
    }
}

pub(crate) fn close_bar(bar: Bar) {
    if let Some(node) = document().and_then(|d| d.get_element_by_id(bar.id())) {
        node.remove();
    }
}

fn button(label: &str, on_click: impl FnMut() + 'static) -> Option<HtmlButtonElement> {
    let button: HtmlButtonElement = document()?.create_element("button").ok()?.dyn_into().ok()?;
    button.set_type("button");
    button.set_text_content(Some(label));
    let on_click = Closure::<dyn FnMut()>::new(on_click).into_js_value();
    button.set_onclick(Some(on_click.unchecked_ref()));
    Some(button)
}

pub(crate) fn show_bar(bar: Bar, text: &str, label: &str, on_click: impl FnMut() + 'static) {
    close_bar(bar);
    let Some(node) = append(bar.id(), "roger-bar", "alert") else {
        return;
    };
    if let Some(words) = document().and_then(|d| d.create_element("span").ok()) {
        words.set_text_content(Some(text));
        let _ = node.append_child(&words);
    }
    if let Some(action) = button(label, on_click) {
        let _ = node.append_child(&action);
    }
    if matches!(bar, Bar::Action) {
        if let Some(close) = button("×", move || close_bar(bar)) {
            let _ = close.set_attribute("aria-label", "Close");
            let _ = node.append_child(&close);
        }
    }
}
