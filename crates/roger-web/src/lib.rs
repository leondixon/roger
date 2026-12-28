mod gesture;
mod source;

pub use gesture::{TouchGestures, LONG_PRESS_MS, PAN_THRESHOLD_PX};
pub use source::{FrameSource, TestFrame};

#[cfg(target_arch = "wasm32")]
mod host;
#[cfg(target_arch = "wasm32")]
mod text_input;

#[cfg(target_arch = "wasm32")]
pub use host::run;
#[cfg(target_arch = "wasm32")]
pub use text_input::{blur_text_input, focus_text_input};

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
    wasm_bindgen_futures::spawn_local(async {
        if let Err(err) = run(Box::new(TestFrame::default())).await {
            web_sys::console::error_1(&err);
        }
    });
}
