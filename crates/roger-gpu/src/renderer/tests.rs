use super::*;
use crate::{orbit25, GlyphAtlas, GpuDevice, OffscreenRenderer, ATLAS_SIZE};
use roger_core::{
    Border, CornerRadii, FontKind, FontWeight, IconKind, ObjectFit, PixelSpriteKind, Point,
    PositionedGlyph, RasterizedGlyph, Rect, RichText, Shadow, Size, Stroke, TextStyle, VectorPath,
};
use std::sync::Arc;

struct TestBlockRasterizer;

impl GlyphRasterizer for TestBlockRasterizer {
    fn layout_text(
        &self,
        text: &str,
        style: &TextStyle,
        bounds: Rect,
        scale_factor: f32,
    ) -> Vec<PositionedGlyph> {
        let px_size = (style.size * scale_factor).round().max(8.0) as u16;
        let step = style.size * 0.65;
        let baseline = bounds.y + style.size;
        text.chars()
            .enumerate()
            .map(|(i, ch)| PositionedGlyph {
                ch,
                font: style.font,
                weight: style.weight,
                px_size,
                x: bounds.x + i as f32 * step,
                y: baseline,
                shaped: None,
            })
            .collect()
    }

    fn rasterize_glyph(
        &self,
        ch: char,
        _font: FontKind,
        _weight: FontWeight,
        px_size: u16,
    ) -> Option<RasterizedGlyph> {
        if ch.is_whitespace() {
            return None;
        }
        let w = (u32::from(px_size) / 2).max(4);
        let h = (u32::from(px_size) * 3 / 4).max(6);
        Some(RasterizedGlyph {
            width: w,
            height: h,
            offset_x: 0.0,
            offset_y: -(h as f32),
            advance: (w + 2) as f32,
            alpha: vec![255u8; (w * h) as usize],
            is_color: false,
        })
    }
}

fn pixel_at(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let idx = ((y * width + x) * 4) as usize;
    [rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]]
}

#[test]
fn offscreen_renders_card_shadow_orbit_icon_text_and_png() {
    let mut offscreen = OffscreenRenderer::new().expect("Metal offscreen init");
    let bg = Color::parse_css("#08090a").unwrap();
    let indigo = Color::parse_css("#5e6ad2").unwrap();
    let border_col = Color::parse_css("#ffffff").unwrap().with_alpha(0.5);

    let mut list = PaintList::default();
    list.push(PaintCommand::Rect {
        bounds: Rect::new(40.0, 40.0, 140.0, 90.0),
        radii: CornerRadii::all(12.0),
        fill: indigo,
        border: Some(Border::new(2.0, border_col)),
        shadow: Some(Shadow {
            offset_x: 0.0,
            offset_y: 8.0,
            blur: 16.0,
            spread: 0.0,
            color: Color::rgba(0.0, 0.0, 0.0, 0.55),
        }),
    });
    list.push(PaintCommand::Icon {
        bounds: Rect::new(56.0, 56.0, 20.0, 20.0),
        icon: IconKind::Sparkle,
        color: Color::WHITE,
        rotation: 0.0,
    });
    list.push(PaintCommand::Text {
        bounds: Rect::new(84.0, 56.0, 80.0, 24.0),
        text: "ROGER".to_string(),
        style: TextStyle {
            size: 14.0,
            color: Color::WHITE,
            ..TextStyle::default()
        },
    });
    list.push(PaintCommand::Orbit25 {
        bounds: Rect::new(200.0, 30.0, 140.0, 140.0),
        time_sec: 1.25,
        active_workers: 4,
        dark_mode: true,
        accent: indigo,
        scene: roger_core::OrbitSceneParams::default(),
    });

    let rasterizer = TestBlockRasterizer;
    let viewport = Size::new(360.0, 200.0);
    let (w, h, rgba) = offscreen
        .render_rgba(&list, &rasterizer, viewport, 1.0, bg)
        .expect("offscreen render_rgba");
    assert_eq!((w, h), (360, 200));
    assert_eq!(rgba.len(), (w * h * 4) as usize);

    let bg_px = pixel_at(&rgba, w, 5, 5);
    assert_eq!(bg_px, [0x08, 0x09, 0x0a, 0xff]);

    let card_px = pixel_at(&rgba, w, 110, 105);
    assert_eq!(card_px, [0x5e, 0x6a, 0xd2, 0xff]);

    let text_px = pixel_at(&rgba, w, 87, 65);
    assert_eq!(text_px, [0xff, 0xff, 0xff, 0xff]);

    let orbit_center_px = pixel_at(&rgba, w, 270, 100);
    assert_ne!(orbit_center_px, bg_px);

    let png_bytes = offscreen
        .render_png_bytes(&list, &rasterizer, viewport, 1.0, bg)
        .expect("render_png_bytes");
    assert!(png_bytes.len() > 100);
    assert_eq!(&png_bytes[..8], b"\x89PNG\r\n\x1a\n");
}

