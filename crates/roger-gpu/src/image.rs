//! Image textures for `PaintCommand::Image`.
//!
//! A paint command only names its image. The bytes come from the [`ImageResolver`] the host
//! installs, so rendering untrusted content can never open a file or a socket by itself; the
//! default resolver accepts nothing but `data:` URIs. Resolving and decoding run on a worker
//! thread and the frame draws nothing in the image's place until the texture is ready.
//!
//! ```no_run
//! # use roger_gpu::{ImageResolver, UiRenderer};
//! # use std::sync::Arc;
//! struct Attachments;
//! impl ImageResolver for Attachments {
//!     fn resolve(&self, source: &str) -> Option<Vec<u8>> {
//!         let id = source.strip_prefix("attachment:")?;
//!         std::fs::read(format!("/known/attachments/{id}")).ok()
//!     }
//! }
//! # fn demo(renderer: &mut UiRenderer, request_redraw: Arc<dyn Fn() + Send + Sync>) {
//! renderer.images_mut().set_resolver(Arc::new(Attachments));
//! renderer.images_mut().set_waker(request_redraw);
//! # }
//! ```

use base64::Engine as _;
use resvg::{tiny_skia, usvg};
use roger_core::Size;
use std::collections::HashMap;
use std::io::Cursor;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, RwLock};
use std::time::Duration;

const DEFAULT_CACHE_BYTES: usize = 128 * 1024 * 1024;
const MAX_ENCODED_BYTES: usize = 64 * 1024 * 1024;
const MAX_SOURCE_SIDE: u32 = 16_384;
const MAX_DECODE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_TEXTURE_SIDE: u32 = 2048;
const SVG_RASTER_SCALE: f32 = 2.0;

pub trait ImageResolver: Send + Sync {
    /// Turns a source into encoded image bytes. Runs on the decode thread. `None` means the
    /// source is not allowed or not found, and is remembered until [`ImageStore::forget`].
    fn resolve(&self, source: &str) -> Option<Vec<u8>>;
}

/// Accepts `data:` URIs and refuses everything else.
pub struct DataUriResolver;

impl ImageResolver for DataUriResolver {
    fn resolve(&self, source: &str) -> Option<Vec<u8>> {
        let (meta, body) = source.strip_prefix("data:")?.split_once(',')?;
        if meta.ends_with(";base64") {
            return base64::engine::general_purpose::STANDARD.decode(body).ok();
        }
        percent_decode(body)
    }
}

fn percent_decode(body: &str) -> Option<Vec<u8>> {
    let bytes = body.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Some(out)
}

pub struct DecodedImage {
    pub natural: Size,
    pub width: u32,
    pub height: u32,
    /// Straight-alpha RGBA, full size first and then each mip level.
    pub levels: Vec<Vec<u8>>,
}

impl DecodedImage {
    fn byte_len(&self) -> usize {
        self.levels.iter().map(Vec::len).sum()
    }
}

/// Decodes PNG, JPEG, WebP, the first frame of a GIF, or SVG.
pub fn decode(bytes: &[u8]) -> Option<DecodedImage> {
    if bytes.len() > MAX_ENCODED_BYTES {
        return None;
    }
    let (natural, rgba) = match image::guess_format(bytes) {
        Ok(format) => decode_raster(bytes, format)?,
        Err(_) => decode_svg(bytes)?,
    };
    let (width, height) = rgba.dimensions();
    let mut levels = vec![rgba.into_raw()];
    let (mut w, mut h) = (width, height);
    while w > 1 || h > 1 {
        let next = halve(levels.last()?, w, h);
        levels.push(next);
        w = (w / 2).max(1);
        h = (h / 2).max(1);
    }
    Some(DecodedImage {
        natural,
        width,
        height,
        levels,
    })
}

fn decode_raster(bytes: &[u8], format: image::ImageFormat) -> Option<(Size, image::RgbaImage)> {
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SOURCE_SIDE);
    limits.max_image_height = Some(MAX_SOURCE_SIDE);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    reader.limits(limits);
    let decoded = reader.decode().ok()?;
    let natural = Size::new(decoded.width() as f32, decoded.height() as f32);
    let fits = decoded.width().max(decoded.height()) <= MAX_TEXTURE_SIDE;
    let sized = if fits {
        decoded
    } else {
        decoded.resize(
            MAX_TEXTURE_SIDE,
            MAX_TEXTURE_SIDE,
            image::imageops::FilterType::Triangle,
        )
    };
    Some((natural, sized.into_rgba8()))
}

struct SystemUiFonts;

const SVG_FONTS: [&str; 3] = [
    "/System/Library/Fonts/SFNS.ttf",
    "/System/Library/Fonts/SFNSMono.ttf",
    "/System/Library/Fonts/Hiragino Sans GB.ttc",
];

