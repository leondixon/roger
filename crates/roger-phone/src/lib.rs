#[cfg(not(target_arch = "wasm32"))]
mod link;
#[cfg(not(target_arch = "wasm32"))]
mod screen;
#[cfg(not(target_arch = "wasm32"))]
mod session;
pub mod wire;

#[cfg(not(target_arch = "wasm32"))]
pub use session::{spawn, Attachment, BackendAccess, SessionConfig, SessionHandle};

use roger_text::FontEngine;

const SANS_FONT: &[u8] = include_bytes!("../assets/fonts/Inter.ttf");
const MONO_FONT: &[u8] = include_bytes!("../assets/fonts/JetBrainsMono.ttf");

// why: the server measures text and the phone draws it, so both must use the same faces.
pub fn fonts() -> FontEngine {
    FontEngine::from_font_bytes(SANS_FONT.to_vec(), MONO_FONT.to_vec())
}