#[test]
fn clip_rect_discards_pixels_outside_bounds() {
    let mut offscreen = OffscreenRenderer::new().expect("Metal offscreen init");
    let bg = Color::parse_css("#08090a").unwrap();
    let indigo = Color::parse_css("#5e6ad2").unwrap();

    let mut list = PaintList::default();
    list.push(PaintCommand::PushClip {
        bounds: Rect::new(20.0, 20.0, 40.0, 40.0),
    });
    list.push(PaintCommand::Rect {
        bounds: Rect::new(0.0, 0.0, 100.0, 100.0),
        radii: CornerRadii::zero(),
        fill: indigo,
        border: None,
        shadow: None,
    });
    list.push(PaintCommand::PopClip);

    let (w, _h, rgba) = offscreen
        .render_rgba(
            &list,
            &TestBlockRasterizer,
            Size::new(100.0, 100.0),
            1.0,
            bg,
        )
        .expect("clip render");

    assert_eq!(pixel_at(&rgba, w, 40, 40), [0x5e, 0x6a, 0xd2, 0xff]);
    assert_eq!(pixel_at(&rgba, w, 10, 10), [0x08, 0x09, 0x0a, 0xff]);
    assert_eq!(pixel_at(&rgba, w, 80, 80), [0x08, 0x09, 0x0a, 0xff]);
}

#[test]
fn srgb_target_preserves_exact_hex_colors() {
    let gpu = GpuDevice::new_headless().expect("Metal device");
    let mut renderer = UiRenderer::new(&gpu.device, &gpu.queue);
    let bg = Color::parse_css("#08090a").unwrap();
    let indigo = Color::parse_css("#5e6ad2").unwrap();

    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let width = 64u32;
    let height = 64u32;
    let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("srgb_test_target"),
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
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());

    let mut list = PaintList::default();
    list.push(PaintCommand::Rect {
        bounds: Rect::new(16.0, 16.0, 32.0, 32.0),
        radii: CornerRadii::zero(),
        fill: indigo,
        border: None,
        shadow: None,
    });

    renderer.render_to_view(
        &gpu.device,
        &gpu.queue,
        &view,
        format,
        width,
        height,
        1.0,
        bg,
        &list,
        &TestBlockRasterizer,
    );

    let padded_bpr = 256u32;
    let staging = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("srgb_readback"),
        size: u64::from(padded_bpr * height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_bpr),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit(std::iter::once(enc.finish()));

    let slice = staging.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("poll");
    rx.recv().unwrap().unwrap();
    let mapped = slice.get_mapped_range().expect("mapped range");

    let bg_px = [mapped[4], mapped[5], mapped[6], mapped[7]];
    assert_eq!(bg_px, [0x08, 0x09, 0x0a, 0xff]);

    let row_off = (32 * padded_bpr + 32 * 4) as usize;
    let card_px = [
        mapped[row_off],
        mapped[row_off + 1],
        mapped[row_off + 2],
        mapped[row_off + 3],
    ];
    assert_eq!(card_px, [0x5e, 0x6a, 0xd2, 0xff]);
}

#[test]
fn all_icons_border_shadow_and_hidpi_render_cleanly() {
    let mut offscreen = OffscreenRenderer::new().expect("Metal offscreen init");
    let bg = Color::parse_css("#e8eaef").unwrap();
    let card = Color::parse_css("#101012").unwrap();
    let border_col = Color::parse_css("#5e6ad2").unwrap();

    let all_icons = [
        IconKind::Sparkle,
        IconKind::Check,
        IconKind::X,
        IconKind::ChevronLeft,
        IconKind::ChevronRight,
        IconKind::ChevronUp,
        IconKind::ChevronDown,
        IconKind::Plus,
        IconKind::Send,
        IconKind::ArrowUp,
        IconKind::Stop,
        IconKind::Settings,
        IconKind::Folder,
        IconKind::GitBranch,
        IconKind::Bolt,
        IconKind::Sun,
        IconKind::Moon,
        IconKind::Refresh,
        IconKind::Dot,
        IconKind::AlertTriangle,
        IconKind::Info,
        IconKind::Terminal,
        IconKind::Layers,
        IconKind::Paperclip,
        IconKind::Cpu,
        IconKind::MessageSquare,
        IconKind::Flag,
        IconKind::Edit,
        IconKind::ExternalLink,
        IconKind::RotateCcw,
        IconKind::Activity,
        IconKind::Grid,
        IconKind::Share,
        IconKind::Orbit,
        IconKind::Database,
        IconKind::Lock,
        IconKind::Clock,
        IconKind::Linear,
        IconKind::CircleDot,
    ];

    let mut list = PaintList::default();
    list.push(PaintCommand::Rect {
        bounds: Rect::new(20.0, 20.0, 100.0, 60.0),
        radii: CornerRadii::all(10.0),
        fill: card,
        border: Some(Border::new(2.0, border_col)),
        shadow: Some(Shadow {
            offset_x: 0.0,
            offset_y: 8.0,
            blur: 14.0,
            spread: 0.0,
            color: Color::rgba(0.0, 0.0, 0.0, 0.45),
        }),
    });

    for (idx, icon) in all_icons.iter().enumerate() {
        let col = (idx % 10) as f32;
        let row = (idx / 10) as f32;
        list.push(PaintCommand::Icon {
            bounds: Rect::new(10.0 + col * 24.0, 110.0 + row * 24.0, 18.0, 18.0),
            icon: *icon,
            color: card,
            rotation: 0.0,
        });
    }

    let viewport = Size::new(260.0, 220.0);
    let (w, h, rgba) = offscreen
        .render_rgba(&list, &TestBlockRasterizer, viewport, 2.0, bg)
        .expect("hidpi render");
    assert_eq!((w, h), (520, 440));

    let center_px = pixel_at(&rgba, w, 140, 100);
    assert_eq!(center_px, [0x10, 0x10, 0x12, 0xff]);

    let border_px = pixel_at(&rgba, w, 140, 41);
    assert_eq!(border_px, [0x5e, 0x6a, 0xd2, 0xff]);

    let shadow_px = pixel_at(&rgba, w, 140, 168);
    assert!(shadow_px[0] < 0xe0);

    for (idx, icon) in all_icons.iter().enumerate() {
        let col = (idx % 10) as u32;
        let row = (idx / 10) as u32;
        let x0 = (10 + col * 24) * 2;
        let y0 = (110 + row * 24) * 2;
        let mut non_bg = 0u32;
        for y in y0..(y0 + 36) {
            for x in x0..(x0 + 36) {
                if pixel_at(&rgba, w, x, y) != [0xe8, 0xea, 0xef, 0xff] {
                    non_bg += 1;
                }
            }
        }
        assert!(non_bg > 10, "icon {:?} produced too few pixels", icon);
    }
}