impl usvg::FontResolver for SystemUiFonts {
    fn select_font(&self, font: &usvg::Font) -> Option<usvg::FontKey> {
        let mono = font.families().iter().any(|f| match f {
            usvg::FontFamily::Monospace => true,
            usvg::FontFamily::Named(name) => {
                let name = name.to_lowercase();
                name.contains("mono") || name.contains("courier") || name.contains("menlo")
            }
            _ => false,
        });
        Some(usvg::FontKey(u64::from(mono)))
    }

    fn select_fallback(
        &self,
        _c: char,
        _font: &usvg::Font,
        used: &[usvg::FontKey],
    ) -> Option<usvg::FontKey> {
        let cjk = usvg::FontKey(2);
        (!used.contains(&cjk)).then_some(cjk)
    }

    fn load(&self, key: usvg::FontKey) -> Option<usvg::FontData> {
        let bytes = std::fs::read(SVG_FONTS.get(key.0 as usize)?).ok()?;
        Some(usvg::FontData::new(bytes, 0))
    }
}

fn decode_svg(bytes: &[u8]) -> Option<(Size, image::RgbaImage)> {
    let options = usvg::Options {
        font_family: "system-ui".to_owned(),
        ..usvg::Options::default()
    };
    let resolvers = usvg::Resolvers {
        // why: the default resolvers read files named by the SVG, which is untrusted.
        image_href: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _, _| None),
            resolve_string: Box::new(|_, _, _| None),
        },
        font: &SystemUiFonts,
    };
    let tree = usvg::Tree::from_data(bytes, &options, &resolvers).ok()?;
    let size = tree.size();
    let longest = size.width().max(size.height());
    let scale = SVG_RASTER_SCALE.min(MAX_TEXTURE_SIDE as f32 / longest);
    let w = (size.width() * scale).ceil().max(1.0) as u32;
    let h = (size.height() * scale).ceil().max(1.0) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(w, h)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let rgba: Vec<u8> = pixmap
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    let natural = Size::new(size.width(), size.height());
    Some((natural, image::RgbaImage::from_raw(w, h, rgba)?))
}

fn halve(src: &[u8], w: u32, h: u32) -> Vec<u8> {
    let nw = (w / 2).max(1);
    let nh = (h / 2).max(1);
    let mut out = Vec::with_capacity((nw * nh * 4) as usize);
    for y in 0..nh {
        for x in 0..nw {
            let mut sum = [0u32; 4];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let sx = (x * 2 + dx).min(w - 1);
                let sy = (y * 2 + dy).min(h - 1);
                let at = ((sy * w + sx) * 4) as usize;
                let a = u32::from(src[at + 3]);
                for c in 0..3 {
                    sum[c] += u32::from(src[at + c]) * a;
                }
                sum[3] += a;
            }
            let weight = sum[3].max(1);
            out.extend([
                (sum[0] / weight) as u8,
                (sum[1] / weight) as u8,
                (sum[2] / weight) as u8,
                (sum[3] / 4) as u8,
            ]);
        }
    }
    out
}

enum Entry {
    Pending,
    Failed,
    Ready(Texture),
}

pub(crate) struct Texture {
    pub bind_group: wgpu::BindGroup,
    pub width: u32,
    pub height: u32,
    bytes: usize,
    last_used: u64,
}

type Waker = Arc<dyn Fn() + Send + Sync>;
type Job = (String, Arc<dyn ImageResolver>, Option<Waker>);

/// Natural sizes of the images decoded so far. Cheap to clone and safe to read while building
/// a view.
#[derive(Clone, Default)]
pub struct ImageSizes(Arc<RwLock<HashMap<String, Size>>>);

impl ImageSizes {
    pub fn get(&self, source: &str) -> Option<Size> {
        self.0.read().ok()?.get(source).copied()
    }
}

pub struct ImageStore {
    resolver: Arc<dyn ImageResolver>,
    waker: Option<Waker>,
    jobs: Option<Sender<Job>>,
    done_tx: Sender<(String, Option<DecodedImage>)>,
    done: Receiver<(String, Option<DecodedImage>)>,
    entries: HashMap<String, Entry>,
    in_flight: usize,
    changed: bool,
    sizes: ImageSizes,
    max_bytes: usize,
    used_bytes: usize,
    frame: u64,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    blank: wgpu::BindGroup,
}

