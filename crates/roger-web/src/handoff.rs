use crate::input::is_openable;
use crate::notices::{self, Bar};
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{spawn_local, JsFuture};

pub(crate) fn open_link(url: String) {
    if !is_openable(&url) {
        web_sys::console::warn_1(
            &"Roger refused to open a link that is not a web or mail link".into(),
        );
        return;
    }
    let Some(window) = web_sys::window() else {
        return;
    };
    // why: with `noopener` the browser always answers null, which would hide that it blocked the link.
    match window.open_with_url_and_target(&url, "_blank") {
        Ok(Some(opened)) => {
            let _ = opened.set_opener(&JsValue::NULL);
        }
        _ => notices::show_bar(Bar::Action, &url.clone(), "Open link", move || {
            let _ = window.open_with_url_and_target_and_features(&url, "_blank", "noopener");
            notices::close_bar(Bar::Action);
        }),
    }
}

async fn write_clipboard(text: &str) -> Result<(), JsValue> {
    let navigator = web_sys::window().ok_or("no window")?.navigator();
    // why: pages without HTTPS have no clipboard, and calling a missing one throws through wasm.
    if js_sys::Reflect::get(&navigator, &"clipboard".into())?.is_undefined() {
        return Err("no clipboard".into());
    }
    JsFuture::from(navigator.clipboard().write_text(text)).await?;
    Ok(())
}

pub(crate) fn copy_text(text: String) {
    let text: Rc<str> = text.into();
    spawn_local(async move {
        if write_clipboard(&text).await.is_ok() {
            return;
        }
        notices::show_bar(Bar::Action, "Ready to copy", "Copy", move || {
            let text = Rc::clone(&text);
            spawn_local(async move {
                match write_clipboard(&text).await {
                    Ok(()) => notices::close_bar(Bar::Action),
                    Err(error) => web_sys::console::warn_2(&"could not copy".into(), &error),
                }
            });
        });
    });
}