#[test]
fn glyph_atlas_shelf_allocator_packs_without_overlap() {
    let gpu = GpuDevice::new_headless().expect("Metal device");
    let mut atlas = GlyphAtlas::new(&gpu.device);
    let a = atlas.allocate(16, 20).expect("alloc a");
    let b = atlas.allocate(16, 20).expect("alloc b");
    assert_eq!(a.1, b.1);
    assert!(b.0 >= a.0 + 16);
    assert!(atlas.allocate(0, 10).is_none());
    assert!(atlas.allocate(ATLAS_SIZE, ATLAS_SIZE).is_none());
}

#[test]
fn radial_glow_and_pixel_sprites_render_smoothly_and_crisply() {
    let mut offscreen = OffscreenRenderer::new().expect("Metal offscreen init");
    let bg = Color::parse_css("#08090a").unwrap();
    let glow_col = Color::parse_css("#5e6ad2").unwrap().with_alpha(0.6);

    let mut list = PaintList::default();
    list.push(PaintCommand::RadialGlow {
        bounds: Rect::new(0.0, 0.0, 320.0, 160.0),
        center: Point::new(160.0, 40.0),
        radius_x: 120.0,
        radius_y: 60.0,
        color: glow_col,
    });
    list.push(PaintCommand::PixelArt {
        bounds: Rect::new(12.0, 110.0, 20.0, 20.0),
        sprite: PixelSpriteKind::RogerAppIcon,
    });
    for idx in 0..8u8 {
        list.push(PaintCommand::PixelArt {
            bounds: Rect::new(44.0 + f32::from(idx) * 28.0, 110.0, 22.0, 22.0),
            sprite: PixelSpriteKind::CrewBot(idx),
        });
    }

    let (w, h, rgba) = offscreen
        .render_rgba(&list, &TestBlockRasterizer, Size::new(320.0, 160.0), 1.0, bg)
        .expect("radial glow + pixel art render");
    assert_eq!((w, h), (320, 160));

    let center_glow = pixel_at(&rgba, w, 160, 40);
    let mid_glow = pixel_at(&rgba, w, 160, 70);
    let far_px = pixel_at(&rgba, w, 10, 150);
    assert!(center_glow[2] > mid_glow[2]);
    assert!(mid_glow[2] > far_px[2]);
    assert_eq!(far_px, [0x08, 0x09, 0x0a, 0xff]);

    let mut roger_gold_hits = 0u32;
    for y in 110..130 {
        for x in 12..32 {
            let px = pixel_at(&rgba, w, x, y);
            if px[0] > 0xc0 && px[1] > 0x80 && px[2] < 0x50 {
                roger_gold_hits += 1;
            }
        }
    }
    assert!(roger_gold_hits > 20, "RogerAppIcon missing gold pixels");

    for idx in 0..8u32 {
        let x0 = 44 + idx * 28;
        let mut non_bg = 0u32;
        for y in 110..132 {
            for x in x0..(x0 + 22) {
                if pixel_at(&rgba, w, x, y) != [0x08, 0x09, 0x0a, 0xff] {
                    non_bg += 1;
                }
            }
        }
        assert!(non_bg > 40, "CrewBot({idx}) produced too few pixels");
    }
}

#[test]
fn orbit25_full_viewport_stays_under_quad_budget() {
    let mut instances = Vec::new();
    let mut cache = orbit25::Orbit25Cache::new();
    let bounds = Rect::new(0.0, 0.0, 1280.0, 800.0);
    let clip = [0.0, 0.0, 2560.0, 1600.0];
    let accent = Color::parse_css("#5e6ad2").unwrap();

    let scene = roger_core::OrbitSceneParams::default();
    orbit25::emit_orbit25(
        &mut instances,
        &mut cache,
        clip,
        bounds,
        2.0,
        2.4,
        6,
        true,
        accent,
        &scene,
    );
    assert!(
        instances.len() < 12_000,
        "orbit25 emitted {} quads, exceeding 12,000 budget",
        instances.len()
    );
    assert!(
        instances.len() > 800,
        "orbit25 emitted too few quads: {}",
        instances.len()
    );

    let mut light_instances = Vec::new();
    orbit25::emit_orbit25(
        &mut light_instances,
        &mut cache,
        clip,
        bounds,
        2.0,
        2.4,
        6,
        false,
        accent,
        &scene,
    );
    assert!(light_instances.len() < 12_000);
}

