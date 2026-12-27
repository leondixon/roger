use crate::{GpuDevice, UiRenderer};
use anyhow::{bail, ensure, Context, Result};
use image::codecs::gif::{GifEncoder, Repeat};
use image::imageops::{self, FilterType};
use image::{Delay, Frame, RgbaImage};
use roger_core::{Color, GlyphRasterizer, PaintList, Size};
use std::fs::File;
use std::io::{BufWriter, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};

pub const MP4_FPS: u32 = 30;
pub const MP4_MAX_SECS: u32 = 60;
pub const GIF_FPS: u32 = 12;
pub const GIF_MAX_SECS: u32 = 20;
pub const MAX_RECORDING_WIDTH: u32 = 1920;

const FFMPEG_CANDIDATES: &[&str] = &["ffmpeg", "/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg"];

struct CachedTarget {
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

pub struct FrameCapture {
    target: Option<CachedTarget>,
}

impl Default for FrameCapture {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameCapture {
    pub fn new() -> Self {
        Self { target: None }
    }

    fn ensure_target(&mut self, device: &wgpu::Device, width: u32, height: u32, format: wgpu::TextureFormat) {
        let matches = self
            .target
            .as_ref()
            .is_some_and(|t| t.width == width && t.height == height && t.format == format);
        if matches {
            return;
        }
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("roger_capture_target"),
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

    #[expect(
        clippy::too_many_arguments,
        reason = "matches the explicit FrameCapture::render_rgba API signature"
    )]
    pub fn render_rgba(
        &mut self,
        gpu: &GpuDevice,
        renderer: &mut UiRenderer,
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

        self.ensure_target(&gpu.device, width, height, format);
        let target = self.target.as_ref().expect("cached capture target");

        renderer.render_to_view(
            &gpu.device,
            &gpu.queue,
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

        let staging = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("roger_capture_readback"),
            size: buffer_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("roger_capture_copy"),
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

        gpu.queue.submit(std::iter::once(encoder.finish()));

        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .context("failed polling GPU device for capture readback")?;
        rx.recv()
            .context("failed receiving capture map callback")?
            .context("failed mapping capture readback buffer")?;

        let mapped = slice
            .get_mapped_range()
            .context("failed acquiring mapped capture readback range")?;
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
}

#[expect(
    clippy::too_many_arguments,
    reason = "matches the explicit composite_png_overlay API signature"
)]
pub fn composite_png_overlay(
    base_rgba: &mut [u8],
    base_w: u32,
    base_h: u32,
    overlay_png: &[u8],
    dest_x: i32,
    dest_y: i32,
    dest_w: u32,
    dest_h: u32,
    visible_clips: &[(i32, i32, u32, u32)],
) -> Result<()> {
    if visible_clips.is_empty() || dest_w == 0 || dest_h == 0 || base_w == 0 || base_h == 0 {
        return Ok(());
    }
    let decoded = image::load_from_memory(overlay_png)
        .context("failed decoding overlay PNG")?
        .to_rgba8();
    let overlay = if decoded.dimensions() != (dest_w, dest_h) {
        imageops::resize(&decoded, dest_w, dest_h, FilterType::Triangle)
    } else {
        decoded
    };

    let base_w_i64 = i64::from(base_w);
    let base_h_i64 = i64::from(base_h);
    let dest_x_i64 = i64::from(dest_x);
    let dest_y_i64 = i64::from(dest_y);

    for oy in 0..dest_h {
        let by = dest_y_i64 + i64::from(oy);
        if by < 0 || by >= base_h_i64 {
            continue;
        }
        for ox in 0..dest_w {
            let bx = dest_x_i64 + i64::from(ox);
            if bx < 0 || bx >= base_w_i64 {
                continue;
            }
            let visible = visible_clips.iter().any(|&(cx, cy, cw, ch)| {
                let cx = i64::from(cx);
                let cy = i64::from(cy);
                bx >= cx && by >= cy && bx < cx + i64::from(cw) && by < cy + i64::from(ch)
            });
            if !visible {
                continue;
            }

            let src = overlay.get_pixel(ox, oy).0;
            if src[3] == 0 {
                continue;
            }
            let idx = ((by as u32 * base_w + bx as u32) * 4) as usize;
            if idx + 3 >= base_rgba.len() {
                continue;
            }
            if src[3] == 255 {
                base_rgba[idx] = src[0];
                base_rgba[idx + 1] = src[1];
                base_rgba[idx + 2] = src[2];
                base_rgba[idx + 3] = 255;
            } else {
                let sa = f32::from(src[3]) / 255.0;
                let da = f32::from(base_rgba[idx + 3]) / 255.0;
                let out_a = sa + da * (1.0 - sa);
                if out_a <= 0.0 {
                    base_rgba[idx] = 0;
                    base_rgba[idx + 1] = 0;
                    base_rgba[idx + 2] = 0;
                    base_rgba[idx + 3] = 0;
                } else {
                    let sr = f32::from(src[0]) / 255.0;
                    let sg = f32::from(src[1]) / 255.0;
                    let sb = f32::from(src[2]) / 255.0;
                    let dr = f32::from(base_rgba[idx]) / 255.0;
                    let dg = f32::from(base_rgba[idx + 1]) / 255.0;
                    let db = f32::from(base_rgba[idx + 2]) / 255.0;
                    let out_r = (sr * sa + dr * da * (1.0 - sa)) / out_a;
                    let out_g = (sg * sa + dg * da * (1.0 - sa)) / out_a;
                    let out_b = (sb * sa + db * da * (1.0 - sa)) / out_a;
                    base_rgba[idx] = (out_r * 255.0).round().clamp(0.0, 255.0) as u8;
                    base_rgba[idx + 1] = (out_g * 255.0).round().clamp(0.0, 255.0) as u8;
                    base_rgba[idx + 2] = (out_b * 255.0).round().clamp(0.0, 255.0) as u8;
                    base_rgba[idx + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }

    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoFormat {
    Mp4,
    Gif,
}

impl VideoFormat {
    pub fn fps(self) -> u32 {
        match self {
            Self::Mp4 => MP4_FPS,
            Self::Gif => GIF_FPS,
        }
    }

    pub fn max_duration_secs(self) -> u32 {
        match self {
            Self::Mp4 => MP4_MAX_SECS,
            Self::Gif => GIF_MAX_SECS,
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Gif => "gif",
        }
    }
}

pub fn recording_dimensions(width: u32, height: u32) -> (u32, u32) {
    let (w, h) = if width > MAX_RECORDING_WIDTH {
        let scale = f64::from(MAX_RECORDING_WIDTH) / f64::from(width);
        (
            MAX_RECORDING_WIDTH,
            (f64::from(height) * scale).round() as u32,
        )
    } else {
        (width, height)
    };
    ((w & !1).max(2), (h & !1).max(2))
}

enum EncoderBackend {
    Ffmpeg {
        child: Child,
        stdin: Option<ChildStdin>,
    },
    Gif {
        encoder: GifEncoder<BufWriter<File>>,
    },
}

pub struct VideoEncoder {
    target_w: u32,
    target_h: u32,
    output_path: PathBuf,
    backend: EncoderBackend,
}

impl VideoEncoder {
    pub fn start(
        width: u32,
        height: u32,
        mp4_path: PathBuf,
        gif_path: PathBuf,
    ) -> Result<(Self, VideoFormat, PathBuf)> {
        let (target_w, target_h) = recording_dimensions(width, height);
        ensure_parent_dir(&mp4_path)?;

        let size_arg = format!("{target_w}x{target_h}");
        let fps_arg = MP4_FPS.to_string();

        for candidate in FFMPEG_CANDIDATES {
            let spawn_res = Command::new(candidate)
                .args([
                    "-y",
                    "-loglevel",
                    "error",
                    "-f",
                    "rawvideo",
                    "-pixel_format",
                    "rgba",
                    "-video_size",
                    &size_arg,
                    "-framerate",
                    &fps_arg,
                    "-i",
                    "pipe:0",
                    "-c:v",
                    "libx264",
                    "-preset",
                    "ultrafast",
                    "-crf",
                    "23",
                    "-pix_fmt",
                    "yuv420p",
                    "-movflags",
                    "+faststart",
                ])
                .arg(&mp4_path)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn();

            match spawn_res {
                Ok(mut child) => {
                    let stdin = child.stdin.take();
                    let encoder = Self {
                        target_w,
                        target_h,
                        output_path: mp4_path.clone(),
                        backend: EncoderBackend::Ffmpeg { child, stdin },
                    };
                    return Ok((encoder, VideoFormat::Mp4, mp4_path));
                }
                Err(err) if err.kind() == ErrorKind::NotFound => {}
                Err(err) => {
                    return Err(err).with_context(|| format!("failed spawning {candidate}"));
                }
            }
        }

        let encoder = Self::start_gif(target_w, target_h, gif_path.clone())?;
        Ok((encoder, VideoFormat::Gif, gif_path))
    }

    pub fn start_gif(width: u32, height: u32, gif_path: PathBuf) -> Result<Self> {
        ensure!(width > 0 && height > 0, "GIF dimensions must be non-zero");
        ensure_parent_dir(&gif_path)?;
        let file = File::create(&gif_path)
            .with_context(|| format!("failed creating GIF file at {}", gif_path.display()))?;
        let writer = BufWriter::new(file);
        let mut encoder = GifEncoder::new_with_speed(writer, 10);
        encoder
            .set_repeat(Repeat::Infinite)
            .context("failed setting GIF repeat mode")?;
        Ok(Self {
            target_w: width,
            target_h: height,
            output_path: gif_path,
            backend: EncoderBackend::Gif { encoder },
        })
    }

    pub fn push_frame(&mut self, rgba: &[u8], src_w: u32, src_h: u32) -> Result<()> {
        let expected = (src_w as usize)
            .checked_mul(src_h as usize)
            .and_then(|n| n.checked_mul(4))
            .context("frame buffer size overflow")?;
        ensure!(
            rgba.len() == expected,
            "expected {expected} RGBA bytes for {src_w}x{src_h}, got {}",
            rgba.len()
        );

        match &mut self.backend {
            EncoderBackend::Ffmpeg { stdin, .. } => {
                let stdin = stdin
                    .as_mut()
                    .context("ffmpeg stdin is already closed")?;
                if (src_w, src_h) == (self.target_w, self.target_h) {
                    stdin
                        .write_all(rgba)
                        .context("failed writing raw frame to ffmpeg stdin")?;
                } else {
                    let img = RgbaImage::from_raw(src_w, src_h, rgba.to_vec())
                        .context("failed constructing source RGBA image")?;
                    let resized =
                        imageops::resize(&img, self.target_w, self.target_h, FilterType::Triangle);
                    stdin
                        .write_all(resized.as_raw())
                        .context("failed writing resized frame to ffmpeg stdin")?;
                }
            }
            EncoderBackend::Gif { encoder } => {
                let img = RgbaImage::from_raw(src_w, src_h, rgba.to_vec())
                    .context("failed constructing source RGBA image")?;
                let frame_img = if (src_w, src_h) == (self.target_w, self.target_h) {
                    img
                } else {
                    imageops::resize(&img, self.target_w, self.target_h, FilterType::Triangle)
                };
                let frame = Frame::from_parts(
                    frame_img,
                    0,
                    0,
                    Delay::from_numer_denom_ms(1000, GIF_FPS),
                );
                encoder
                    .encode_frame(frame)
                    .context("failed encoding GIF frame")?;
            }
        }
        Ok(())
    }

    pub fn finish(self) -> Result<PathBuf> {
        let output_path = self.output_path;
        match self.backend {
            EncoderBackend::Ffmpeg { child, stdin } => {
                drop(stdin);
                let output = child
                    .wait_with_output()
                    .context("failed waiting for ffmpeg to finish")?;
                if !output.status.success() {
                    let stderr = String::from_utf8_lossy(&output.stderr);
                    bail!(
                        "ffmpeg exited with status {}: {}",
                        output.status,
                        stderr.trim()
                    );
                }
            }
            EncoderBackend::Gif { encoder } => {
                drop(encoder);
            }
        }

        let meta = std::fs::metadata(&output_path)
            .with_context(|| format!("recording output missing at {}", output_path.display()))?;
        if meta.len() == 0 {
            bail!("recording output is empty at {}", output_path.display());
        }
        Ok(output_path)
    }
}

fn ensure_parent_dir(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("failed creating directory {}", parent.display()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode_png;
    use roger_core::{CornerRadii, FontKind, FontWeight, PaintCommand, PositionedGlyph, RasterizedGlyph, Rect, TextStyle};
    use std::time::{SystemTime, UNIX_EPOCH};

    struct NoopRasterizer;

    impl GlyphRasterizer for NoopRasterizer {
        fn layout_text(
            &self,
            _text: &str,
            _style: &TextStyle,
            _bounds: Rect,
            _scale_factor: f32,
        ) -> Vec<PositionedGlyph> {
            Vec::new()
        }

        fn rasterize_glyph(
            &self,
            _ch: char,
            _font: FontKind,
            _weight: FontWeight,
            _px_size: u16,
        ) -> Option<RasterizedGlyph> {
            None
        }
    }

    fn temp_path(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("roger_capture_test_{}_{}", nanos, name))
    }

    fn assert_send<T: Send>() {}

    #[test]
    fn video_encoder_is_send() {
        assert_send::<VideoEncoder>();
    }

    #[test]
    fn frame_capture_renders_valid_png() {
        let gpu = GpuDevice::new_headless().expect("headless GPU");
        let mut renderer = UiRenderer::new(&gpu.device, &gpu.queue);
        let mut capture = FrameCapture::new();

        let mut list = PaintList::default();
        list.push(PaintCommand::Rect {
            bounds: Rect::new(4.0, 4.0, 24.0, 24.0),
            radii: CornerRadii::all(4.0),
            fill: Color::rgba(0.2, 0.5, 0.9, 1.0),
            border: None,
            shadow: None,
        });

        let (w, h, rgba) = capture
            .render_rgba(
                &gpu,
                &mut renderer,
                &list,
                &NoopRasterizer,
                Size::new(32.0, 32.0),
                1.0,
                Color::rgba(0.0, 0.0, 0.0, 1.0),
            )
            .expect("render_rgba");
        assert_eq!((w, h), (32, 32));
        assert_eq!(rgba.len(), (w * h * 4) as usize);

        let png = encode_png(w, h, &rgba).expect("encode_png");
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        let decoded = image::load_from_memory(&png).expect("decode PNG").to_rgba8();
        assert_eq!(decoded.dimensions(), (32, 32));
    }

    #[test]
    fn composite_png_overlay_respects_visible_clips_and_alpha() {
        let base_w = 10u32;
        let base_h = 10u32;
        let mut base = vec![0u8; (base_w * base_h * 4) as usize];
        for px in base.as_chunks_mut::<4>().0 {
            *px = [10, 20, 30, 255];
        }

        let mut overlay_rgba = vec![0u8; (6 * 6 * 4) as usize];
        for px in overlay_rgba.as_chunks_mut::<4>().0 {
            *px = [200, 100, 50, 128];
        }
        let overlay_png = encode_png(6, 6, &overlay_rgba).expect("encode overlay");

        composite_png_overlay(
            &mut base,
            base_w,
            base_h,
            &overlay_png,
            2,
            2,
            6,
            6,
            &[(3, 3, 2, 2)],
        )
        .expect("composite overlay");

        let px = |buf: &[u8], x: u32, y: u32| -> [u8; 4] {
            let i = ((y * base_w + x) * 4) as usize;
            [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
        };

        assert_eq!(px(&base, 2, 2), [10, 20, 30, 255]);
        assert_eq!(px(&base, 5, 5), [10, 20, 30, 255]);
        let blended = px(&base, 3, 3);
        assert!(blended[0] > 90 && blended[0] < 120, "unexpected r: {blended:?}");
        assert!(blended[1] > 50 && blended[1] < 70, "unexpected g: {blended:?}");
        assert!(blended[2] > 30 && blended[2] < 50, "unexpected b: {blended:?}");
        assert_eq!(blended[3], 255);

        let untouched_base = base.clone();
        composite_png_overlay(&mut base, base_w, base_h, &overlay_png, 0, 0, 6, 6, &[])
            .expect("empty clips");
        assert_eq!(base, untouched_base);
    }

    #[test]
    fn gif_encoder_handles_resize_and_writes_valid_gif() {
        let path = temp_path("test.gif");
        let mut enc = VideoEncoder::start_gif(16, 16, path.clone()).expect("start_gif");
        let frame1 = vec![255u8; 16 * 16 * 4];
        let mut frame2 = vec![0u8; 24 * 12 * 4];
        for px in frame2.as_chunks_mut::<4>().0 {
            *px = [20, 120, 220, 255];
        }
        enc.push_frame(&frame1, 16, 16).expect("push frame1");
        enc.push_frame(&frame2, 24, 12).expect("push resized frame2");
        let out = enc.finish().expect("finish gif");
        assert_eq!(out, path);

        let bytes = std::fs::read(&out).expect("read gif");
        assert!(bytes.starts_with(b"GIF8"));
        let _ = std::fs::remove_file(&out);
    }

    #[test]
    fn video_encoder_start_encodes_three_frames() {
        let mp4_path = temp_path("test.mp4");
        let gif_path = temp_path("fallback.gif");
        let (mut enc, format, out_path) =
            VideoEncoder::start(64, 48, mp4_path.clone(), gif_path.clone()).expect("start");
        for i in 0..3u8 {
            let mut frame = vec![0u8; 64 * 48 * 4];
            for px in frame.as_chunks_mut::<4>().0 {
                *px = [i * 80, 100, 200 - i * 40, 255];
            }
            enc.push_frame(&frame, 64, 48).expect("push frame");
        }
        let finished = enc.finish().expect("finish video");
        assert_eq!(finished, out_path);
        match format {
            VideoFormat::Mp4 => assert_eq!(finished, mp4_path),
            VideoFormat::Gif => assert_eq!(finished, gif_path),
        }
        let meta = std::fs::metadata(&finished).expect("metadata");
        assert!(meta.len() > 0);
        let _ = std::fs::remove_file(&mp4_path);
        let _ = std::fs::remove_file(&gif_path);
    }
}
