use roger_core::{FontKind, FontWeight, GlyphRasterizer};
use std::collections::HashMap;

pub const ATLAS_SIZE: u32 = 2048;
const PADDING: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GlyphKey {
    pub ch: char,
    pub font: FontKind,
    pub weight: FontWeight,
    pub px_size: u16,
}

#[derive(Debug, Clone, Copy)]
pub struct CachedGlyph {
    pub uv_rect: [f32; 4],
    pub width: u32,
    pub height: u32,
    pub offset_x: f32,
    pub offset_y: f32,
}

struct Shelf {
    y: u32,
    height: u32,
    cursor_x: u32,
}

pub struct GlyphAtlas {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    shelves: Vec<Shelf>,
    next_y: u32,
    cache: HashMap<GlyphKey, Option<CachedGlyph>>,
}

impl GlyphAtlas {
    pub fn new(device: &wgpu::Device) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("roger_glyph_atlas"),
            size: wgpu::Extent3d {
                width: ATLAS_SIZE,
                height: ATLAS_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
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
            sampler,
            shelves: Vec::new(),
            next_y: PADDING,
            cache: HashMap::new(),
        }
    }

    pub fn view(&self) -> &wgpu::TextureView {
        &self.view
    }

    pub fn sampler(&self) -> &wgpu::Sampler {
        &self.sampler
    }

    pub fn clear(&mut self) {
        self.shelves.clear();
        self.next_y = PADDING;
        self.cache.clear();
    }

    pub fn allocate(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        if w == 0 || h == 0 || w + PADDING * 2 > ATLAS_SIZE || h + PADDING * 2 > ATLAS_SIZE {
            return None;
        }
        let alloc_w = w + PADDING;
        let alloc_h = h + PADDING;

        let mut best_idx: Option<usize> = None;
        let mut best_waste = u32::MAX;
        for (idx, shelf) in self.shelves.iter().enumerate() {
            if shelf.height >= h && shelf.cursor_x + alloc_w <= ATLAS_SIZE {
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

        if self.next_y + alloc_h > ATLAS_SIZE {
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

    pub fn get_or_insert(
        &mut self,
        queue: &wgpu::Queue,
        key: GlyphKey,
        rasterizer: &dyn GlyphRasterizer,
    ) -> Option<CachedGlyph> {
        if let Some(entry) = self.cache.get(&key) {
            return *entry;
        }

        let Some(rasterized) =
            rasterizer.rasterize_glyph(key.ch, key.font, key.weight, key.px_size)
        else {
            self.cache.insert(key, None);
            return None;
        };

        if rasterized.width == 0 || rasterized.height == 0 {
            self.cache.insert(key, None);
            return None;
        }

        let needed = (rasterized.width as usize).saturating_mul(rasterized.height as usize);
        if rasterized.alpha.len() < needed {
            self.cache.insert(key, None);
            return None;
        }

        let Some((x, y)) = self.allocate(rasterized.width, rasterized.height) else {
            self.clear();
            let (x, y) = self.allocate(rasterized.width, rasterized.height)?;
            return self.upload_and_cache(queue, key, x, y, &rasterized);
        };

        self.upload_and_cache(queue, key, x, y, &rasterized)
    }

    fn upload_and_cache(
        &mut self,
        queue: &wgpu::Queue,
        key: GlyphKey,
        x: u32,
        y: u32,
        rasterized: &roger_core::RasterizedGlyph,
    ) -> Option<CachedGlyph> {
        let w = rasterized.width;
        let h = rasterized.height;
        let byte_len = (w as usize) * (h as usize);

        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            &rasterized.alpha[..byte_len],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );

        let inv = 1.0 / ATLAS_SIZE as f32;
        let cached = CachedGlyph {
            uv_rect: [
                x as f32 * inv,
                y as f32 * inv,
                (x + w) as f32 * inv,
                (y + h) as f32 * inv,
            ],
            width: w,
            height: h,
            offset_x: rasterized.offset_x,
            offset_y: rasterized.offset_y,
        };
        self.cache.insert(key, Some(cached));
        Some(cached)
    }
}