#[test]
fn orbit25_cache_is_deterministic_and_fast_at_retina() {
    let bounds = Rect::new(0.0, 0.0, 1280.0, 820.0);
    let clip = [0.0, 0.0, 2560.0, 1640.0];
    let accent = Color::parse_css("#5e6ad2").unwrap();

    let scene = roger_core::OrbitSceneParams::default();
    let mut warm_cache = orbit25::Orbit25Cache::new();
    let mut instances = Vec::with_capacity(8192);
    orbit25::emit_orbit25(
        &mut instances,
        &mut warm_cache,
        clip,
        bounds,
        2.0,
        0.0,
        6,
        true,
        accent,
        &scene,
    );

    let frames = 120usize;
    let start = std::time::Instant::now();
    for f in 1..=frames {
        instances.clear();
        orbit25::emit_orbit25(
            &mut instances,
            &mut warm_cache,
            clip,
            bounds,
            2.0,
            f as f32 / 120.0,
            6,
            true,
            accent,
            &scene,
        );
    }
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    let avg_ms = elapsed_ms / frames as f64;
    assert!(
        avg_ms < 1.5,
        "orbit25 emit_orbit25 averaged {:.3}ms/frame at 2560x1640 (target <1.5ms)",
        avg_ms
    );

    instances.clear();
    orbit25::emit_orbit25(
        &mut instances,
        &mut warm_cache,
        clip,
        bounds,
        2.0,
        3.75,
        6,
        true,
        accent,
        &scene,
    );
    let mut cold_cache = orbit25::Orbit25Cache::new();
    let mut cold_instances = Vec::with_capacity(8192);
    orbit25::emit_orbit25(
        &mut cold_instances,
        &mut cold_cache,
        clip,
        bounds,
        2.0,
        3.75,
        6,
        true,
        accent,
        &scene,
    );
    assert_eq!(instances.len(), cold_instances.len());
    assert_eq!(
        bytemuck::cast_slice::<QuadInstance, u8>(&instances),
        bytemuck::cast_slice::<QuadInstance, u8>(&cold_instances)
    );
}

#[test]
#[cfg_attr(not(target_os = "macos"), ignore = "the frame budget is set for Metal on macOS")]
fn offscreen_render_gpu_only_reuses_target_and_caches_static_frames() {
    let mut offscreen = OffscreenRenderer::new().expect("Metal offscreen init");
    let bg = Color::parse_css("#08090a").unwrap();
    let accent = Color::parse_css("#5e6ad2").unwrap();
    let viewport = Size::new(1280.0, 820.0);

    let mut static_list = PaintList::default();
    for i in 0..40 {
        let x = 24.0 + (i % 4) as f32 * 300.0;
        let y = 24.0 + (i / 4) as f32 * 76.0;
        static_list.push(PaintCommand::Rect {
            bounds: Rect::new(x, y, 280.0, 64.0),
            radii: CornerRadii::all(10.0),
            fill: accent.with_alpha(0.18),
            border: Some(Border::new(1.0, accent)),
            shadow: None,
        });
        static_list.push(PaintCommand::Text {
            bounds: Rect::new(x + 12.0, y + 12.0, 240.0, 20.0),
            text: format!("Card item {}", i),
            style: TextStyle {
                size: 13.0,
                color: Color::WHITE,
                ..TextStyle::default()
            },
        });
    }

    let q1 = offscreen
        .render_gpu_only(&static_list, &TestBlockRasterizer, viewport, 2.0, bg)
        .expect("first static gpu render");
    let q2 = offscreen
        .render_gpu_only(&static_list, &TestBlockRasterizer, viewport, 2.0, bg)
        .expect("cached static gpu render");
    assert!(q1 > 100);
    assert_eq!(q1, q2);

    let mut orbit_list = PaintList::default();
    orbit_list.push(PaintCommand::Orbit25 {
        bounds: Rect::new(0.0, 0.0, viewport.width, viewport.height),
        time_sec: 1.0,
        active_workers: 6,
        dark_mode: true,
        accent,
        scene: roger_core::OrbitSceneParams::default(),
    });
    let q_warm = offscreen
        .render_gpu_only(&orbit_list, &TestBlockRasterizer, viewport, 2.0, bg)
        .expect("orbit warm gpu render");
    assert!(q_warm > 100 && q_warm < 4_000, "unexpected orbit quad count: {q_warm}");

    let (frames, batch) = (60usize, 10usize);
    let mut fastest_ms = f64::INFINITY;
    let mut start = std::time::Instant::now();
    for f in 1..=frames {
        orbit_list.commands[0] = PaintCommand::Orbit25 {
            bounds: Rect::new(0.0, 0.0, viewport.width, viewport.height),
            time_sec: 1.0 + f as f32 / 120.0,
            active_workers: 6,
            dark_mode: true,
            accent,
            scene: roger_core::OrbitSceneParams::default(),
        };
        let count = offscreen
            .render_gpu_only(&orbit_list, &TestBlockRasterizer, viewport, 2.0, bg)
            .expect("orbit animated gpu render");
        assert!(count > 100 && count < 4_000, "unexpected orbit quad count: {count}");
        if f % batch == 0 {
            // why: tests running alongside can slow a batch, but a real slowdown slows them all.
            fastest_ms = fastest_ms.min(start.elapsed().as_secs_f64() * 1000.0 / batch as f64);
            start = std::time::Instant::now();
        }
    }
    assert!(
        fastest_ms < 5.0,
        "render_gpu_only took {fastest_ms:.3}ms/frame at best at 2560x1640"
    );
}

fn draw(offscreen: &mut OffscreenRenderer, commands: Vec<PaintCommand>, scale: f32) -> (u32, Vec<u8>) {
    let list = PaintList { commands };
    let size = Size::new(100.0, 100.0);
    offscreen
        .load_images(&list, &TestBlockRasterizer, size)
        .expect("image load");
    let (w, _, rgba) = offscreen
        .render_rgba(&list, &TestBlockRasterizer, size, scale, Color::BLACK)
        .expect("render");
    (w, rgba)
}

