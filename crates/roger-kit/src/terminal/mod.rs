mod shared;

#[cfg(not(target_arch = "wasm32"))]
mod alacritty;
#[cfg(any(target_arch = "wasm32", test))]
mod vt;

pub use shared::{CellSize, TermKey};

#[cfg(not(target_arch = "wasm32"))]
pub use alacritty::Terminal;
#[cfg(target_arch = "wasm32")]
pub use vt::Terminal;
