use roger_core::{FaceGlyph, FontKind, FontWeight, GlyphRasterizer, IconKind, RasterizedGlyph};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

#[derive(Default)]
struct FxHasher(u64);

impl Hasher for FxHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        let (chunks, rem) = bytes.as_chunks::<8>();
        for &chunk in chunks {
            self.write_u64(u64::from_ne_bytes(chunk));
        }
        for &b in rem {
            self.0 = (self.0.rotate_left(5) ^ u64::from(b)).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }
    fn write_u64(&mut self, i: u64) {
        self.0 = (self.0.rotate_left(5) ^ i).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    fn write_u32(&mut self, i: u32) {
        self.write_u64(u64::from(i));
    }
    fn write_u16(&mut self, i: u16) {
        self.write_u64(u64::from(i));
    }
    fn write_u8(&mut self, i: u8) {
        self.write_u64(u64::from(i));
    }
}

type FxMap<K, V> = HashMap<K, V, BuildHasherDefault<FxHasher>>;

pub const ATLAS_SIZE: u32 = 2048;
const COLOR_ATLAS_SIZE: u32 = 1024;
const PADDING: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GlyphKey {
    pub ch: char,
    pub font: FontKind,
    pub weight: FontWeight,
    pub px_size_q4: u16,
    pub subpixel_x: u8,
    pub shaped: Option<FaceGlyph>,
}

#[derive(Debug, Clone, Copy)]
pub struct CachedGlyph {
    pub uv_rect: [f32; 4],
    pub width: u32,
    pub height: u32,
    pub offset_x: f32,
    pub offset_y: f32,
    pub is_color: bool,
}

struct Shelf {
    y: u32,
    height: u32,
    cursor_x: u32,
}

struct Packer {
    size: u32,
    shelves: Vec<Shelf>,
    next_y: u32,
}

impl Packer {
    fn new(size: u32) -> Self {
        Self {
            size,
            shelves: Vec::new(),
            next_y: PADDING,
        }
    }

    fn clear(&mut self) {
        self.shelves.clear();
        self.next_y = PADDING;
    }

    fn allocate(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        if w == 0 || h == 0 || w + PADDING * 2 > self.size || h + PADDING * 2 > self.size {
            return None;
        }
        let alloc_w = w + PADDING;
        let alloc_h = h + PADDING;

        let mut best_idx: Option<usize> = None;
        let mut best_waste = u32::MAX;
        for (idx, shelf) in self.shelves.iter().enumerate() {
            if shelf.height >= h && shelf.cursor_x + alloc_w <= self.size {
                let waste = shelf.height - h;
                if waste < best_waste {
                    best_waste = waste;
                    best_idx = Some(idx);
                }
            }
        }

        if let Some(idx) = best_idx {
            let shelf = &mut self.shelves[idx];
            let x = shelf.cursor_x;
            let y = shelf.y;
            shelf.cursor_x += alloc_w;
            return Some((x, y));
        }

        if self.next_y + alloc_h > self.size {
            return None;
        }

        let y = self.next_y;
        self.next_y += alloc_h;
        self.shelves.push(Shelf {
            y,
            height: h,
            cursor_x: PADDING + alloc_w,
        });
        Some((PADDING, y))
    }
}

pub struct GlyphAtlas {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    color_texture: wgpu::Texture,
    color_view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    mask: Packer,
    color: Packer,
    cache: FxMap<GlyphKey, Option<CachedGlyph>>,
    icon_cache: FxMap<(IconKind, u16), Option<CachedGlyph>>,
    sprite_cache: FxMap<u16, Option<CachedGlyph>>,
    evictions: u64,
}