#[test]
fn translucent_strokes_blend_once_at_joints() {
    let mut offscreen = OffscreenRenderer::new().expect("Metal offscreen init");
    let zigzag = VectorPath::polyline([
        Point::new(10.0, 50.0),
        Point::new(50.0, 50.0),
        Point::new(50.0, 90.0),
    ]);
    let (w, rgba) = draw(
        &mut offscreen,
        vec![PaintCommand::Path {
            path: Arc::new(zigzag),
            fill: None,
            stroke: Some(Stroke::new(12.0, Color::WHITE.with_alpha(0.5))),
        }],
        1.0,
    );
    for (x, y) in [(30, 50), (49, 50), (50, 51), (52, 48), (50, 70)] {
        let px = pixel_at(&rgba, w, x, y)[0];
        assert!((i32::from(px) - 128).abs() <= 2, "({x},{y}) = {px}");
    }
    assert_eq!(pixel_at(&rgba, w, 70, 50)[0], 0);
}

#[test]
fn fills_leave_holes_empty_and_follow_transforms_and_clips() {
    let mut offscreen = OffscreenRenderer::new().expect("Metal offscreen init");
    let ring = VectorPath::default()
        .move_to(Point::new(0.0, 0.0))
        .line_to(Point::new(20.0, 0.0))
        .line_to(Point::new(20.0, 20.0))
        .line_to(Point::new(0.0, 20.0))
        .close()
        .move_to(Point::new(5.0, 5.0))
        .line_to(Point::new(5.0, 15.0))
        .line_to(Point::new(15.0, 15.0))
        .line_to(Point::new(15.0, 5.0))
        .close();
    let (w, rgba) = draw(
        &mut offscreen,
        vec![
            PaintCommand::PushTransform(Transform::new(10.0, 10.0, 2.0)),
            PaintCommand::PushClip { bounds: Rect::new(0.0, 0.0, 20.0, 16.0) },
            PaintCommand::Path {
                path: Arc::new(ring),
                fill: Some(Color::WHITE),
                stroke: None,
            },
            PaintCommand::PopClip,
            PaintCommand::PopTransform,
        ],
        1.0,
    );
    assert_eq!(pixel_at(&rgba, w, 14, 14)[0], 255);
    assert_eq!(pixel_at(&rgba, w, 30, 30)[0], 0);
    assert_eq!(pixel_at(&rgba, w, 14, 40)[0], 255);
    assert_eq!(pixel_at(&rgba, w, 30, 46)[0], 0);
    assert_eq!(pixel_at(&rgba, w, 60, 14)[0], 0);
}

#[test]
fn images_fit_round_and_keep_paint_order() {
    const SVG: &str = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='40' height='20'>\
        <rect width='20' height='20' fill='red'/><rect x='20' width='20' height='20' fill='blue'/></svg>";
    let mut offscreen = OffscreenRenderer::new().expect("Metal offscreen init");
    let image = |bounds, fit, r| PaintCommand::Image {
        bounds,
        source: SVG.into(),
        fit,
        radii: CornerRadii::all(r),
    };
    let (w, rgba) = draw(
        &mut offscreen,
        vec![
            image(Rect::new(0.0, 0.0, 40.0, 40.0), ObjectFit::Contain, 0.0),
            image(Rect::new(50.0, 0.0, 20.0, 40.0), ObjectFit::Cover, 8.0),
            PaintCommand::Rect {
                bounds: Rect::new(10.0, 15.0, 5.0, 5.0),
                radii: CornerRadii::zero(),
                fill: Color::WHITE,
                border: None,
                shadow: None,
            },
            image(Rect::new(0.0, 60.0, 40.0, 30.0), ObjectFit::Fill, 0.0),
            PaintCommand::Image {
                bounds: Rect::new(60.0, 60.0, 30.0, 30.0),
                source: "/etc/passwd".into(),
                fit: ObjectFit::Fill,
                radii: CornerRadii::zero(),
            },
        ],
        1.0,
    );
    assert_eq!(pixel_at(&rgba, w, 5, 5)[..3], [0, 0, 0]);
    assert_eq!(pixel_at(&rgba, w, 5, 20)[..3], [255, 0, 0]);
    assert_eq!(pixel_at(&rgba, w, 35, 20)[..3], [0, 0, 255]);
    assert_eq!(pixel_at(&rgba, w, 12, 17)[..3], [255, 255, 255]);
    assert_eq!(pixel_at(&rgba, w, 50, 0)[..3], [0, 0, 0]);
    assert_eq!(pixel_at(&rgba, w, 53, 20)[..3], [255, 0, 0]);
    assert_eq!(pixel_at(&rgba, w, 67, 20)[..3], [0, 0, 255]);
    assert_eq!(pixel_at(&rgba, w, 5, 62)[..3], [255, 0, 0]);
    assert_eq!(pixel_at(&rgba, w, 75, 75)[..3], [0, 0, 0]);
    assert!(offscreen.images_mut().has_failed("/etc/passwd"));
}

#[test]
fn fractional_hairline_snaps_crisply_without_blur() {
    let mut offscreen = OffscreenRenderer::new().expect("Metal offscreen init");
    let (w, rgba) = draw(
        &mut offscreen,
        vec![PaintCommand::Rect {
            bounds: Rect::new(4.0, 10.375, 40.0, 1.0),
            radii: CornerRadii::zero(),
            fill: Color::WHITE,
            border: None,
            shadow: None,
        }],
        1.0,
    );
    assert_eq!(pixel_at(&rgba, w, 20, 9)[0], 0);
    assert_eq!(pixel_at(&rgba, w, 20, 10)[0], 255);
    assert_eq!(pixel_at(&rgba, w, 20, 11)[0], 0);
}

