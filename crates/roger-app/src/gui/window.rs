use super::{images, AppUserEvent, LayoutCause, RogerAppHandler, WindowRenderState};
use roger_core::ViewMode;
use roger_gpu::{wgpu, GpuDevice, UiRenderer};
use roger_shell::{
    configure_macos_window, window_attributes, AccessKitBridge, WindowConfig, WindowRole,
};
use std::sync::Arc;
use std::time::Instant;
use winit::event_loop::ActiveEventLoop;
use winit::window::WindowAttributes;

impl RogerAppHandler {
    pub(super) fn open_window(
        &mut self,
        event_loop: &ActiveEventLoop,
        place: impl FnOnce(WindowAttributes) -> WindowAttributes,
    ) {
        if self.window_state.is_some() {
            return;
        }
        let dark_mode = matches!(self.state.theme, roger_core::ThemeMode::Dark);
        let role = WindowRole::from(self.state.view_mode);
        let config = match role {
            WindowRole::Main => WindowConfig::main_default(dark_mode),
            WindowRole::QuickEntry => WindowConfig::quick_entry_default(dark_mode),
        };
        let attrs = place(window_attributes(&config));
        let is_visible = attrs.visible;
        // why: the accessibility adapter must be attached before the window is shown.
        let attrs = attrs.with_visible(false);
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(err) => {
                tracing::error!("failed to create window: {err}");
                event_loop.exit();
                return;
            }
        };
        let _ = configure_macos_window(&window, &config);
        let accessibility = AccessKitBridge::new(event_loop, &window, self.proxy.clone());
        window.set_visible(is_visible);
        self.input.refresh_preferences();
        let instance = GpuDevice::create_instance();
        let surface = match instance.create_surface(Arc::clone(&window)) {
            Ok(s) => s,
            Err(err) => {
                tracing::error!("failed to create wgpu surface: {err}");
                event_loop.exit();
                return;
            }
        };
        let gpu = match GpuDevice::new_for_surface(instance, &surface) {
            Ok(g) => g,
            Err(err) => {
                tracing::error!("failed to initialize GPU device: {err}");
                event_loop.exit();
                return;
            }
        };
        let caps = surface.get_capabilities(&gpu.adapter);
        // why: use non-sRGB Bgra8Unorm/Rgba8Unorm so semi-transparent borders, glows, and AA text blend in sRGB space identically to CSS/Electron and offscreen PNG renders.
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| {
                matches!(
                    f,
                    wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm
                )
            })
            .or_else(|| caps.formats.iter().copied().find(|f| !f.is_srgb()))
            .unwrap_or(caps.formats[0]);
        let alpha_mode = if matches!(self.state.view_mode, ViewMode::QuickEntry) {
            caps.alpha_modes
                .iter()
                .copied()
                .find(|m| *m == wgpu::CompositeAlphaMode::PreMultiplied)
                .or_else(|| {
                    caps.alpha_modes
                        .iter()
                        .copied()
                        .find(|m| *m == wgpu::CompositeAlphaMode::PostMultiplied)
                })
                .unwrap_or(caps.alpha_modes[0])
        } else {
            caps.alpha_modes
                .iter()
                .copied()
                .find(|m| *m == wgpu::CompositeAlphaMode::Opaque)
                .unwrap_or(caps.alpha_modes[0])
        };
        let phys = window.inner_size();
        let mut surface_config = surface
            .get_default_config(&gpu.adapter, phys.width.max(1), phys.height.max(1))
            .unwrap_or_else(|| {
                let mut cfg = surface
                    .get_default_config(&gpu.adapter, 1, 1)
                    .expect("surface compatible with adapter");
                cfg.width = phys.width.max(1);
                cfg.height = phys.height.max(1);
                cfg
            });
        surface_config.format = format;
        surface_config.present_mode = wgpu::PresentMode::Fifo;
        surface_config.alpha_mode = alpha_mode;
        surface_config.desired_maximum_frame_latency = 1;
        surface.configure(&gpu.device, &surface_config);
        let mut renderer = UiRenderer::new(&gpu.device, &gpu.queue);
        images::connect(
            renderer.images_mut(),
            self.live_client.as_ref(),
            &self.failed_images,
        );
        let proxy = self.proxy.clone();
        renderer.images_mut().set_waker(Arc::new(move || {
            let _ = proxy.send_event(AppUserEvent::ImageReady);
        }));
        self.layout_due.mark(LayoutCause::Window);
        self.redraw_needed = true;
        window.request_redraw();
        self.window_state = Some(WindowRenderState {
            window,
            surface,
            surface_config,
            gpu,
            renderer,
            accessibility,
        });
        self.refresh_frame_interval();
        self.next_anim_frame = Instant::now() + self.frame_interval;
    }
}

#[cfg(target_os = "macos")]
pub(super) fn release_malloc_pressure() {
    extern "C" {
        fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
    }
    // SAFETY: passing null asks libmalloc to release unused pages across all default zones.
    unsafe {
        let _ = malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
    }
}

#[cfg(not(target_os = "macos"))]
pub(super) fn release_malloc_pressure() {}