fn create_texture(
    device: &wgpu::Device,
    label: &str,
    format: wgpu::TextureFormat,
    size: u32,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

impl GlyphAtlas {
    pub fn new(device: &wgpu::Device) -> Self {
        let texture = create_texture(
            device,
            "roger_glyph_atlas",
            wgpu::TextureFormat::R8Unorm,
            ATLAS_SIZE,
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let color_texture = create_texture(
            device,
            "roger_color_glyph_atlas",
            wgpu::TextureFormat::Rgba8Unorm,
            COLOR_ATLAS_SIZE,
        );
        let color_view = color_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("roger_glyph_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        Self {
            texture,
            view,
            color_texture,
            color_view,
            sampler,
            mask: Packer::new(ATLAS_SIZE),
            color: Packer::new(COLOR_ATLAS_SIZE),
            cache: FxMap::default(),
            icon_cache: FxMap::default(),
            sprite_cache: FxMap::default(),
            evictions: 0,
        }
    }

    pub fn view(&self) -> &wgpu::TextureView {
        &self.view
    }

    pub fn color_view(&self) -> &wgpu::TextureView {
        &self.color_view
    }

    pub fn sampler(&self) -> &wgpu::Sampler {
        &self.sampler
    }

    /// why: a rise means every rectangle handed out before is now invalid.
    pub fn evictions(&self) -> u64 {
        self.evictions
    }

    pub fn clear(&mut self) {
        self.mask.clear();
        self.color.clear();
        self.cache.clear();
        self.icon_cache.clear();
        self.sprite_cache.clear();
        self.evictions += 1;
    }

    pub fn allocate(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        self.mask.allocate(w, h)
    }

    pub fn get_or_insert(
        &mut self,
        queue: &wgpu::Queue,
        key: GlyphKey,
        rasterizer: &dyn GlyphRasterizer,
    ) -> Option<CachedGlyph> {
        if key.ch == ' ' && key.shaped.is_none() {
            return None;
        }
        if let Some(entry) = self.cache.get(&key) {
            return *entry;
        }

        let rasterized = match key.shaped {
            Some(shaped) => rasterizer.rasterize_shaped_subpixel(
                shaped,
                key.weight,
                key.px_size_q4,
                key.subpixel_x,
            ),
            None => rasterizer.rasterize_glyph_subpixel(
                key.ch,
                key.font,
                key.weight,
                key.px_size_q4,
                key.subpixel_x,
            ),
        };
        let usable = rasterized.filter(|r| {
            let texel = if r.is_color { 4 } else { 1 };
            r.width > 0
                && r.height > 0
                && r.alpha.len() >= r.width as usize * r.height as usize * texel
        });
        let Some(glyph) = usable else {
            self.cache.insert(key, None);
            return None;
        };

        let slot = self.allocate_for(&glyph).or_else(|| {
            self.clear();
            self.allocate_for(&glyph)
        });
        let cached = slot.map(|(x, y)| self.upload(queue, x, y, &glyph));
        self.cache.insert(key, cached);
        cached
    }

    pub fn get_or_insert_icon(
        &mut self,
        queue: &wgpu::Queue,
        icon: IconKind,
        px_size: u16,
        rasterize: impl FnOnce(IconKind, u16) -> Option<RasterizedGlyph>,
    ) -> Option<CachedGlyph> {
        let key = (icon, px_size);
        if let Some(entry) = self.icon_cache.get(&key) {
            return *entry;
        }
        let usable = rasterize(icon, px_size).filter(|r| {
            let texel = if r.is_color { 4 } else { 1 };
            r.width > 0
                && r.height > 0
                && r.alpha.len() >= r.width as usize * r.height as usize * texel
        });
        let Some(glyph) = usable else {
            self.icon_cache.insert(key, None);
            return None;
        };
        let slot = self.allocate_for(&glyph).or_else(|| {
            self.clear();
            self.allocate_for(&glyph)
        });
        let cached = slot.map(|(x, y)| self.upload(queue, x, y, &glyph));
        self.icon_cache.insert(key, cached);
        cached
    }

    pub fn get_or_insert_sprite(
        &mut self,
        queue: &wgpu::Queue,
        px_size: u16,
        rasterize: impl FnOnce(u16) -> Option<RasterizedGlyph>,
    ) -> Option<CachedGlyph> {
        if let Some(entry) = self.sprite_cache.get(&px_size) {
            return *entry;
        }
        let usable = rasterize(px_size).filter(|r| {
            let texel = if r.is_color { 4 } else { 1 };
            r.width > 0
                && r.height > 0
                && r.alpha.len() >= r.width as usize * r.height as usize * texel
        });
        let Some(glyph) = usable else {
            self.sprite_cache.insert(px_size, None);
            return None;
        };
        let slot = self.allocate_for(&glyph).or_else(|| {
            self.clear();
            self.allocate_for(&glyph)
        });
        let cached = slot.map(|(x, y)| self.upload(queue, x, y, &glyph));
        self.sprite_cache.insert(px_size, cached);
        cached
    }

    fn allocate_for(&mut self, glyph: &RasterizedGlyph) -> Option<(u32, u32)> {
        if glyph.is_color {
            self.color.allocate(glyph.width, glyph.height)
        } else {
            self.mask.allocate(glyph.width, glyph.height)
        }
    }

    fn upload(
        &mut self,
        queue: &wgpu::Queue,
        x: u32,
        y: u32,
        glyph: &RasterizedGlyph,
    ) -> CachedGlyph {
        let w = glyph.width;
        let h = glyph.height;
        let (texture, texel, size) = if glyph.is_color {
            (&self.color_texture, 4, COLOR_ATLAS_SIZE)
        } else {
            (&self.texture, 1, ATLAS_SIZE)
        };

        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            &glyph.alpha[..(w * h * texel) as usize],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * texel),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );

        let inv = 1.0 / size as f32;
        CachedGlyph {
            uv_rect: [
                x as f32 * inv,
                y as f32 * inv,
                (x + w) as f32 * inv,
                (y + h) as f32 * inv,
            ],
            width: w,
            height: h,
            offset_x: glyph.offset_x,
            offset_y: glyph.offset_y,
            is_color: glyph.is_color,
        }
    }
}