#[test]
fn opacity_group_composites_overlapping_shapes_without_bleed() {
    let mut offscreen = OffscreenRenderer::new().expect("Metal offscreen init");
    let surface = Color::from_rgba8(236, 238, 242, 255);
    let track = Color::from_rgba8(217, 221, 229, 255);
    let thumb = Color::from_rgba8(79, 83, 90, 255);
    let (w, rgba) = draw(
        &mut offscreen,
        vec![
            PaintCommand::Rect {
                bounds: Rect::new(0.0, 0.0, 80.0, 40.0),
                radii: CornerRadii::zero(),
                fill: surface,
                border: None,
                shadow: None,
            },
            PaintCommand::PushOpacity(0.5),
            PaintCommand::Rect {
                bounds: Rect::new(10.0, 10.0, 32.0, 18.0),
                radii: CornerRadii::all(9.0),
                fill: track,
                border: None,
                shadow: None,
            },
            PaintCommand::Rect {
                bounds: Rect::new(13.0, 13.0, 12.0, 12.0),
                radii: CornerRadii::all(6.0),
                fill: thumb,
                border: None,
                shadow: None,
            },
            PaintCommand::PopOpacity,
        ],
        1.0,
    );
    let px = pixel_at(&rgba, w, 19, 19);
    assert!((i32::from(px[0]) - 157).abs() <= 1, "thumb red {:?}", px);
    assert!((i32::from(px[1]) - 160).abs() <= 1, "thumb green {:?}", px);
    assert!((i32::from(px[2]) - 166).abs() <= 1, "thumb blue {:?}", px);
}

#[test]
fn disjoint_sibling_opacity_groups_batch_into_one_group_pass() {
    let mut offscreen = OffscreenRenderer::new().expect("Metal offscreen init");
    let surface = Color::from_rgba8(236, 238, 242, 255);
    let track = Color::from_rgba8(217, 221, 229, 255);
    let thumb = Color::from_rgba8(79, 83, 90, 255);
    let mut cmds = vec![PaintCommand::Rect {
        bounds: Rect::new(0.0, 0.0, 120.0, 120.0),
        radii: CornerRadii::zero(),
        fill: surface,
        border: None,
        shadow: None,
    }];
    for row in 0..4 {
        let y = 10.0 + row as f32 * 26.0;
        cmds.push(PaintCommand::Rect {
            bounds: Rect::new(4.0, y, 40.0, 18.0),
            radii: CornerRadii::zero(),
            fill: surface,
            border: None,
            shadow: None,
        });
        cmds.push(PaintCommand::PushOpacity(0.5));
        cmds.push(PaintCommand::Rect {
            bounds: Rect::new(60.0, y, 32.0, 18.0),
            radii: CornerRadii::all(9.0),
            fill: track,
            border: None,
            shadow: None,
        });
        cmds.push(PaintCommand::Rect {
            bounds: Rect::new(63.0, y + 3.0, 12.0, 12.0),
            radii: CornerRadii::all(6.0),
            fill: thumb,
            border: None,
            shadow: None,
        });
        cmds.push(PaintCommand::PopOpacity);
    }
    let (w, rgba) = draw(&mut offscreen, cmds, 1.0);
    assert_eq!(offscreen.last_pass_count(), 1);
    for row in 0..4 {
        let py = 19 + row * 26;
        let px = pixel_at(&rgba, w, 69, py);
        assert!((i32::from(px[0]) - 157).abs() <= 1, "row {row} red {:?}", px);
        assert!((i32::from(px[1]) - 160).abs() <= 1, "row {row} green {:?}", px);
        assert!((i32::from(px[2]) - 166).abs() <= 1, "row {row} blue {:?}", px);
    }
}

#[test]
fn dashed_border_alternates_painted_and_gap_pixels() {
    let mut offscreen = OffscreenRenderer::new().expect("Metal offscreen init");
    let (w, rgba) = draw(
        &mut offscreen,
        vec![PaintCommand::Rect {
            bounds: Rect::new(10.0, 10.0, 60.0, 30.0),
            radii: CornerRadii::all(6.0),
            fill: Color::TRANSPARENT,
            border: Some(Border::dashed(1.0, Color::WHITE)),
            shadow: None,
        }],
        1.0,
    );
    let top_edge: Vec<u8> = (18..62).map(|x| pixel_at(&rgba, w, x, 10)[0]).collect();
    let lit = top_edge.iter().filter(|&&v| v > 180).count();
    let dark = top_edge.iter().filter(|&&v| v < 30).count();
    assert!(lit >= 12 && dark >= 12, "expected alternating dashes: {top_edge:?}");
}