impl ImageStore {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("roger_image_bind_group_layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("roger_image_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let blank_texture = create_texture(device, 1, 1, 1);
        let blank = bind(device, &layout, &sampler, &blank_texture);
        let (done_tx, done) = channel();
        Self {
            resolver: Arc::new(DataUriResolver),
            waker: None,
            jobs: None,
            done_tx,
            done,
            entries: HashMap::new(),
            in_flight: 0,
            changed: false,
            sizes: ImageSizes::default(),
            max_bytes: DEFAULT_CACHE_BYTES,
            used_bytes: 0,
            frame: 0,
            layout,
            sampler,
            blank,
        }
    }

    pub(crate) fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    pub(crate) fn blank(&self) -> &wgpu::BindGroup {
        &self.blank
    }

    pub fn set_resolver(&mut self, resolver: Arc<dyn ImageResolver>) {
        self.resolver = resolver;
        self.entries.retain(|_, e| matches!(e, Entry::Ready(_)));
    }

    /// Called from the decode thread after each image, so the host can request a redraw.
    pub fn set_waker(&mut self, waker: Waker) {
        self.waker = Some(waker);
    }

    pub fn set_max_bytes(&mut self, max_bytes: usize) {
        self.max_bytes = max_bytes;
    }

    pub fn used_bytes(&self) -> usize {
        self.used_bytes
    }

    pub fn sizes(&self) -> ImageSizes {
        self.sizes.clone()
    }

    pub fn has_failed(&self, source: &str) -> bool {
        matches!(self.entries.get(source), Some(Entry::Failed))
    }

    /// Drops what is known about `source` so the next frame resolves it again.
    pub fn forget(&mut self, source: &str) {
        if let Some(Entry::Ready(t)) = self.entries.remove(source) {
            self.used_bytes -= t.bytes;
        }
    }

    /// Starts loading an image before it is painted, for example to learn its size.
    pub fn prefetch(&mut self, source: &str) {
        if self.entries.contains_key(source) {
            return;
        }
        self.entries.insert(source.to_owned(), Entry::Pending);
        self.in_flight += 1;
        let done = &self.done_tx;
        let jobs = self.jobs.get_or_insert_with(|| spawn_worker(done.clone()));
        jobs.send((source.to_owned(), Arc::clone(&self.resolver), self.waker.clone()))
            .expect("the image worker lives as long as its job queue");
    }

    /// Blocks until every requested image has been decoded or has failed. For screenshots.
    pub fn wait_idle(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, timeout: Duration) {
        while self.in_flight > 0 {
            let Ok((source, image)) = self.done.recv_timeout(timeout) else {
                return;
            };
            self.finish(device, queue, source, image);
        }
    }

    pub(crate) fn begin_frame(&mut self) {
        self.frame += 1;
    }

    pub(crate) fn poll(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> bool {
        while let Ok((source, image)) = self.done.try_recv() {
            self.finish(device, queue, source, image);
        }
        std::mem::take(&mut self.changed)
    }

    pub(crate) fn texture(&mut self, source: &str) -> Option<&Texture> {
        self.prefetch(source);
        match self.entries.get_mut(source) {
            Some(Entry::Ready(t)) => {
                t.last_used = self.frame;
                Some(t)
            }
            _ => None,
        }
    }

    fn finish(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        source: String,
        image: Option<DecodedImage>,
    ) {
        self.in_flight -= 1;
        self.changed = true;
        if !matches!(self.entries.get(&source), Some(Entry::Pending)) {
            return;
        }
        let Some(image) = image else {
            self.entries.insert(source, Entry::Failed);
            return;
        };
        let texture = create_texture(device, image.width, image.height, image.levels.len() as u32);
        for (level, data) in image.levels.iter().enumerate() {
            let w = (image.width >> level).max(1);
            let h = (image.height >> level).max(1);
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: level as u32,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * 4),
                    rows_per_image: Some(h),
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
        }
        if let Ok(mut sizes) = self.sizes.0.write() {
            sizes.insert(source.clone(), image.natural);
        }
        let bytes = image.byte_len();
        self.used_bytes += bytes;
        self.entries.insert(
            source,
            Entry::Ready(Texture {
                bind_group: bind(device, &self.layout, &self.sampler, &texture),
                width: image.width,
                height: image.height,
                bytes,
                last_used: self.frame,
            }),
        );
        self.evict();
    }

    fn evict(&mut self) {
        while self.used_bytes > self.max_bytes {
            // why: images drawn by the current frame stay, or a page larger than the cap would
            // decode the same images forever.
            let oldest = self
                .entries
                .iter()
                .filter_map(|(k, e)| match e {
                    Entry::Ready(t) if t.last_used < self.frame => Some((t.last_used, k)),
                    _ => None,
                })
                .min();
            let Some((_, key)) = oldest else {
                return;
            };
            let key = key.clone();
            self.forget(&key);
        }
    }
}

