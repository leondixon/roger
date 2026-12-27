use crate::{GpuDevice, UiRenderer};
use anyhow::{Context, Result};
use roger_core::{Color, GlyphRasterizer, PaintList, Size};
use std::path::Path;

struct CachedTarget {
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

pub struct OffscreenRenderer {
    gpu: GpuDevice,
    renderer: UiRenderer,
    target: Option<CachedTarget>,
}

impl OffscreenRenderer {
    pub fn new() -> Result<Self> {
        let gpu = GpuDevice::new_headless()?;
        let renderer = UiRenderer::new(&gpu.device, &gpu.queue);
        Ok(Self {
            gpu,
            renderer,
            target: None,
        })
    }

    pub fn images_mut(&mut self) -> &mut crate::ImageStore {
        self.renderer.images_mut()
    }

    #[cfg(test)]
    pub(crate) fn last_pass_count(&self) -> usize {
        self.renderer.pass_segments.len()
    }

    /// why: images are only requested by painting them, so this renders once before waiting.
    pub fn load_images(
        &mut self,
        paint_list: &PaintList,
        rasterizer: &dyn GlyphRasterizer,
        viewport: Size,
    ) -> Result<()> {
        self.render_gpu_only(paint_list, rasterizer, viewport, 1.0, Color::TRANSPARENT)?;
        self.renderer.images_mut().wait_idle(
            &self.gpu.device,
            &self.gpu.queue,
            std::time::Duration::from_secs(10),
        );
        Ok(())
    }

    fn ensure_target(&mut self, width: u32, height: u32, format: wgpu::TextureFormat) {
        let matches = self
            .target
            .as_ref()
            .is_some_and(|t| t.width == width && t.height == height && t.format == format);
        if matches {
            return;
        }
        let texture = self.gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("roger_offscreen_target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.target = Some(CachedTarget {
            width,
            height,
            format,
            texture,
            view,
        });
    }

    pub fn render_gpu_only(
        &mut self,
        paint_list: &PaintList,
        rasterizer: &dyn GlyphRasterizer,
        viewport: Size,
        scale_factor: f32,
        clear_color: Color,
    ) -> Result<usize> {
        let scale = scale_factor.max(0.5);
        let width = (viewport.width * scale).round().max(1.0) as u32;
        let height = (viewport.height * scale).round().max(1.0) as u32;
        let format = wgpu::TextureFormat::Rgba8Unorm;

        self.ensure_target(width, height, format);
        let view = &self.target.as_ref().expect("cached offscreen target").view;

        self.renderer.render_to_view(
            &self.gpu.device,
            &self.gpu.queue,
            view,
            format,
            width,
            height,
            scale,
            clear_color,
            paint_list,
            rasterizer,
        );
        let _ = self.gpu.device.poll(wgpu::PollType::Poll);
        Ok(self.renderer.last_instance_count())
    }

    pub fn render_gpu_synced(
        &mut self,
        paint_list: &PaintList,
        rasterizer: &dyn GlyphRasterizer,
        viewport: Size,
        scale_factor: f32,
        clear_color: Color,
    ) -> Result<usize> {
        let scale = scale_factor.max(0.5);
        let width = (viewport.width * scale).round().max(1.0) as u32;
        let height = (viewport.height * scale).round().max(1.0) as u32;
        let format = wgpu::TextureFormat::Rgba8Unorm;

        self.ensure_target(width, height, format);
        let view = &self.target.as_ref().expect("cached offscreen target").view;

        self.renderer.render_to_view(
            &self.gpu.device,
            &self.gpu.queue,
            view,
            format,
            width,
            height,
            scale,
            clear_color,
            paint_list,
            rasterizer,
        );
        self.gpu
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .context("failed syncing GPU device")?;
        Ok(self.renderer.last_instance_count())
    }

    pub fn render_rgba(
        &mut self,
        paint_list: &PaintList,
        rasterizer: &dyn GlyphRasterizer,
        viewport: Size,
        scale_factor: f32,
        clear_color: Color,
    ) -> Result<(u32, u32, Vec<u8>)> {
        let scale = scale_factor.max(0.5);
        let width = (viewport.width * scale).round().max(1.0) as u32;
        let height = (viewport.height * scale).round().max(1.0) as u32;
        let format = wgpu::TextureFormat::Rgba8Unorm;

        self.ensure_target(width, height, format);
        let target = self.target.as_ref().expect("cached offscreen target");

        self.renderer.render_to_view(
            &self.gpu.device,
            &self.gpu.queue,
            &target.view,
            format,
            width,
            height,
            scale,
            clear_color,
            paint_list,
            rasterizer,
        );

        let bytes_per_pixel = 4u32;
        let unpadded_bytes_per_row = width * bytes_per_pixel;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_bytes_per_row = unpadded_bytes_per_row.div_ceil(align) * align;
        let buffer_size = u64::from(padded_bytes_per_row) * u64::from(height);

        let staging = self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("roger_offscreen_readback"),
            size: buffer_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = self
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("roger_offscreen_copy"),
            });

        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bytes_per_row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );

        self.gpu.queue.submit(std::iter::once(encoder.finish()));

        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        self.gpu
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .context("failed polling GPU device for offscreen readback")?;
        rx.recv()
            .context("failed receiving offscreen map callback")?
            .context("failed mapping offscreen readback buffer")?;

        let mapped = slice
            .get_mapped_range()
            .context("failed acquiring mapped readback range")?;
        let mut rgba = Vec::with_capacity((unpadded_bytes_per_row * height) as usize);
        for row in 0..height as usize {
            let start = row * padded_bytes_per_row as usize;
            let end = start + unpadded_bytes_per_row as usize;
            rgba.extend_from_slice(&mapped[start..end]);
        }
        drop(mapped);
        staging.unmap();

        Ok((width, height, rgba))
    }

    pub fn render_png_bytes(
        &mut self,
        paint_list: &PaintList,
        rasterizer: &dyn GlyphRasterizer,
        viewport: Size,
        scale_factor: f32,
        clear_color: Color,
    ) -> Result<Vec<u8>> {
        let (width, height, rgba) =
            self.render_rgba(paint_list, rasterizer, viewport, scale_factor, clear_color)?;
        encode_png(width, height, &rgba)
    }

    pub fn render_png_file(
        &mut self,
        paint_list: &PaintList,
        rasterizer: &dyn GlyphRasterizer,
        viewport: Size,
        scale_factor: f32,
        clear_color: Color,
        path: impl AsRef<Path>,
    ) -> Result<()> {
        let bytes =
            self.render_png_bytes(paint_list, rasterizer, viewport, scale_factor, clear_color)?;
        if let Some(parent) = path.as_ref().parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        std::fs::write(path, bytes)?;
        Ok(())
    }
}

pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().context("failed writing PNG header")?;
        writer
            .write_image_data(rgba)
            .context("failed encoding PNG pixel data")?;
    }
    Ok(out)
}