#[test]
fn rotated_loader_icon_moves_the_arc_gap_clockwise() {
    let mut offscreen = OffscreenRenderer::new().expect("Metal offscreen init");
    let (w0, rgba0) = draw(
        &mut offscreen,
        vec![PaintCommand::Icon {
            bounds: Rect::new(10.0, 10.0, 32.0, 32.0),
            icon: IconKind::Loader2,
            color: Color::WHITE,
            rotation: 0.0,
        }],
        1.0,
    );
    let (w1, rgba1) = draw(
        &mut offscreen,
        vec![PaintCommand::Icon {
            bounds: Rect::new(10.0, 10.0, 32.0, 32.0),
            icon: IconKind::Loader2,
            color: Color::WHITE,
            rotation: std::f32::consts::PI,
        }],
        1.0,
    );
    let quad_sum = |rgba: &[u8], w: u32, x0: u32, y0: u32| -> u32 {
        let mut sum = 0u32;
        for y in y0..y0 + 16 {
            for x in x0..x0 + 16 {
                sum += u32::from(pixel_at(rgba, w, x, y)[0]);
            }
        }
        sum
    };
    let tr0 = quad_sum(&rgba0, w0, 26, 10);
    let bl0 = quad_sum(&rgba0, w0, 10, 26);
    let tr1 = quad_sum(&rgba1, w1, 26, 10);
    let bl1 = quad_sum(&rgba1, w1, 10, 26);
    assert!(tr0 < bl0, "unrotated Loader2 gap should be in top-right: tr={tr0} bl={bl0}");
    assert!(bl1 < tr1, "180-deg rotated Loader2 gap should be in bottom-left: tr={tr1} bl={bl1}");
}

#[test]
fn inline_status_pill_draws_border_icon_key_and_suffix() {
    struct PillRasterizer;
    impl GlyphRasterizer for PillRasterizer {
        fn layout_text(
            &self,
            text: &str,
            style: &TextStyle,
            bounds: Rect,
            scale_factor: f32,
        ) -> Vec<PositionedGlyph> {
            TestBlockRasterizer.layout_text(text, style, bounds, scale_factor)
        }
        fn layout_rich_glyphs(&self, text: &RichText, _max_width: f32) -> Arc<roger_core::RichLayout> {
            let mut x = 0.0f32;
            let mut glyphs = Vec::new();
            let mut boxes = Vec::new();
            let line_h = text.line_height_px();
            for (i, span) in text.spans.iter().enumerate() {
                let start_x = x;
                let pad = span.chip.map_or(0.0, |c| c.pad_x);
                let lead = span.pill.as_ref().and_then(|p| p.lead).map_or(0.0, |l| match l {
                    roger_core::PillLead::Icon { size, .. }
                    | roger_core::PillLead::Dot { size, .. } => size + 5.0,
                });
                let suffix = span.pill.as_ref().map_or(0.0, |p| {
                    if p.suffix.is_empty() {
                        0.0
                    } else {
                        5.0 + p.suffix.len() as f32 * p.suffix_size * 0.65
                    }
                });
                x += pad + lead;
                for ch in span.text.chars() {
                    glyphs.push(roger_core::RichGlyph {
                        ch,
                        shaped: None,
                        span: i as u32,
                        x,
                        y: span.size,
                    });
                    x += span.size * 0.65;
                }
                x += suffix + pad;
                if let Some(pill) = &span.pill {
                    boxes.push(roger_core::SpanBox {
                        span: i as u32,
                        rect: Rect::new(start_x, (line_h - pill.height) * 0.5, x - start_x, pill.height),
                        baseline: span.size,
                    });
                }
            }
            Arc::new(roger_core::RichLayout {
                width: x,
                height: line_h,
                line_height: line_h,
                lines: vec![roger_core::RichLine {
                    range: 0..text.plain_text().len(),
                    top: 0.0,
                    width: x,
                    clusters: Vec::new(),
                }],
                glyphs,
                boxes,
            })
        }
        fn rasterize_glyph(
            &self,
            ch: char,
            font: FontKind,
            weight: FontWeight,
            px_size: u16,
        ) -> Option<RasterizedGlyph> {
            TestBlockRasterizer.rasterize_glyph(ch, font, weight, px_size)
        }
    }

    let mut offscreen = OffscreenRenderer::new().expect("offscreen");
    let bg = Color::rgb(0.06, 0.06, 0.07);
    let border = Color::rgb(0.45, 0.45, 0.50);
    let accent = Color::rgb(0.25, 0.72, 0.95);
    let style = TextStyle {
        size: 14.0,
        line_height: 1.62,
        color: Color::WHITE,
        ..TextStyle::default()
    };
    let span = roger_core::TextSpan {
        size: 12.5,
        weight: FontWeight::Medium,
        color: Color::WHITE,
        chip: Some(roger_core::SpanChip {
            fill: Color::TRANSPARENT,
            border: Some(Border::new(1.0, border)),
            radius: 6.0,
            pad_x: 7.0,
        }),
        pill: Some(roger_core::SpanPill {
            lead: Some(roger_core::PillLead::Icon {
                kind: IconKind::TicketInProgress,
                color: accent,
                size: 13.0,
            }),
            suffix: "In progress".into(),
            suffix_color: accent,
            suffix_size: 11.5,
            height: 21.0,
        }),
        ..roger_core::TextSpan::new("RETD-28", &style)
    };
    let rich = RichText::new(&style, vec![span]);
    let mut list = PaintList::default();
    list.push(PaintCommand::RichText {
        bounds: Rect::new(10.0, 10.0, 240.0, 30.0),
        text: std::sync::Arc::new(rich),
        select: None,
    });
    let (w, _h, rgba) = offscreen
        .render_rgba(&list, &PillRasterizer, Size::new(260.0, 50.0), 1.0, bg)
        .expect("render");

    let has_blue_in = |x0: u32, x1: u32| -> bool {
        (10..34).any(|y| {
            (x0..x1).any(|x| {
                let px = pixel_at(&rgba, w, x, y);
                px[2] > 140 && i32::from(px[2]) > i32::from(px[0]) + 40
            })
        })
    };
    assert!(has_blue_in(16, 34), "leading ticket icon should render on the left");
    assert!(has_blue_in(85, 220), "trailing status suffix should render on the right");
}

