pub mod renderer;
pub mod storyboard;
pub mod voice;

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

pub use storyboard::Storyboard;

#[derive(Debug, Clone)]
pub struct RenderOptions {
    pub output_path: PathBuf,
    pub work_dir: PathBuf,
    pub playwright_bin: Option<PathBuf>,
    pub film_bin: Option<PathBuf>,
    pub kokoro_models_dir: Option<PathBuf>,
    pub kokoro_voice: Option<String>,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub cancel: Arc<AtomicBool>,
}

impl RenderOptions {
    pub fn new(output_path: PathBuf, work_dir: PathBuf) -> Self {
        Self {
            output_path,
            work_dir,
            playwright_bin: None,
            film_bin: None,
            kokoro_models_dir: None,
            kokoro_voice: None,
            width: 1280,
            height: 720,
            fps: 24,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }
}

#[derive(Debug, Clone)]
pub struct RenderedVideo {
    pub output_path: PathBuf,
    pub duration_sec: f64,
    pub voice_source: String,
    pub voice_fallback_reason: Option<String>,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub captured_sites: usize,
    pub fallback_sites: usize,
}

pub async fn render_explainer_video(
    storyboard: &Storyboard,
    options: &RenderOptions,
) -> Result<RenderedVideo, String> {
    renderer::render_explainer_video(storyboard, options).await
}
