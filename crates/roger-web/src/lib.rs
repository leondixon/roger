mod gesture;
mod source;

pub use gesture::{TouchGestures, LONG_PRESS_MS, PAN_THRESHOLD_PX};
pub use source::{FrameSource, TestFrame};

#[cfg(target_arch = "wasm32")]
mod app;
#[cfg(target_arch = "wasm32")]
mod host;
#[cfg(target_arch = "wasm32")]
mod link;
#[cfg(target_arch = "wasm32")]
mod surfaces;
#[cfg(target_arch = "wasm32")]
mod text_input;

#[cfg(target_arch = "wasm32")]
pub use app::RogerFrame;
#[cfg(target_arch = "wasm32")]
pub use host::{request_redraw, run};
#[cfg(target_arch = "wasm32")]
pub use text_input::{blur_text_input, focus_text_input};

#[cfg(target_arch = "wasm32")]
fn page_mode() -> (String, String) {
    let location = web_sys::window().map(|w| w.location());
    let search = location
        .as_ref()
        .and_then(|l| l.search().ok())
        .unwrap_or_default();
    let origin = location
        .as_ref()
        .and_then(|l| l.origin().ok())
        .unwrap_or_default();
    (search, origin)
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
    let (search, origin) = page_mode();
    let source: Box<dyn FrameSource> = if search.contains("test-frame") {
        Box::new(TestFrame::default())
    } else if search.contains("demo") {
        Box::new(RogerFrame::demo(host::bundled_fonts()))
    } else {
        Box::new(RogerFrame::live(
            &origin,
            host::bundled_fonts(),
            std::sync::Arc::new(request_redraw),
        ))
    };
    wasm_bindgen_futures::spawn_local(async move {
        if let Err(err) = run(source).await {
            web_sys::console::error_1(&err);
        }
    });
}
