mod gesture;
mod input;
mod source;

pub use gesture::{TouchGestures, LONG_PRESS_MS, PAN_THRESHOLD_PX};
pub use input::{
    is_openable, is_urgent, retry_delay_ms, tapped_point, FieldFocus, FocusChange, InputBatch,
    FOCUS_GRACE_MS,
};
pub use source::{FrameSource, Redraw, TestFrame};

#[cfg(target_arch = "wasm32")]
mod dom;
#[cfg(target_arch = "wasm32")]
mod handoff;
#[cfg(target_arch = "wasm32")]
mod host;
#[cfg(target_arch = "wasm32")]
mod notices;
#[cfg(target_arch = "wasm32")]
mod surfaces;
#[cfg(target_arch = "wasm32")]
mod text_input;
#[cfg(target_arch = "wasm32")]
mod view;

#[cfg(target_arch = "wasm32")]
pub use host::run;

#[cfg(target_arch = "wasm32")]
fn has_flag(search: &str, name: &str) -> bool {
    search
        .trim_start_matches('?')
        .split('&')
        .any(|pair| pair.split('=').next() == Some(name))
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
    let search = web_sys::window()
        .and_then(|w| w.location().search().ok())
        .unwrap_or_default();
    let test_frame = has_flag(&search, "test-frame");
    if !test_frame && !has_flag(&search, "canvas") && !has_flag(&search, "demo") {
        dom::mount();
        return;
    }
    if !test_frame {
        add_chat_link();
    }
    let source: Box<dyn FrameSource> = if test_frame {
        Box::new(TestFrame::default())
    } else {
        Box::new(view::LiveView::new(has_flag(&search, "demo")))
    };
    wasm_bindgen_futures::spawn_local(async move {
        if let Err(err) = run(source).await {
            web_sys::console::error_1(&err);
        }
    });
}

#[cfg(target_arch = "wasm32")]
fn add_chat_link() {
    let Some(document) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    let (Ok(link), Some(body)) = (document.create_element("a"), document.body()) else {
        return;
    };
    link.set_id("open-chat");
    link.set_text_content(Some("Chat"));
    let _ = link.set_attribute("href", "./");
    let _ = body.append_child(&link);
}
