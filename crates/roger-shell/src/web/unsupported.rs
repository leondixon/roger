use super::WebBackend;
use crate::ShellError;
use anyhow::Result;
use roger_core::{Size, WebEvent, WebSurface};

pub struct WebHost;

impl WebHost {
    pub fn new(
        _window: &winit::window::Window,
        _backend: Option<WebBackend>,
        _on_event: impl Fn(WebEvent) + 'static,
    ) -> Result<Self> {
        Err(ShellError::Unsupported("embedded web content").into())
    }

    pub fn sync(&mut self, _surfaces: &[WebSurface], _viewport: Size, _scale: f32) {}

    pub fn enter(&self, _surface_id: &str) -> bool {
        false
    }

    pub fn entered(&self) -> Option<&str> {
        None
    }

    pub fn leave(&self) {}

    pub fn post_message(&self, _surface_id: &str, _json: &str) -> Result<()> {
        Err(ShellError::Unsupported("embedded web content").into())
    }

    pub fn capture_png(
        &self,
        _surface_id: &str,
        _on_done: impl Fn(Result<Vec<u8>>) + 'static,
    ) -> Result<()> {
        Err(ShellError::Unsupported("embedded web content").into())
    }
}