#[test]
fn offscreen_clipped_commands_are_culled_before_emitting_quads() {
    let mut offscreen = OffscreenRenderer::new().expect("headless gpu");
    let mut list = PaintList::default();
    list.push(PaintCommand::PushClip {
        bounds: Rect::new(0.0, 0.0, 200.0, 100.0),
    });
    list.push(PaintCommand::Rect {
        bounds: Rect::new(10.0, 10.0, 50.0, 20.0),
        radii: CornerRadii::default(),
        fill: Color::WHITE,
        border: None,
        shadow: None,
    });
    for i in 0..200 {
        list.push(PaintCommand::Rect {
            bounds: Rect::new(10.0, 200.0 + i as f32 * 30.0, 180.0, 24.0),
            radii: CornerRadii::default(),
            fill: Color::WHITE,
            border: None,
            shadow: None,
        });
    }
    list.push(PaintCommand::PopClip);
    let quads = offscreen
        .render_gpu_only(
            &list,
            &TestBlockRasterizer,
            Size::new(200.0, 100.0),
            1.0,
            Color::BLACK,
        )
        .expect("render");
    assert_eq!(quads, 1);
}

#[test]
fn subpixel_text_bins_and_luminance_gamma_render_distinctly() {
    struct SubpixelProbeRasterizer;

    impl GlyphRasterizer for SubpixelProbeRasterizer {
        fn layout_text(
            &self,
            text: &str,
            style: &TextStyle,
            bounds: Rect,
            scale_factor: f32,
        ) -> Vec<PositionedGlyph> {
            let px_size = (style.size * scale_factor).round().max(8.0) as u16;
            text.chars()
                .enumerate()
                .map(|(i, ch)| PositionedGlyph {
                    ch,
                    font: style.font,
                    weight: style.weight,
                    px_size,
                    x: bounds.x + i as f32 * 8.25,
                    y: bounds.y + 14.0,
                    shaped: None,
                })
                .collect()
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

        fn rasterize_glyph_subpixel(
            &self,
            ch: char,
            _font: FontKind,
            _weight: FontWeight,
            _px_size_q4: u16,
            subpixel_x: u8,
        ) -> Option<RasterizedGlyph> {
            if ch.is_whitespace() {
                return None;
            }
            let frac = f32::from(subpixel_x.min(3)) * 0.25;
            let left = ((1.0 - frac) * 255.0).round() as u8;
            let right = (frac * 255.0).round() as u8;
            let mut alpha = Vec::with_capacity(2 * 8);
            for _ in 0..8 {
                alpha.push(left);
                alpha.push(right);
            }
            Some(RasterizedGlyph {
                width: 2,
                height: 8,
                offset_x: 0.0,
                offset_y: -8.0,
                advance: 8.25,
                alpha,
                is_color: false,
            })
        }
    }

    let mut offscreen = OffscreenRenderer::new().expect("headless gpu");
    let mut dark_list = PaintList::default();
    dark_list.push(PaintCommand::Text {
        bounds: Rect::new(10.0, 10.0, 80.0, 20.0),
        text: "||||".to_string(),
        style: TextStyle {
            size: 12.0,
            color: Color::WHITE,
            ..TextStyle::default()
        },
    });
    let (w, _h, dark_rgba) = offscreen
        .render_rgba(
            &dark_list,
            &SubpixelProbeRasterizer,
            Size::new(100.0, 40.0),
            1.0,
            Color::BLACK,
        )
        .expect("dark subpixel render");

    let g0 = pixel_at(&dark_rgba, w, 10, 20)[0];
    let g1_l = pixel_at(&dark_rgba, w, 18, 20)[0];
    let g1_r = pixel_at(&dark_rgba, w, 19, 20)[0];
    let g2_l = pixel_at(&dark_rgba, w, 26, 20)[0];
    let g2_r = pixel_at(&dark_rgba, w, 27, 20)[0];
    let g3_l = pixel_at(&dark_rgba, w, 34, 20)[0];
    let g3_r = pixel_at(&dark_rgba, w, 35, 20)[0];

    assert_eq!(g0, 255);
    assert!(g1_l > g1_r && g1_r > 80, "sub_x=1 should weight left>right: ({g1_l},{g1_r})");
    assert!(
        (i32::from(g2_l) - i32::from(g2_r)).abs() <= 2 && g2_l > 155,
        "sub_x=2 white-on-black should split evenly with gamma boost: ({g2_l},{g2_r})"
    );
    assert!(g3_r > g3_l && g3_l > 80, "sub_x=3 should weight right>left: ({g3_l},{g3_r})");

    let mut light_list = PaintList::default();
    light_list.push(PaintCommand::Text {
        bounds: Rect::new(10.0, 10.0, 80.0, 20.0),
        text: "||||".to_string(),
        style: TextStyle {
            size: 12.0,
            color: Color::BLACK,
            ..TextStyle::default()
        },
    });
    let (lw, _lh, light_rgba) = offscreen
        .render_rgba(
            &light_list,
            &SubpixelProbeRasterizer,
            Size::new(100.0, 40.0),
            1.0,
            Color::WHITE,
        )
        .expect("light subpixel render");
    let light_mid = pixel_at(&light_rgba, lw, 26, 20)[0];
    assert!(
        (i32::from(light_mid) - 128).abs() <= 2,
        "dark-on-light 50% coverage should preserve crisp weight without thinning: {light_mid}"
    );
}