fn spawn_worker(done: Sender<(String, Option<DecodedImage>)>) -> Sender<Job> {
    let (tx, rx) = channel::<Job>();
    std::thread::Builder::new()
        .name("roger-images".into())
        .spawn(move || {
            for (source, resolver, waker) in rx {
                // why: decoders parse untrusted bytes; a panic in one must not end the worker.
                let image = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    resolver.resolve(&source).and_then(|b| decode(&b))
                }))
                .unwrap_or(None);
                if done.send((source, image)).is_err() {
                    return;
                }
                if let Some(wake) = waker {
                    wake();
                }
            }
        })
        .expect("spawn image worker");
    tx
}

fn create_texture(device: &wgpu::Device, width: u32, height: u32, mips: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("roger_image"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: mips,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    texture: &wgpu::Texture,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("roger_image_bind_group"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(
                    &texture.create_view(&wgpu::TextureViewDescriptor::default()),
                ),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageFormat;

    fn encoded(format: ImageFormat) -> Vec<u8> {
        let img = image::RgbaImage::from_fn(12, 8, |x, _| {
            image::Rgba(if x < 6 { [250, 10, 10, 255] } else { [10, 10, 250, 255] })
        });
        let mut out = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .to_rgb8()
            .write_to(&mut out, format)
            .expect("encode sample");
        out.into_inner()
    }

    #[test]
    fn decodes_each_raster_format() {
        for format in [
            ImageFormat::Png,
            ImageFormat::Jpeg,
            ImageFormat::Gif,
            ImageFormat::WebP,
        ] {
            let img = decode(&encoded(format)).unwrap_or_else(|| panic!("{format:?}"));
            assert_eq!((img.width, img.height), (12, 8));
            assert_eq!(img.levels.len(), 4);
            assert!(img.levels[0][0] > 200 && img.levels[0][2] < 60, "{format:?}");
        }
    }

    #[test]
    fn decodes_svg_at_double_density_without_touching_files() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"
            width="20" height="10"><rect width="20" height="10" fill="#00ff00"/>
            <image xlink:href="/etc/passwd" width="20" height="10"/><text x="1" y="8">hi</text></svg>"##;
        let img = decode(svg).expect("svg");
        assert_eq!(img.natural, Size::new(20.0, 10.0));
        assert_eq!((img.width, img.height), (40, 20));
        assert_eq!(&img.levels[0][..4], &[0, 255, 0, 255]);
    }

    #[test]
    fn default_resolver_only_reads_data_uris() {
        let r = DataUriResolver;
        assert_eq!(r.resolve("data:image/png;base64,aGk=").as_deref(), Some(&b"hi"[..]));
        assert_eq!(r.resolve("data:image/svg+xml,%3Csvg%3E").as_deref(), Some(&b"<svg>"[..]));
        for refused in ["/etc/passwd", "file:///etc/passwd", "https://example.com/a.png", "a.png"] {
            assert!(r.resolve(refused).is_none(), "{refused}");
        }
    }

    #[test]
    fn garbage_and_oversized_headers_fail_cleanly() {
        assert!(decode(b"not an image").is_none());
        let mut png = encoded(ImageFormat::Png);
        png[16..20].copy_from_slice(&0x00ff_ffffu32.to_be_bytes());
        assert!(decode(&png).is_none());
        png.truncate(20);
        assert!(decode(&png).is_none());
    }

    struct Solid;
    impl ImageResolver for Solid {
        fn resolve(&self, source: &str) -> Option<Vec<u8>> {
            source.starts_with("ok").then(|| encoded(ImageFormat::Png))
        }
    }

    #[test]
    fn cache_keeps_images_of_the_current_frame_and_evicts_older_ones() {
        let gpu = crate::GpuDevice::new_headless().expect("device");
        let mut store = ImageStore::new(&gpu.device);
        store.set_resolver(Arc::new(Solid));
        store.set_max_bytes(900);
        let wait = Duration::from_secs(5);

        store.begin_frame();
        assert!(store.texture("ok-1").is_none());
        store.texture("bad");
        store.wait_idle(&gpu.device, &gpu.queue, wait);
        assert!(store.texture("ok-1").is_some());
        assert!(store.has_failed("bad"));
        assert_eq!(store.sizes().get("ok-1"), Some(Size::new(12.0, 8.0)));

        store.begin_frame();
        store.texture("ok-2");
        store.wait_idle(&gpu.device, &gpu.queue, wait);
        assert!(store.used_bytes() <= 900);
        assert!(matches!(store.entries.get("ok-2"), Some(Entry::Ready(_))));
        assert!(!store.entries.contains_key("ok-1"));
    }
}
