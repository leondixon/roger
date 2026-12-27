pub mod atlas;
pub mod icons;
pub mod image;
mod image_diff;
pub mod offscreen;
pub mod orbit25;
mod path;
pub mod robot_faces;
pub mod sprites;

pub use atlas::{CachedGlyph, GlyphAtlas, GlyphKey, ATLAS_SIZE};
pub use image::{DataUriResolver, ImageResolver, ImageSizes, ImageStore};
pub use offscreen::{encode_png, OffscreenRenderer};
pub use wgpu;

use anyhow::{Context, Result};
use bytemuck::{Pod, Zeroable};
use roger_core::{
    BorderStyle, Color, CornerRadii, GlyphRasterizer, ObjectFit, PaintCommand, PaintList, Point,
    Rect, RichText, Stroke, Transform, VectorPath,
};
use std::collections::HashMap;
use std::mem::size_of;

const INITIAL_INSTANCE_CAPACITY: usize = 1024;
const SCRATCH_W: u32 = 1024;
const SCRATCH_H: u32 = 512;
const INITIAL_SCRATCH_CAPACITY: usize = 512;
const UI_SHADER_WGSL: &str = include_str!("ui.wgsl");

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct QuadInstance {
    pub bounds: [f32; 4],
    pub clip_rect: [f32; 4],
    pub corner_radii: [f32; 4],
    pub bg_color: [f32; 4],
    pub border_color: [f32; 4],
    pub params: [f32; 4],
    pub uv_rect: [f32; 4],
}

impl QuadInstance {
    const ATTRIBS: [wgpu::VertexAttribute; 7] = wgpu::vertex_attr_array![
        0 => Float32x4,
        1 => Float32x4,
        2 => Float32x4,
        3 => Float32x4,
        4 => Float32x4,
        5 => Float32x4,
        6 => Float32x4,
    ];

    pub fn buffer_layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: size_of::<Self>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRIBS,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct ViewportUniform {
    viewport: [f32; 4],
}

pub struct GpuDevice {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

impl GpuDevice {
    pub fn create_instance() -> wgpu::Instance {
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle())
    }

    pub fn new_headless() -> Result<Self> {
        let instance = Self::create_instance();
        Self::init_with_surface(instance, None)
    }

    pub fn new_for_surface(
        instance: wgpu::Instance,
        surface: &wgpu::Surface<'_>,
    ) -> Result<Self> {
        Self::init_with_surface(instance, Some(surface))
    }

    fn init_with_surface(
        instance: wgpu::Instance,
        compatible_surface: Option<&wgpu::Surface<'_>>,
    ) -> Result<Self> {
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .context("failed to request wgpu adapter")?;

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("roger_gpu_device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            memory_hints: wgpu::MemoryHints::Performance,
            trace: wgpu::Trace::Off,
        }))
        .context("failed to create wgpu device")?;

        Ok(Self {
            instance,
            adapter,
            device,
            queue,
        })
    }
}

struct GroupLayer {
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
    bind_group: wgpu::BindGroup,
    size: (u32, u32),
    format: wgpu::TextureFormat,
}

enum BatchBind {
    Image(wgpu::BindGroup),
    Group(usize),
    Scratch,
    Blank,
}

struct PassSegment {
    target: Option<usize>,
    clear: bool,
    start: u32,
    end: u32,
}

pub struct UiRenderer {
    shader: wgpu::ShaderModule,
    bind_group_layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    pipelines: HashMap<(wgpu::TextureFormat, bool), wgpu::RenderPipeline>,
    has_content: bool,
    uniform_buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    backdrop_bake_bind_group: wgpu::BindGroup,
    _dummy_backdrop_tex: wgpu::Texture,
    backdrop_tex: Option<wgpu::Texture>,
    backdrop_view: Option<wgpu::TextureView>,
    backdrop_size: (u32, u32),
    backdrop_format: Option<wgpu::TextureFormat>,
    baked_backdrop_version: u64,
    backdrop_instance_buffer: wgpu::Buffer,
    backdrop_instance_capacity: usize,
    backdrop_staging: Vec<QuadInstance>,
    instance_buffer: wgpu::Buffer,
    instance_capacity: usize,
    scratch_uniform_buffer: wgpu::Buffer,
    scratch_bind_group: wgpu::BindGroup,
    scratch_layer: Option<GroupLayer>,
    scratch_instance_buffer: wgpu::Buffer,
    scratch_instance_capacity: usize,
    scratch_instances: Vec<QuadInstance>,
    scratch_uniform_srgb: Option<bool>,
    atlas: GlyphAtlas,
    images: ImageStore,
    image_batches: Vec<(u32, BatchBind)>,
    group_layers: Vec<GroupLayer>,
    max_group_depth: usize,
    pass_segments: Vec<PassSegment>,
    transform_stack: Vec<Transform>,
    instances: Vec<QuadInstance>,
    clip_stack: Vec<[f32; 4]>,
    orbit_cache: orbit25::Orbit25Cache,
    last_width: u32,
    last_height: u32,
    last_scale_bits: u32,
    last_paint_hash: Option<(u64, usize)>,
    last_uniform_key: Option<(u32, u32, bool)>,
}

impl UiRenderer {
    pub fn new(device: &wgpu::Device, _queue: &wgpu::Queue) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("roger_ui_shader"),
            source: wgpu::ShaderSource::Wgsl(UI_SHADER_WGSL.into()),
        });

        let atlas = GlyphAtlas::new(device);

        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("roger_ui_uniform_buffer"),
            size: size_of::<ViewportUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let scratch_uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("roger_ui_scratch_uniform_buffer"),
            size: size_of::<ViewportUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("roger_ui_bind_group_layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });

        let dummy_backdrop_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("roger_ui_dummy_backdrop"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let dummy_backdrop_view =
            dummy_backdrop_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let bind_group = create_bind_group(
            device,
            &bind_group_layout,
            &uniform_buffer,
            &atlas,
            &dummy_backdrop_view,
        );
        let backdrop_bake_bind_group = bind_group.clone();
        let scratch_bind_group = create_bind_group(
            device,
            &bind_group_layout,
            &scratch_uniform_buffer,
            &atlas,
            &dummy_backdrop_view,
        );

        let images = ImageStore::new(device);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("roger_ui_pipeline_layout"),
            bind_group_layouts: &[Some(&bind_group_layout), Some(images.layout())],
            immediate_size: 0,
        });

        let instance_buffer = create_instance_buffer(device, INITIAL_INSTANCE_CAPACITY);
        let backdrop_instance_buffer = create_instance_buffer(device, INITIAL_INSTANCE_CAPACITY);
        let scratch_instance_buffer = create_instance_buffer(device, INITIAL_SCRATCH_CAPACITY);

        Self {
            shader,
            bind_group_layout,
            pipeline_layout,
            pipelines: HashMap::new(),
            has_content: false,
            uniform_buffer,
            bind_group,
            backdrop_bake_bind_group,
            _dummy_backdrop_tex: dummy_backdrop_tex,
            backdrop_tex: None,
            backdrop_view: None,
            backdrop_size: (0, 0),
            backdrop_format: None,
            baked_backdrop_version: 0,
            backdrop_instance_buffer,
            backdrop_instance_capacity: INITIAL_INSTANCE_CAPACITY,
            backdrop_staging: Vec::with_capacity(8192),
            instance_buffer,
            instance_capacity: INITIAL_INSTANCE_CAPACITY,
            scratch_uniform_buffer,
            scratch_bind_group,
            scratch_layer: None,
            scratch_instance_buffer,
            scratch_instance_capacity: INITIAL_SCRATCH_CAPACITY,
            scratch_instances: Vec::with_capacity(INITIAL_SCRATCH_CAPACITY),
            scratch_uniform_srgb: None,
            atlas,
            images,
            image_batches: Vec::new(),
            group_layers: Vec::new(),
            max_group_depth: 0,
            pass_segments: Vec::new(),
            transform_stack: Vec::new(),
            instances: Vec::with_capacity(INITIAL_INSTANCE_CAPACITY),
            clip_stack: Vec::with_capacity(16),
            orbit_cache: orbit25::Orbit25Cache::new(),
            last_width: 0,
            last_height: 0,
            last_scale_bits: 0,
            last_paint_hash: None,
            last_uniform_key: None,
        }
    }

    pub fn atlas_mut(&mut self) -> &mut GlyphAtlas {
        &mut self.atlas
    }

    pub fn images_mut(&mut self) -> &mut ImageStore {
        &mut self.images
    }

    pub fn last_instance_count(&self) -> usize {
        self.instances.len()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_to_view(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: &wgpu::TextureView,
        target_format: wgpu::TextureFormat,
        width: u32,
        height: u32,
        scale_factor: f32,
        clear_color: Color,
        paint_list: &PaintList,
        rasterizer: &dyn GlyphRasterizer,
    ) {
        let scale = scale_factor.max(0.5);
        let scale_bits = scale.to_bits();
        let w = width.max(1);
        let h = height.max(1);
        let phys_w = w as f32;
        let phys_h = h as f32;
        let is_srgb = target_format.is_srgb();


        let uniform_key = (w, h, is_srgb);
        if self.last_uniform_key != Some(uniform_key) {
            let uniform = ViewportUniform {
                viewport: [phys_w, phys_h, if is_srgb { 1.0 } else { 0.0 }, 0.0],
            };
            queue.write_buffer(&self.uniform_buffer, 0, bytemuck::bytes_of(&uniform));
            self.last_uniform_key = Some(uniform_key);
        }

        let has_orbit = paint_list
            .commands
            .iter()
            .any(|c| matches!(c, PaintCommand::Orbit25 { .. }));

        let images_changed = self.images.poll(device, queue);
        let paint_hash = (!has_orbit).then(|| hash_paint_list(paint_list));
        let same_frame = !has_orbit
            && !images_changed
            && self.last_width == w
            && self.last_height == h
            && self.last_scale_bits == scale_bits
            && self.last_paint_hash == paint_hash;

        if !same_frame {
            self.images.begin_frame();
            let evictions = self.atlas.evictions();
            self.build_instances(queue, phys_w, phys_h, scale, paint_list, rasterizer);
            if self.atlas.evictions() != evictions {
                // why: glyphs placed before the atlas was emptied now point at other glyphs.
                self.build_instances(queue, phys_w, phys_h, scale, paint_list, rasterizer);
            }

            if self.instances.len() > self.instance_capacity {
                let new_cap = self.instances.len().next_power_of_two();
                self.instance_buffer = create_instance_buffer(device, new_cap);
                self.instance_capacity = new_cap;
            }

            if !self.instances.is_empty() {
                queue.write_buffer(
                    &self.instance_buffer,
                    0,
                    bytemuck::cast_slice(&self.instances),
                );
            }

            if self.scratch_instances.len() > self.scratch_instance_capacity {
                let new_cap = self.scratch_instances.len().next_power_of_two();
                self.scratch_instance_buffer = create_instance_buffer(device, new_cap);
                self.scratch_instance_capacity = new_cap;
            }
            if !self.scratch_instances.is_empty() {
                queue.write_buffer(
                    &self.scratch_instance_buffer,
                    0,
                    bytemuck::cast_slice(&self.scratch_instances),
                );
            }

            self.last_width = w;
            self.last_height = h;
            self.last_scale_bits = scale_bits;
            self.last_paint_hash = paint_hash;
        }

        let needs_backdrop_bake = has_orbit
            && self.orbit_cache.backdrop_version() > 0
            && (self.baked_backdrop_version != self.orbit_cache.backdrop_version()
                || self.backdrop_size != (w, h)
                || self.backdrop_format != Some(target_format));

        let mut backdrop_quad_count = 0u32;
        if needs_backdrop_bake {
            if self.backdrop_size != (w, h) || self.backdrop_format != Some(target_format) {
                let tex = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("roger_ui_orbit_backdrop"),
                    size: wgpu::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: target_format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                });
                let bview = tex.create_view(&wgpu::TextureViewDescriptor::default());
                self.bind_group = create_bind_group(
                    device,
                    &self.bind_group_layout,
                    &self.uniform_buffer,
                    &self.atlas,
                    &bview,
                );
                self.backdrop_tex = Some(tex);
                self.backdrop_view = Some(bview);
                self.backdrop_size = (w, h);
                self.backdrop_format = Some(target_format);
            }

            let (pre, floor) = self.orbit_cache.backdrop_quads();
            self.backdrop_staging.clear();
            self.backdrop_staging.extend_from_slice(pre);
            self.backdrop_staging.extend_from_slice(floor);
            backdrop_quad_count = self.backdrop_staging.len() as u32;
            if self.backdrop_staging.len() > self.backdrop_instance_capacity {
                let new_cap = self.backdrop_staging.len().next_power_of_two();
                self.backdrop_instance_buffer = create_instance_buffer(device, new_cap);
                self.backdrop_instance_capacity = new_cap;
            }
            if !self.backdrop_staging.is_empty() {
                queue.write_buffer(
                    &self.backdrop_instance_buffer,
                    0,
                    bytemuck::cast_slice(&self.backdrop_staging),
                );
            }
            self.baked_backdrop_version = self.orbit_cache.backdrop_version();
        }

        self.ensure_pipeline(device, target_format, false);
        self.ensure_pipeline(device, target_format, true);
        self.ensure_group_layers(device, w, h, target_format);
        if !self.scratch_instances.is_empty() {
            if self.scratch_uniform_srgb != Some(is_srgb) {
                let uniform = ViewportUniform {
                    viewport: [
                        SCRATCH_W as f32,
                        SCRATCH_H as f32,
                        if is_srgb { 1.0 } else { 0.0 },
                        0.0,
                    ],
                };
                queue.write_buffer(
                    &self.scratch_uniform_buffer,
                    0,
                    bytemuck::bytes_of(&uniform),
                );
                self.scratch_uniform_srgb = Some(is_srgb);
            }
            let matches = self
                .scratch_layer
                .as_ref()
                .is_some_and(|l| l.format == target_format);
            if !matches {
                self.scratch_layer = Some(create_group_layer(
                    device,
                    &self.images,
                    SCRATCH_W,
                    SCRATCH_H,
                    target_format,
                ));
            }
        }

        let clear = color_to_wgpu(clear_color, is_srgb);

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("roger_ui_render_encoder"),
        });

        if needs_backdrop_bake {
            if let Some(bview) = &self.backdrop_view {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("roger_ui_orbit_backdrop_pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: bview,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                if backdrop_quad_count > 0 {
                    let pipeline = &self.pipelines[&(target_format, false)];
                    pass.set_pipeline(pipeline);
                    pass.set_bind_group(0, &self.backdrop_bake_bind_group, &[]);
                    pass.set_bind_group(1, self.images.blank(), &[]);
                    pass.set_vertex_buffer(0, self.backdrop_instance_buffer.slice(..));
                    pass.draw(0..6, 0..backdrop_quad_count);
                }
            }
        }

        if !self.scratch_instances.is_empty() {
            if let Some(scratch) = &self.scratch_layer {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("roger_ui_scratch_pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &scratch.view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                let scratch_pipeline = &self.pipelines[&(target_format, false)];
                pass.set_pipeline(scratch_pipeline);
                pass.set_bind_group(0, &self.scratch_bind_group, &[]);
                pass.set_bind_group(1, self.images.blank(), &[]);
                pass.set_vertex_buffer(0, self.scratch_instance_buffer.slice(..));
                pass.draw(0..6, 0..self.scratch_instances.len() as u32);
            }
        }

        let pipeline = &self.pipelines[&(target_format, self.has_content)];
        let mut batch_cursor = 0usize;
        for seg in &self.pass_segments {
            let target_view = match seg.target {
                None => view,
                Some(depth) => &self.group_layers[depth].view,
            };
            let load = if seg.clear {
                wgpu::LoadOp::Clear(if seg.target.is_none() {
                    clear
                } else {
                    wgpu::Color::TRANSPARENT
                })
            } else {
                wgpu::LoadOp::Load
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("roger_ui_render_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            if seg.end > seg.start {
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, &self.bind_group, &[]);
                pass.set_bind_group(1, self.images.blank(), &[]);
                pass.set_vertex_buffer(0, self.instance_buffer.slice(..));
                let mut start = seg.start;
                while batch_cursor < self.image_batches.len()
                    && self.image_batches[batch_cursor].0 < seg.start
                {
                    batch_cursor += 1;
                }
                while batch_cursor < self.image_batches.len()
                    && self.image_batches[batch_cursor].0 < seg.end
                {
                    let (first, bind) = &self.image_batches[batch_cursor];
                    if *first > start {
                        pass.draw(0..6, start..*first);
                    }
                    let bg = match bind {
                        BatchBind::Image(bg) => bg,
                        BatchBind::Group(depth) => &self.group_layers[*depth].bind_group,
                        BatchBind::Scratch => &self
                            .scratch_layer
                            .as_ref()
                            .expect("scratch layer allocated")
                            .bind_group,
                        BatchBind::Blank => self.images.blank(),
                    };
                    pass.set_bind_group(1, bg, &[]);
                    start = *first;
                    batch_cursor += 1;
                }
                if seg.end > start {
                    pass.draw(0..6, start..seg.end);
                }
            }
        }

        queue.submit(std::iter::once(encoder.finish()));
    }

    fn ensure_group_layers(
        &mut self,
        device: &wgpu::Device,
        w: u32,
        h: u32,
        format: wgpu::TextureFormat,
    ) {
        if self.max_group_depth == 0 {
            return;
        }
        for layer in &mut self.group_layers {
            if layer.size != (w, h) || layer.format != format {
                *layer = create_group_layer(device, &self.images, w, h, format);
            }
        }
        while self.group_layers.len() < self.max_group_depth {
            self.group_layers
                .push(create_group_layer(device, &self.images, w, h, format));
        }
    }

    fn ensure_pipeline(
        &mut self,
        device: &wgpu::Device,
        target_format: wgpu::TextureFormat,
        has_content: bool,
    ) {
        if self.pipelines.contains_key(&(target_format, has_content)) {
            return;
        }
        let constants = [("HAS_CONTENT", f64::from(u8::from(has_content)))];
        let options = wgpu::PipelineCompilationOptions {
            constants: &constants,
            ..Default::default()
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("roger_ui_pipeline"),
            layout: Some(&self.pipeline_layout),
            vertex: wgpu::VertexState {
                module: &self.shader,
                entry_point: Some("vs_main"),
                compilation_options: options.clone(),
                buffers: &[Some(QuadInstance::buffer_layout())],
            },
            fragment: Some(wgpu::FragmentState {
                module: &self.shader,
                entry_point: Some("fs_main"),
                compilation_options: options,
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::SrcAlpha,
                            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                            operation: wgpu::BlendOperation::Add,
                        },
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                polygon_mode: wgpu::PolygonMode::Fill,
                unclipped_depth: false,
                conservative: false,
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        self.pipelines.insert((target_format, has_content), pipeline);
    }

    fn emit_image(
        &mut self,
        clip: [f32; 4],
        bounds: Rect,
        scale: f32,
        source: &str,
        fit: ObjectFit,
        radii: CornerRadii,
    ) {
        let Some(texture) = self.images.texture(source) else {
            return;
        };
        if bounds.width <= 0.0 || bounds.height <= 0.0 {
            return;
        }
        let (tw, th) = (texture.width as f32, texture.height as f32);
        let (rect, uv_rect) = fit_image(bounds, tw / th, fit);
        let shown = (rect.width * scale / (uv_rect[2] - uv_rect[0]))
            .max(rect.height * scale / (uv_rect[3] - uv_rect[1]) * (tw / th));
        let lod = (tw / shown).log2().max(0.0);
        self.has_content = true;
        self.image_batches.push((
            self.instances.len() as u32,
            BatchBind::Image(texture.bind_group.clone()),
        ));
        self.instances.push(QuadInstance {
            bounds: snap_rect_px(rect, scale),
            clip_rect: clip,
            corner_radii: [radii.tl, radii.tr, radii.br, radii.bl].map(|r| r * scale),
            bg_color: [1.0; 4],
            border_color: [0.0; 4],
            params: [lod, 0.0, 7.0, 0.0],
            uv_rect,
        });
    }

    fn emit_rich_text(
        &mut self,
        queue: &wgpu::Queue,
        clip: [f32; 4],
        bounds: Rect,
        scale: f32,
        text: &RichText,
        rasterizer: &dyn GlyphRasterizer,
    ) {
        let layout = rasterizer.layout_rich_glyphs(text, bounds.width);
        let to_px = |r: Rect| {
            snap_rect_px(
                Rect::new(bounds.x + r.x, bounds.y + r.y, r.width, r.height),
                scale,
            )
        };
        for b in &layout.boxes {
            let span = &text.spans[b.span as usize];
            if let Some(chip) = span.chip {
                let rect = to_px(b.rect);
                let radius = chip.radius * scale;
                let dashed = chip.border.filter(|b| {
                    b.style == BorderStyle::Dashed && b.width > 0.0 && b.color.a > 0.0
                });
                let solid = chip
                    .border
                    .filter(|b| b.style == BorderStyle::Solid && b.width > 0.0 && b.color.a > 0.0)
                    .map(|b| ((b.width * scale).round().max(1.0), b.color));
                if chip.fill.a > 0.0 || solid.is_some() {
                    self.instances.push(box_quad(rect, radius, chip.fill, solid, clip));
                }
                if let Some(b) = dashed {
                    let bw = (b.width * scale).round().max(1.0);
                    emit_dashed_border(&mut self.instances, clip, rect, [radius; 4], bw, b.color);
                }
            }
            if let Some(pill) = &span.pill {
                let pad_x = span.chip.map_or(0.0, |c| c.pad_x);
                if let Some(lead) = pill.lead {
                    match lead {
                        roger_core::PillLead::Icon { kind, color, size } => {
                            let side = (size * scale).round().clamp(4.0, 256.0);
                            if let Some(cached) = self.atlas.get_or_insert_icon(
                                queue,
                                kind,
                                side as u16,
                                icons::rasterize_icon,
                            ) {
                                let ox = (bounds.x + b.rect.x + pad_x) * scale;
                                let oy = (bounds.y + b.rect.y + (b.rect.height - size) * 0.5)
                                    * scale;
                                self.instances.push(glyph_quad(
                                    &cached,
                                    [ox, oy],
                                    clip,
                                    color.to_array(),
                                ));
                            }
                        }
                        roger_core::PillLead::Dot { color, size } => {
                            let dot = Rect::new(
                                b.rect.x + pad_x,
                                b.rect.y + (b.rect.height - size) * 0.5,
                                size,
                                size,
                            );
                            let rect = to_px(dot);
                            self.instances.push(box_quad(
                                rect,
                                size * 0.5 * scale,
                                color,
                                None,
                                clip,
                            ));
                        }
                    }
                }
                if !pill.suffix.is_empty() {
                    let suffix_style = roger_core::TextStyle {
                        font: roger_core::FontKind::Sans.normal(),
                        size: pill.suffix_size,
                        weight: roger_core::FontWeight::Medium,
                        line_height: 1.0,
                        color: pill.suffix_color,
                        align: roger_core::TextAlign::Left,
                        wrap: false,
                    };
                    let suffix_rt = RichText::new(
                        &suffix_style,
                        vec![roger_core::TextSpan::new(pill.suffix.as_str(), &suffix_style)],
                    );
                    let suffix_layout = rasterizer.layout_rich_glyphs(&suffix_rt, f32::INFINITY);
                    let suffix_w = suffix_layout
                        .lines
                        .first()
                        .map_or(suffix_layout.width, |l| l.width);
                    let suffix_base = suffix_layout
                        .glyphs
                        .first()
                        .map_or(pill.suffix_size, |g| g.y);
                    let sx = bounds.x + b.rect.right() - pad_x - suffix_w;
                    let sy = bounds.y + b.baseline - suffix_base;
                    for glyph in &suffix_layout.glyphs {
                        let key = GlyphKey {
                            ch: glyph.ch,
                            font: roger_core::FontKind::Sans,
                            weight: roger_core::FontWeight::Medium,
                            px_size: (pill.suffix_size * scale).round().clamp(8.0, 256.0) as u16,
                            shaped: glyph.shaped,
                        };
                        if let Some(cached) = self.atlas.get_or_insert(queue, key, rasterizer) {
                            let origin = [(sx + glyph.x) * scale, (sy + glyph.y) * scale];
                            self.instances.push(glyph_quad(
                                &cached,
                                origin,
                                clip,
                                pill.suffix_color.to_array(),
                            ));
                        }
                    }
                }
            }
        }

        let clip_top = clip[1] / scale - bounds.y - text.size * 2.0;
        let clip_bottom = (clip[1] + clip[3]) / scale - bounds.y + text.size * 2.0;
        let mut last_span = usize::MAX;
        let mut span_font = roger_core::FontKind::Sans;
        let mut span_weight = roger_core::FontWeight::Regular;
        let mut span_px = 16u16;
        let mut span_col = [0.0f32; 4];
        for glyph in &layout.glyphs {
            if glyph.y < clip_top || glyph.y > clip_bottom {
                continue;
            }
            if glyph.ch == ' ' && glyph.shaped.is_none() {
                continue;
            }
            let idx = glyph.span as usize;
            if idx != last_span {
                last_span = idx;
                let span = &text.spans[idx];
                span_font = span.font;
                span_weight = span.weight;
                span_px = (span.size * scale).round().clamp(8.0, 256.0) as u16;
                span_col = span.color.to_array();
            }
            let key = GlyphKey {
                ch: glyph.ch,
                font: span_font.base(),
                weight: span_weight,
                px_size: span_px,
                shaped: glyph.shaped,
            };
            if let Some(cached) = self.atlas.get_or_insert(queue, key, rasterizer) {
                let origin = [(bounds.x + glyph.x) * scale, (bounds.y + glyph.y) * scale];
                self.instances
                    .push(glyph_quad(&cached, origin, clip, span_col));
            }
        }

        for b in &layout.boxes {
            let span = &text.spans[b.span as usize];
            let thickness = (span.size / 14.0 * scale).round().max(1.0) / scale;
            let mut rule = |y: f32| {
                let mut rect = to_px(Rect::new(b.rect.x, y, b.rect.width, thickness));
                rect[1] = rect[1].round();
                self.instances
                    .push(box_quad(rect, 0.0, span.color, None, clip));
            };
            if span.underline {
                rule(b.baseline + span.size * 0.14);
            }
            if span.strike {
                rule(b.baseline - span.size * 0.28);
            }
        }
    }

    fn build_instances(
        &mut self,
        queue: &wgpu::Queue,
        phys_w: f32,
        phys_h: f32,
        scale: f32,
        paint_list: &PaintList,
        rasterizer: &dyn GlyphRasterizer,
    ) {
        self.instances.clear();
        self.scratch_instances.clear();
        self.image_batches.clear();
        self.pass_segments.clear();
        self.has_content = false;
        self.max_group_depth = 0;
        self.transform_stack.clear();
        self.clip_stack.clear();
        self.clip_stack.push([0.0, 0.0, phys_w, phys_h]);

        let mut group_stack: Vec<GroupFrame> = Vec::new();
        let mut deferred = DeferredDepth0::default();
        let mut scratch_packer = ScratchPacker::default();
        let mut main_cleared = false;
        let mut seg_start = 0u32;

        let root_scale = scale;
        for cmd in &paint_list.commands {
            let transform = self.transform_stack.last().copied().unwrap_or_default();
            let scale = root_scale * transform.scale;
            let moved;
            let cmd = if transform.x == 0.0 && transform.y == 0.0 {
                cmd
            } else {
                moved = translated(cmd, transform.x / transform.scale, transform.y / transform.scale);
                &moved
            };
            let current_clip = *self.clip_stack.last().unwrap_or(&[0.0, 0.0, phys_w, phys_h]);
            let track_main_overlap = group_stack.is_empty()
                && !deferred.bboxes.is_empty()
                && !matches!(
                    cmd,
                    PaintCommand::PushClip { .. }
                        | PaintCommand::PopClip
                        | PaintCommand::PushTransform(_)
                        | PaintCommand::PopTransform
                        | PaintCommand::PushOpacity(_)
                        | PaintCommand::PopOpacity
                );
            let before_inst = self.instances.len();
            let before_batch = self.image_batches.len();
            match cmd {
                PaintCommand::PushClip { bounds } => {
                    let bx0 = (bounds.x * scale).round();
                    let by0 = (bounds.y * scale).round();
                    let bx1 = ((bounds.x + bounds.width) * scale).round();
                    let by1 = ((bounds.y + bounds.height) * scale).round();
                    let x0 = current_clip[0].max(bx0);
                    let y0 = current_clip[1].max(by0);
                    let x1 = (current_clip[0] + current_clip[2]).min(bx1);
                    let y1 = (current_clip[1] + current_clip[3]).min(by1);
                    self.clip_stack
                        .push([x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0)]);
                }
                PaintCommand::PopClip => {
                    if self.clip_stack.len() > 1 {
                        self.clip_stack.pop();
                    }
                }
                PaintCommand::Rect {
                    bounds,
                    radii,
                    fill,
                    border,
                    shadow,
                } => {
                    let pad = shadow.map_or(2.0, |sh| {
                        (sh.offset_x.abs().max(sh.offset_y.abs()) + sh.spread.max(0.0) + sh.blur * 2.0)
                            .max(2.0)
                    });
                    if !intersects_clip(*bounds, pad, scale, current_clip) {
                        continue;
                    }
                    if let Some(sh) = shadow {
                        if sh.color.a > 0.0 {
                            let sx = (bounds.x + sh.offset_x - sh.spread) * scale;
                            let sy = (bounds.y + sh.offset_y - sh.spread) * scale;
                            let sw = (bounds.width + sh.spread * 2.0).max(0.0) * scale;
                            let sh_h = (bounds.height + sh.spread * 2.0).max(0.0) * scale;
                            let sr = [
                                (radii.tl + sh.spread).max(0.0) * scale,
                                (radii.tr + sh.spread).max(0.0) * scale,
                                (radii.br + sh.spread).max(0.0) * scale,
                                (radii.bl + sh.spread).max(0.0) * scale,
                            ];
                            self.instances.push(QuadInstance {
                                bounds: [sx, sy, sw, sh_h],
                                clip_rect: current_clip,
                                corner_radii: sr,
                                bg_color: sh.color.to_array(),
                                border_color: [0.0; 4],
                                params: [0.0, (sh.blur * scale).max(0.0), 1.0, 0.0],
                                uv_rect: [0.0; 4],
                            });
                        }
                    }

                    let dashed_border = border.filter(|b| {
                        b.style == BorderStyle::Dashed && b.width > 0.0 && b.color.a > 0.0
                    });
                    let (border_w, border_col) = match border {
                        Some(b)
                            if b.style == BorderStyle::Solid && b.width > 0.0 && b.color.a > 0.0 =>
                        {
                            ((b.width * scale).round().max(1.0), b.color.to_array())
                        }
                        _ => (0.0, [0.0; 4]),
                    };
                    let rect_px = snap_rect_px(*bounds, scale);
                    let radii_px = [
                        radii.tl * scale,
                        radii.tr * scale,
                        radii.br * scale,
                        radii.bl * scale,
                    ];

                    if fill.a > 0.0 || border_w > 0.0 {
                        let sharp_solid = border_w == 0.0
                            && radii.tl == 0.0
                            && radii.tr == 0.0
                            && radii.br == 0.0
                            && radii.bl == 0.0;
                        self.instances.push(QuadInstance {
                            bounds: rect_px,
                            clip_rect: current_clip,
                            corner_radii: radii_px,
                            bg_color: fill.to_array(),
                            border_color: border_col,
                            params: [border_w, 0.0, if sharp_solid { 4.0 } else { 0.0 }, 0.0],
                            uv_rect: [0.0; 4],
                        });
                    }
                    if let Some(b) = dashed_border {
                        let bw = (b.width * scale).round().max(1.0);
                        self.has_content = true;
                        emit_dashed_border(
                            &mut self.instances,
                            current_clip,
                            rect_px,
                            radii_px,
                            bw,
                            b.color,
                        );
                    }
                }
                PaintCommand::RadialGlow {
                    bounds,
                    center,
                    radius_x,
                    radius_y,
                    color,
                } => {
                    if *radius_x <= 0.0 || *radius_y <= 0.0 || color.a <= 0.0 {
                        continue;
                    }
                    let bx0 = bounds.x * scale;
                    let by0 = bounds.y * scale;
                    let bx1 = (bounds.x + bounds.width) * scale;
                    let by1 = (bounds.y + bounds.height) * scale;
                    let cx0 = current_clip[0].max(bx0);
                    let cy0 = current_clip[1].max(by0);
                    let cx1 = (current_clip[0] + current_clip[2]).min(bx1);
                    let cy1 = (current_clip[1] + current_clip[3]).min(by1);
                    let clip = [cx0, cy0, (cx1 - cx0).max(0.0), (cy1 - cy0).max(0.0)];
                    if clip[2] <= 0.0 || clip[3] <= 0.0 {
                        continue;
                    }
                    let rx = *radius_x * scale;
                    let ry = *radius_y * scale;
                    let gx = center.x * scale - rx;
                    let gy = center.y * scale - ry;
                    self.instances.push(QuadInstance {
                        bounds: [gx, gy, rx * 2.0, ry * 2.0],
                        clip_rect: clip,
                        corner_radii: [0.0; 4],
                        bg_color: color.to_array(),
                        border_color: [0.0; 4],
                        params: [0.0, 0.0, 3.0, 0.0],
                        uv_rect: [0.0; 4],
                    });
                }
                PaintCommand::Text {
                    bounds,
                    text,
                    style,
                } => {
                    if text.is_empty()
                        || style.color.a <= 0.0
                        || !intersects_clip(*bounds, 6.0, scale, current_clip)
                    {
                        continue;
                    }
                    let glyphs = rasterizer.layout_text(text, style, *bounds, scale);
                    let col = style.color.to_array();
                    for glyph in glyphs {
                        let key = GlyphKey {
                            ch: glyph.ch,
                            font: glyph.font.base(),
                            weight: glyph.weight,
                            px_size: glyph.px_size,
                            shaped: glyph.shaped,
                        };
                        if let Some(cached) = self.atlas.get_or_insert(queue, key, rasterizer) {
                            let origin = [glyph.x * scale, glyph.y * scale];
                            self.instances
                                .push(glyph_quad(&cached, origin, current_clip, col));
                        }
                    }
                }
                PaintCommand::RichText { bounds, text, .. } => {
                    if !intersects_clip(*bounds, 10.0, scale, current_clip) {
                        continue;
                    }
                    self.emit_rich_text(queue, current_clip, *bounds, scale, text, rasterizer);
                }
                PaintCommand::Image {
                    bounds,
                    source,
                    fit,
                    radii,
                } => {
                    if !intersects_clip(*bounds, 1.0, scale, current_clip) {
                        continue;
                    }
                    self.emit_image(current_clip, *bounds, scale, source, *fit, *radii);
                }
                PaintCommand::Path { path, fill, stroke } => {
                    if current_clip[2] <= 0.0 || current_clip[3] <= 0.0 {
                        continue;
                    }
                    let before = self.instances.len();
                    let to_px = Transform::new(0.0, 0.0, root_scale).then(transform);
                    path::emit_path(
                        &mut self.instances,
                        current_clip,
                        to_px,
                        path,
                        *fill,
                        *stroke,
                    );
                    if self.instances.len() > before {
                        self.has_content = true;
                    }
                }
                PaintCommand::PushTransform(inner) => {
                    self.transform_stack.push(transform.then(*inner));
                }
                PaintCommand::PopTransform => {
                    self.transform_stack.pop();
                }
                PaintCommand::PushOpacity(opacity) => {
                    if group_stack.is_empty() {
                        group_stack.push(GroupFrame {
                            depth: 0,
                            opacity: opacity.clamp(0.0, 1.0),
                            cleared: false,
                            bbox: EMPTY_BBOX,
                            deferred_start: Some((self.instances.len(), self.image_batches.len())),
                        });
                    } else {
                        if let Some((g_start, b_start)) = group_stack[0].deferred_start.take() {
                            let outer_quads = self.instances.split_off(g_start);
                            let mut outer_batches = self.image_batches.split_off(b_start);
                            flush_deferred_depth0(
                                &mut deferred,
                                &mut self.instances,
                                &mut self.image_batches,
                                &mut self.pass_segments,
                                &mut main_cleared,
                                &mut seg_start,
                            );
                            let main_end = self.instances.len() as u32;
                            if main_end > seg_start {
                                self.pass_segments.push(PassSegment {
                                    target: None,
                                    clear: !main_cleared,
                                    start: seg_start,
                                    end: main_end,
                                });
                                main_cleared = true;
                                seg_start = main_end;
                            }
                            let base = self.instances.len() as u32;
                            for (idx, _) in &mut outer_batches {
                                *idx = base + (*idx - g_start as u32);
                            }
                            self.instances.extend(outer_quads);
                            self.image_batches.extend(outer_batches);
                            self.max_group_depth = self.max_group_depth.max(1);
                        }
                        let end = self.instances.len() as u32;
                        if end > seg_start {
                            if let Some(frame) = group_stack.last_mut() {
                                extend_group_bbox(
                                    &mut frame.bbox,
                                    &self.instances[seg_start as usize..end as usize],
                                );
                                self.pass_segments.push(PassSegment {
                                    target: Some(frame.depth),
                                    clear: !frame.cleared,
                                    start: seg_start,
                                    end,
                                });
                                frame.cleared = true;
                            }
                        }
                        let depth = group_stack.len();
                        self.max_group_depth = self.max_group_depth.max(depth + 1);
                        group_stack.push(GroupFrame {
                            depth,
                            opacity: opacity.clamp(0.0, 1.0),
                            cleared: false,
                            bbox: EMPTY_BBOX,
                            deferred_start: None,
                        });
                        seg_start = end;
                    }
                }
                PaintCommand::PopOpacity => {
                    if let Some(mut frame) = group_stack.pop() {
                        if let Some((g_start, b_start)) = frame.deferred_start {
                            let group_quads = self.instances.split_off(g_start);
                            let group_batches = self.image_batches.split_off(b_start);
                            if !group_quads.is_empty() && frame.opacity > 0.0 {
                                let mut bbox = EMPTY_BBOX;
                                extend_group_bbox(&mut bbox, &group_quads);
                                if bbox[0] < bbox[2] && bbox[1] < bbox[3] {
                                    let bx0 = (bbox[0] - 2.0).floor().clamp(0.0, phys_w);
                                    let by0 = (bbox[1] - 2.0).floor().clamp(0.0, phys_h);
                                    let bx1 = (bbox[2] + 2.0).ceil().clamp(0.0, phys_w);
                                    let by1 = (bbox[3] + 2.0).ceil().clamp(0.0, phys_h);
                                    if bx1 > bx0 && by1 > by0 {
                                        let gw = (bx1 - bx0) as u32;
                                        let gh = (by1 - by0) as u32;
                                        let tight = [bx0, by0, bx1, by1];
                                        let scratch_slot = if group_batches.is_empty()
                                            && group_quads.iter().all(|q| q.params[2] <= 6.5)
                                        {
                                            scratch_packer.alloc(gw, gh)
                                        } else {
                                            None
                                        };
                                        if let Some((sx, sy)) = scratch_slot {
                                            if !deferred.bboxes.is_empty()
                                                && deferred
                                                    .bboxes
                                                    .iter()
                                                    .any(|b| bboxes_overlap(*b, tight))
                                            {
                                                flush_deferred_depth0(
                                                    &mut deferred,
                                                    &mut self.instances,
                                                    &mut self.image_batches,
                                                    &mut self.pass_segments,
                                                    &mut main_cleared,
                                                    &mut seg_start,
                                                );
                                            }
                                            let dx = sx as f32 - bx0;
                                            let dy = sy as f32 - by0;
                                            let sx0 = sx as f32;
                                            let sy0 = sy as f32;
                                            let sx1 = sx0 + gw as f32;
                                            let sy1 = sy0 + gh as f32;
                                            for mut q in group_quads {
                                                q.bounds[0] += dx;
                                                q.bounds[1] += dy;
                                                let cx0 = (q.clip_rect[0] + dx).max(sx0);
                                                let cy0 = (q.clip_rect[1] + dy).max(sy0);
                                                let cx1 =
                                                    (q.clip_rect[0] + q.clip_rect[2] + dx).min(sx1);
                                                let cy1 =
                                                    (q.clip_rect[1] + q.clip_rect[3] + dy).min(sy1);
                                                q.clip_rect = [
                                                    cx0,
                                                    cy0,
                                                    (cx1 - cx0).max(0.0),
                                                    (cy1 - cy0).max(0.0),
                                                ];
                                                self.scratch_instances.push(q);
                                            }
                                            let blit_idx = self.instances.len() as u32;
                                            self.has_content = true;
                                            self.image_batches
                                                .push((blit_idx, BatchBind::Scratch));
                                            self.instances.push(QuadInstance {
                                                bounds: [bx0, by0, gw as f32, gh as f32],
                                                clip_rect: current_clip,
                                                corner_radii: [0.0; 4],
                                                bg_color: [1.0, 1.0, 1.0, frame.opacity],
                                                border_color: [0.0; 4],
                                                params: [0.0, 1.0, 7.0, 0.0],
                                                uv_rect: [
                                                    sx0 / SCRATCH_W as f32,
                                                    sy0 / SCRATCH_H as f32,
                                                    sx1 / SCRATCH_W as f32,
                                                    sy1 / SCRATCH_H as f32,
                                                ],
                                            });
                                            self.image_batches.push((
                                                self.instances.len() as u32,
                                                BatchBind::Blank,
                                            ));
                                        } else {
                                            if deferred
                                                .bboxes
                                                .iter()
                                                .any(|b| bboxes_overlap(*b, tight))
                                            {
                                                flush_deferred_depth0(
                                                    &mut deferred,
                                                    &mut self.instances,
                                                    &mut self.image_batches,
                                                    &mut self.pass_segments,
                                                    &mut main_cleared,
                                                    &mut seg_start,
                                                );
                                            }
                                            let rel_base = deferred.quads.len() as u32;
                                            deferred.quads.extend(group_quads);
                                            for (idx, bind) in group_batches {
                                                deferred.batches.push((
                                                    rel_base + (idx - g_start as u32),
                                                    bind,
                                                ));
                                            }
                                            deferred.blits.push(QuadInstance {
                                                bounds: [bx0, by0, bx1 - bx0, by1 - by0],
                                                clip_rect: current_clip,
                                                corner_radii: [0.0; 4],
                                                bg_color: [1.0, 1.0, 1.0, frame.opacity],
                                                border_color: [0.0; 4],
                                                params: [0.0, 1.0, 7.0, 0.0],
                                                uv_rect: [
                                                    bx0 / phys_w,
                                                    by0 / phys_h,
                                                    bx1 / phys_w,
                                                    by1 / phys_h,
                                                ],
                                            });
                                            deferred.bboxes.push(tight);
                                            self.has_content = true;
                                            self.max_group_depth = self.max_group_depth.max(1);
                                        }
                                    }
                                }
                            }
                        } else {
                            let end = self.instances.len() as u32;
                            let drew = frame.cleared || end > seg_start;
                            if end > seg_start {
                                extend_group_bbox(
                                    &mut frame.bbox,
                                    &self.instances[seg_start as usize..end as usize],
                                );
                                self.pass_segments.push(PassSegment {
                                    target: Some(frame.depth),
                                    clear: !frame.cleared,
                                    start: seg_start,
                                    end,
                                });
                            }
                            seg_start = end;
                            if drew
                                && frame.opacity > 0.0
                                && frame.bbox[0] < frame.bbox[2]
                                && frame.bbox[1] < frame.bbox[3]
                            {
                                let bx0 = (frame.bbox[0] - 2.0).floor().clamp(0.0, phys_w);
                                let by0 = (frame.bbox[1] - 2.0).floor().clamp(0.0, phys_h);
                                let bx1 = (frame.bbox[2] + 2.0).ceil().clamp(0.0, phys_w);
                                let by1 = (frame.bbox[3] + 2.0).ceil().clamp(0.0, phys_h);
                                if bx1 > bx0 && by1 > by0 {
                                    let blit_idx = self.instances.len() as u32;
                                    self.has_content = true;
                                    self.image_batches
                                        .push((blit_idx, BatchBind::Group(frame.depth)));
                                    self.instances.push(QuadInstance {
                                        bounds: [bx0, by0, bx1 - bx0, by1 - by0],
                                        clip_rect: current_clip,
                                        corner_radii: [0.0; 4],
                                        bg_color: [1.0, 1.0, 1.0, frame.opacity],
                                        border_color: [0.0; 4],
                                        params: [0.0, 1.0, 7.0, 0.0],
                                        uv_rect: [
                                            bx0 / phys_w,
                                            by0 / phys_h,
                                            bx1 / phys_w,
                                            by1 / phys_h,
                                        ],
                                    });
                                    self.image_batches
                                        .push((self.instances.len() as u32, BatchBind::Blank));
                                }
                            }
                        }
                    }
                }
                PaintCommand::Icon {
                    bounds,
                    icon,
                    color,
                    rotation,
                } => {
                    if bounds.width <= 0.0
                        || bounds.height <= 0.0
                        || color.a <= 0.0
                        || !intersects_clip(*bounds, 2.0, scale, current_clip)
                    {
                        continue;
                    }
                    let bw = bounds.width * scale;
                    let bh = bounds.height * scale;
                    let side = bw.min(bh).round().clamp(4.0, 256.0);
                    let px_size = side as u16;
                    if let Some(cached) =
                        self.atlas
                            .get_or_insert_icon(queue, *icon, px_size, icons::rasterize_icon)
                    {
                        let ox = bounds.x * scale + (bw - side) * 0.5;
                        let oy = bounds.y * scale + (bh - side) * 0.5;
                        let mut quad = glyph_quad(
                            &cached,
                            [ox, oy],
                            current_clip,
                            color.to_array(),
                        );
                        quad.params[3] = *rotation;
                        self.instances.push(quad);
                    }
                }
                PaintCommand::PixelArt { bounds, sprite } => {
                    if !intersects_clip(*bounds, 2.0, scale, current_clip) {
                        continue;
                    }
                    let logical_s = bounds.width.min(bounds.height);
                    if *sprite == roger_core::PixelSpriteKind::RogerAppIcon
                        && logical_s > 0.0
                        && logical_s <= 48.0
                    {
                        let bw = bounds.width * scale;
                        let bh = bounds.height * scale;
                        let side = bw.min(bh).round().clamp(4.0, 256.0);
                        let px_size = side as u16;
                        if let Some(cached) = self.atlas.get_or_insert_sprite(
                            queue,
                            px_size,
                            sprites::rasterize_roger_app_icon,
                        ) {
                            let ox = bounds.x * scale + (bw - side) * 0.5;
                            let oy = bounds.y * scale + (bh - side) * 0.5;
                            self.instances.push(glyph_quad(
                                &cached,
                                [ox, oy],
                                current_clip,
                                [1.0, 1.0, 1.0, 1.0],
                            ));
                            continue;
                        }
                    }
                    sprites::emit_pixel_art(
                        &mut self.instances,
                        current_clip,
                        *bounds,
                        scale,
                        *sprite,
                    );
                }
                PaintCommand::Orbit25 {
                    bounds,
                    time_sec,
                    active_workers,
                    dark_mode,
                    accent,
                    scene,
                } => {
                    orbit25::emit_orbit25_cached(
                        &mut self.instances,
                        &mut self.orbit_cache,
                        current_clip,
                        *bounds,
                        (phys_w, phys_h),
                        scale,
                        *time_sec,
                        *active_workers,
                        *dark_mode,
                        *accent,
                        scene,
                    );
                }
            }
            if track_main_overlap
                && self.instances.len() > before_inst
                && quads_overlap_any(&self.instances[before_inst..], &deferred.bboxes)
            {
                let saved_quads = self.instances.split_off(before_inst);
                let mut saved_batches = self.image_batches.split_off(before_batch);
                flush_deferred_depth0(
                    &mut deferred,
                    &mut self.instances,
                    &mut self.image_batches,
                    &mut self.pass_segments,
                    &mut main_cleared,
                    &mut seg_start,
                );
                let base = self.instances.len() as u32;
                for (idx, _) in &mut saved_batches {
                    *idx = base + (*idx - before_inst as u32);
                }
                self.instances.extend(saved_quads);
                self.image_batches.extend(saved_batches);
            }
        }
        flush_deferred_depth0(
            &mut deferred,
            &mut self.instances,
            &mut self.image_batches,
            &mut self.pass_segments,
            &mut main_cleared,
            &mut seg_start,
        );
        let end = self.instances.len() as u32;
        if end > seg_start || !main_cleared {
            self.pass_segments.push(PassSegment {
                target: None,
                clear: !main_cleared,
                start: seg_start,
                end,
            });
        }
    }
}

const EMPTY_BBOX: [f32; 4] = [
    f32::INFINITY,
    f32::INFINITY,
    f32::NEG_INFINITY,
    f32::NEG_INFINITY,
];

struct GroupFrame {
    depth: usize,
    opacity: f32,
    cleared: bool,
    bbox: [f32; 4],
    deferred_start: Option<(usize, usize)>,
}

#[derive(Default)]
struct ScratchPacker {
    x: u32,
    y: u32,
    row_h: u32,
}

impl ScratchPacker {
    fn alloc(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        let pw = w.checked_add(2)?;
        let ph = h.checked_add(2)?;
        if pw > SCRATCH_W || ph > SCRATCH_H {
            return None;
        }
        if self.x + pw > SCRATCH_W {
            self.y += self.row_h;
            self.x = 0;
            self.row_h = 0;
        }
        if self.y + ph > SCRATCH_H {
            return None;
        }
        let slot = (self.x + 1, self.y + 1);
        self.x += pw;
        self.row_h = self.row_h.max(ph);
        Some(slot)
    }
}

#[derive(Default)]
struct DeferredDepth0 {
    quads: Vec<QuadInstance>,
    batches: Vec<(u32, BatchBind)>,
    blits: Vec<QuadInstance>,
    bboxes: Vec<[f32; 4]>,
}

fn bboxes_overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]
}

fn quads_overlap_any(quads: &[QuadInstance], bboxes: &[[f32; 4]]) -> bool {
    let mut qb = EMPTY_BBOX;
    extend_group_bbox(&mut qb, quads);
    if qb[0] >= qb[2] || qb[1] >= qb[3] {
        return false;
    }
    bboxes.iter().any(|b| bboxes_overlap(qb, *b))
}

fn flush_deferred_depth0(
    deferred: &mut DeferredDepth0,
    instances: &mut Vec<QuadInstance>,
    image_batches: &mut Vec<(u32, BatchBind)>,
    pass_segments: &mut Vec<PassSegment>,
    main_cleared: &mut bool,
    seg_start: &mut u32,
) {
    if deferred.bboxes.is_empty() {
        return;
    }
    let main_end = instances.len() as u32;
    if main_end > *seg_start || !*main_cleared {
        pass_segments.push(PassSegment {
            target: None,
            clear: !*main_cleared,
            start: *seg_start,
            end: main_end,
        });
        *main_cleared = true;
    }
    let group_start = instances.len() as u32;
    for (rel_idx, bind) in deferred.batches.drain(..) {
        image_batches.push((group_start + rel_idx, bind));
    }
    instances.append(&mut deferred.quads);
    let group_end = instances.len() as u32;
    pass_segments.push(PassSegment {
        target: Some(0),
        clear: true,
        start: group_start,
        end: group_end,
    });
    let blit_start = instances.len() as u32;
    image_batches.push((blit_start, BatchBind::Group(0)));
    instances.append(&mut deferred.blits);
    let blit_end = instances.len() as u32;
    image_batches.push((blit_end, BatchBind::Blank));
    deferred.bboxes.clear();
    *seg_start = blit_start;
}

fn hash_paint_list(paint_list: &PaintList) -> (u64, usize) {
    let mut h = 0x9e37_79b9_7f4a_7c15u64;
    let mix = |h: &mut u64, v: u64| {
        *h = (*h ^ v).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        *h ^= *h >> 31;
    };
    let feed_bytes = |h: &mut u64, bytes: &[u8]| {
        mix(h, bytes.len() as u64);
        let (chunks, rem) = bytes.as_chunks::<8>();
        for &chunk in chunks {
            mix(h, u64::from_ne_bytes(chunk));
        }
        if !rem.is_empty() {
            let mut buf = [0u8; 8];
            buf[..rem.len()].copy_from_slice(rem);
            mix(h, u64::from_ne_bytes(buf));
        }
    };
    let feed_f32 = |h: &mut u64, v: f32| mix(h, u64::from(v.to_bits()));
    let feed_rect = |h: &mut u64, r: Rect| {
        mix(h, u64::from(r.x.to_bits()) | (u64::from(r.y.to_bits()) << 32));
        mix(
            h,
            u64::from(r.width.to_bits()) | (u64::from(r.height.to_bits()) << 32),
        );
    };
    let feed_color = |h: &mut u64, c: Color| {
        mix(h, u64::from(c.r.to_bits()) | (u64::from(c.g.to_bits()) << 32));
        mix(h, u64::from(c.b.to_bits()) | (u64::from(c.a.to_bits()) << 32));
    };
    let feed_radii = |h: &mut u64, r: CornerRadii| {
        mix(h, u64::from(r.tl.to_bits()) | (u64::from(r.tr.to_bits()) << 32));
        mix(h, u64::from(r.br.to_bits()) | (u64::from(r.bl.to_bits()) << 32));
    };
    let feed_border = |h: &mut u64, border: Option<roger_core::Border>| {
        if let Some(bd) = border {
            mix(h, 1 | ((bd.style as u64) << 8) | (u64::from(bd.width.to_bits()) << 32));
            feed_color(h, bd.color);
        } else {
            mix(h, 0);
        }
    };
    for cmd in &paint_list.commands {
        match cmd {
            PaintCommand::Rect {
                bounds,
                radii,
                fill,
                border,
                shadow,
            } => {
                mix(&mut h, 1);
                feed_rect(&mut h, *bounds);
                feed_radii(&mut h, *radii);
                feed_color(&mut h, *fill);
                feed_border(&mut h, *border);
                if let Some(sh) = shadow {
                    mix(&mut h, 1);
                    feed_f32(&mut h, sh.offset_x);
                    feed_f32(&mut h, sh.offset_y);
                    feed_f32(&mut h, sh.blur);
                    feed_f32(&mut h, sh.spread);
                    feed_color(&mut h, sh.color);
                }
            }
            PaintCommand::RadialGlow {
                bounds,
                center,
                radius_x,
                radius_y,
                color,
            } => {
                mix(&mut h, 2);
                feed_rect(&mut h, *bounds);
                feed_f32(&mut h, center.x);
                feed_f32(&mut h, center.y);
                feed_f32(&mut h, *radius_x);
                feed_f32(&mut h, *radius_y);
                feed_color(&mut h, *color);
            }
            PaintCommand::Text {
                bounds,
                text,
                style,
            } => {
                mix(&mut h, 3);
                feed_rect(&mut h, *bounds);
                feed_bytes(&mut h, text.as_bytes());
                mix(
                    &mut h,
                    u64::from(style.font.is_mono())
                        | ((style.weight as u64) << 8)
                        | ((style.align as u64) << 16)
                        | (u64::from(style.wrap) << 24)
                        | (u64::from(style.size.to_bits()) << 32),
                );
                feed_f32(&mut h, style.font.letter_spacing());
                feed_f32(&mut h, style.line_height);
                feed_color(&mut h, style.color);
            }
            PaintCommand::Icon {
                bounds,
                icon,
                color,
                rotation,
            } => {
                mix(&mut h, 4);
                feed_rect(&mut h, *bounds);
                mix(&mut h, *icon as u64);
                feed_color(&mut h, *color);
                feed_f32(&mut h, *rotation);
            }
            PaintCommand::PixelArt { bounds, sprite } => {
                use std::hash::{Hash, Hasher};
                mix(&mut h, 5);
                feed_rect(&mut h, *bounds);
                let mut sh = std::collections::hash_map::DefaultHasher::new();
                sprite.hash(&mut sh);
                mix(&mut h, sh.finish());
            }
            PaintCommand::PushClip { bounds } => {
                mix(&mut h, 6);
                feed_rect(&mut h, *bounds);
            }
            PaintCommand::PopClip => mix(&mut h, 7),
            PaintCommand::PopTransform => mix(&mut h, 8),
            PaintCommand::PopOpacity => mix(&mut h, 9),
            PaintCommand::RichText { bounds, text, .. } => {
                mix(&mut h, 10);
                feed_rect(&mut h, *bounds);
                feed_f32(&mut h, text.size);
                feed_f32(&mut h, text.line_height);
                mix(&mut h, (text.align as u64) | (u64::from(text.wrap) << 8) | ((text.spans.len() as u64) << 16));
                for span in &text.spans {
                    feed_bytes(&mut h, span.text.as_bytes());
                    mix(
                        &mut h,
                        u64::from(span.font.is_mono())
                            | ((span.weight as u64) << 8)
                            | (u64::from(span.underline) << 16)
                            | (u64::from(span.strike) << 17)
                            | (u64::from(span.italic) << 18)
                            | (u64::from(span.size.to_bits()) << 32),
                    );
                    feed_f32(&mut h, span.font.letter_spacing());
                    feed_color(&mut h, span.color);
                    if let Some(chip) = span.chip {
                        feed_color(&mut h, chip.fill);
                        feed_border(&mut h, chip.border);
                        feed_f32(&mut h, chip.radius);
                        feed_f32(&mut h, chip.pad_x);
                    }
                    if let Some(pill) = &span.pill {
                        feed_bytes(&mut h, pill.suffix.as_bytes());
                        feed_color(&mut h, pill.suffix_color);
                        feed_f32(&mut h, pill.suffix_size);
                        feed_f32(&mut h, pill.height);
                        match pill.lead {
                            Some(roger_core::PillLead::Icon { kind, color, size }) => {
                                mix(&mut h, 1 | ((kind as u64) << 8));
                                feed_color(&mut h, color);
                                feed_f32(&mut h, size);
                            }
                            Some(roger_core::PillLead::Dot { color, size }) => {
                                mix(&mut h, 2);
                                feed_color(&mut h, color);
                                feed_f32(&mut h, size);
                            }
                            None => mix(&mut h, 3),
                        }
                    }
                }
            }
            PaintCommand::Image {
                bounds,
                source,
                fit,
                radii,
            } => {
                mix(&mut h, 11);
                feed_rect(&mut h, *bounds);
                feed_bytes(&mut h, source.as_bytes());
                mix(&mut h, *fit as u64);
                feed_radii(&mut h, *radii);
            }
            PaintCommand::Path { path, fill, stroke } => {
                mix(&mut h, 12);
                mix(&mut h, path.segments.len() as u64);
                if let Some(c) = fill {
                    feed_color(&mut h, *c);
                }
                if let Some(s) = stroke {
                    feed_f32(&mut h, s.width);
                    feed_color(&mut h, s.color);
                    if let Some((on, off)) = s.dash {
                        feed_f32(&mut h, on);
                        feed_f32(&mut h, off);
                    }
                }
                for seg in &path.segments {
                    match *seg {
                        roger_core::PathSegment::Move(p) => {
                            mix(&mut h, 1);
                            feed_f32(&mut h, p.x);
                            feed_f32(&mut h, p.y);
                        }
                        roger_core::PathSegment::Line(p) => {
                            mix(&mut h, 2);
                            feed_f32(&mut h, p.x);
                            feed_f32(&mut h, p.y);
                        }
                        roger_core::PathSegment::Quad(a, b) => {
                            mix(&mut h, 3);
                            feed_f32(&mut h, a.x);
                            feed_f32(&mut h, a.y);
                            feed_f32(&mut h, b.x);
                            feed_f32(&mut h, b.y);
                        }
                        roger_core::PathSegment::Cubic(a, b, c) => {
                            mix(&mut h, 4);
                            feed_f32(&mut h, a.x);
                            feed_f32(&mut h, a.y);
                            feed_f32(&mut h, b.x);
                            feed_f32(&mut h, b.y);
                            feed_f32(&mut h, c.x);
                            feed_f32(&mut h, c.y);
                        }
                        roger_core::PathSegment::Close => mix(&mut h, 5),
                    }
                }
            }
            PaintCommand::PushTransform(t) => {
                mix(&mut h, 13);
                feed_f32(&mut h, t.x);
                feed_f32(&mut h, t.y);
                feed_f32(&mut h, t.scale);
            }
            PaintCommand::PushOpacity(op) => {
                mix(&mut h, 14);
                feed_f32(&mut h, *op);
            }
            PaintCommand::Orbit25 { .. } => mix(&mut h, 15),
        }
    }
    (h, paint_list.commands.len())
}

fn create_group_layer(
    device: &wgpu::Device,
    images: &ImageStore,
    w: u32,
    h: u32,
    format: wgpu::TextureFormat,
) -> GroupLayer {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("roger_ui_group_layer"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let bind_group = images.bind_view(device, &view);
    GroupLayer {
        _texture: texture,
        view,
        bind_group,
        size: (w, h),
        format,
    }
}

fn fit_image(bounds: Rect, aspect: f32, fit: ObjectFit) -> (Rect, [f32; 4]) {
    let box_aspect = bounds.width / bounds.height;
    match fit {
        ObjectFit::Fill => (bounds, [0.0, 0.0, 1.0, 1.0]),
        ObjectFit::Contain => {
            let (w, h) = if aspect > box_aspect {
                (bounds.width, bounds.width / aspect)
            } else {
                (bounds.height * aspect, bounds.height)
            };
            let rect = Rect::new(
                bounds.x + (bounds.width - w) * 0.5,
                bounds.y + (bounds.height - h) * 0.5,
                w,
                h,
            );
            (rect, [0.0, 0.0, 1.0, 1.0])
        }
        ObjectFit::Cover => {
            let (u, v) = if aspect > box_aspect {
                (box_aspect / aspect, 1.0)
            } else {
                (1.0, aspect / box_aspect)
            };
            let (x, y) = ((1.0 - u) * 0.5, (1.0 - v) * 0.5);
            (bounds, [x, y, x + u, y + v])
        }
    }
}

fn emit_dashed_border(
    instances: &mut Vec<QuadInstance>,
    clip: [f32; 4],
    rect_px: [f32; 4],
    radii_px: [f32; 4],
    border_w: f32,
    color: Color,
) {
    let half = border_w * 0.5;
    let x0 = rect_px[0] + half;
    let y0 = rect_px[1] + half;
    let x1 = rect_px[0] + rect_px[2] - half;
    let y1 = rect_px[1] + rect_px[3] - half;
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let max_r = ((x1 - x0).min(y1 - y0) * 0.5).max(0.0);
    let r = [
        (radii_px[0] - half).clamp(0.0, max_r),
        (radii_px[1] - half).clamp(0.0, max_r),
        (radii_px[2] - half).clamp(0.0, max_r),
        (radii_px[3] - half).clamp(0.0, max_r),
    ];
    const K: f32 = 0.552_284_8;
    let mut p = VectorPath::default().move_to(Point::new(x0 + r[0], y0));
    p = p.line_to(Point::new(x1 - r[1], y0));
    if r[1] > 0.0 {
        let k = r[1] * K;
        p = p.cubic_to(
            Point::new(x1 - r[1] + k, y0),
            Point::new(x1, y0 + r[1] - k),
            Point::new(x1, y0 + r[1]),
        );
    }
    p = p.line_to(Point::new(x1, y1 - r[2]));
    if r[2] > 0.0 {
        let k = r[2] * K;
        p = p.cubic_to(
            Point::new(x1, y1 - r[2] + k),
            Point::new(x1 - r[2] + k, y1),
            Point::new(x1 - r[2], y1),
        );
    }
    p = p.line_to(Point::new(x0 + r[3], y1));
    if r[3] > 0.0 {
        let k = r[3] * K;
        p = p.cubic_to(
            Point::new(x0 + r[3] - k, y1),
            Point::new(x0, y1 - r[3] + k),
            Point::new(x0, y1 - r[3]),
        );
    }
    p = p.line_to(Point::new(x0, y0 + r[0]));
    if r[0] > 0.0 {
        let k = r[0] * K;
        p = p.cubic_to(
            Point::new(x0, y0 + r[0] - k),
            Point::new(x0 + r[0] - k, y0),
            Point::new(x0 + r[0], y0),
        );
    }
    p = p.close();
    let dash = (border_w * 3.0).max(2.0);
    path::emit_path(
        instances,
        clip,
        Transform::IDENTITY,
        &p,
        None,
        Some(Stroke {
            width: border_w,
            color,
            dash: Some((dash, dash)),
        }),
    );
}

fn extend_group_bbox(bbox: &mut [f32; 4], quads: &[QuadInstance]) {
    for q in quads {
        let blur = if q.params[2] == 1.0 { q.params[1] * 3.0 } else { 0.0 };
        let qx0 = (q.bounds[0] - blur).max(q.clip_rect[0]);
        let qy0 = (q.bounds[1] - blur).max(q.clip_rect[1]);
        let qx1 = (q.bounds[0] + q.bounds[2] + blur).min(q.clip_rect[0] + q.clip_rect[2]);
        let qy1 = (q.bounds[1] + q.bounds[3] + blur).min(q.clip_rect[1] + q.clip_rect[3]);
        if qx1 > qx0 && qy1 > qy0 {
            bbox[0] = bbox[0].min(qx0);
            bbox[1] = bbox[1].min(qy0);
            bbox[2] = bbox[2].max(qx1);
            bbox[3] = bbox[3].max(qy1);
        }
    }
}

fn intersects_clip(bounds: Rect, pad: f32, scale: f32, clip: [f32; 4]) -> bool {
    if clip[2] <= 0.0 || clip[3] <= 0.0 {
        return false;
    }
    let x0 = (bounds.x - pad) * scale;
    let y0 = (bounds.y - pad) * scale;
    let x1 = (bounds.x + bounds.width + pad) * scale;
    let y1 = (bounds.y + bounds.height + pad) * scale;
    x1 > clip[0] && x0 < clip[0] + clip[2] && y1 > clip[1] && y0 < clip[1] + clip[3]
}

fn snap_rect_px(bounds: Rect, scale: f32) -> [f32; 4] {
    let x0 = (bounds.x * scale).round();
    let y0 = (bounds.y * scale).round();
    let x1 = ((bounds.x + bounds.width) * scale).round();
    let y1 = ((bounds.y + bounds.height) * scale).round();
    let w = if bounds.width > 0.0 {
        (x1 - x0).max(1.0)
    } else {
        0.0
    };
    let h = if bounds.height > 0.0 {
        (y1 - y0).max(1.0)
    } else {
        0.0
    };
    [x0, y0, w, h]
}

fn translated(cmd: &PaintCommand, dx: f32, dy: f32) -> PaintCommand {
    let mut out = cmd.clone();
    match &mut out {
        PaintCommand::Rect { bounds, .. }
        | PaintCommand::Text { bounds, .. }
        | PaintCommand::Icon { bounds, .. }
        | PaintCommand::PixelArt { bounds, .. }
        | PaintCommand::Orbit25 { bounds, .. }
        | PaintCommand::PushClip { bounds }
        | PaintCommand::RichText { bounds, .. }
        | PaintCommand::Image { bounds, .. } => {
            bounds.x += dx;
            bounds.y += dy;
        }
        PaintCommand::RadialGlow { bounds, center, .. } => {
            bounds.x += dx;
            bounds.y += dy;
            *center = Point::new(center.x + dx, center.y + dy);
        }
        PaintCommand::PopClip
        | PaintCommand::Path { .. }
        | PaintCommand::PushTransform(_)
        | PaintCommand::PopTransform
        | PaintCommand::PushOpacity(_)
        | PaintCommand::PopOpacity => {}
    }
    out
}

fn glyph_quad(
    cached: &CachedGlyph,
    origin: [f32; 2],
    clip_rect: [f32; 4],
    bg_color: [f32; 4],
) -> QuadInstance {
    let kind = if cached.is_color { 6.0 } else { 2.0 };
    QuadInstance {
        bounds: [
            (origin[0] + cached.offset_x).round(),
            (origin[1] + cached.offset_y).round(),
            cached.width as f32,
            cached.height as f32,
        ],
        clip_rect,
        corner_radii: [0.0; 4],
        bg_color,
        border_color: [0.0; 4],
        params: [0.0, 0.0, kind, 0.0],
        uv_rect: cached.uv_rect,
    }
}

fn box_quad(
    rect: [f32; 4],
    radius: f32,
    fill: Color,
    border: Option<(f32, Color)>,
    clip_rect: [f32; 4],
) -> QuadInstance {
    let (border_w, border_color) = border.map_or((0.0, [0.0; 4]), |(w, c)| (w, c.to_array()));
    QuadInstance {
        bounds: rect,
        clip_rect,
        corner_radii: [radius; 4],
        bg_color: fill.to_array(),
        border_color,
        params: [
            border_w,
            0.0,
            if radius == 0.0 && border_w == 0.0 { 4.0 } else { 0.0 },
            0.0,
        ],
        uv_rect: [0.0; 4],
    }
}

fn create_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    uniform_buffer: &wgpu::Buffer,
    atlas: &GlyphAtlas,
    backdrop: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("roger_ui_bind_group"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(atlas.view()),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(atlas.sampler()),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(backdrop),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::TextureView(atlas.color_view()),
            },
        ],
    })
}

fn create_instance_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("roger_ui_instance_buffer"),
        size: (capacity * size_of::<QuadInstance>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn srgb_to_linear_f64(c: f32) -> f64 {
    let c = f64::from(c.clamp(0.0, 1.0));
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn color_to_wgpu(color: Color, is_srgb: bool) -> wgpu::Color {
    if is_srgb {
        wgpu::Color {
            r: srgb_to_linear_f64(color.r),
            g: srgb_to_linear_f64(color.g),
            b: srgb_to_linear_f64(color.b),
            a: f64::from(color.a.clamp(0.0, 1.0)),
        }
    } else {
        wgpu::Color {
            r: f64::from(color.r.clamp(0.0, 1.0)),
            g: f64::from(color.g.clamp(0.0, 1.0)),
            b: f64::from(color.b.clamp(0.0, 1.0)),
            a: f64::from(color.a.clamp(0.0, 1.0)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::{
        Border, FontKind, FontWeight, IconKind, PixelSpriteKind, PositionedGlyph,
        RasterizedGlyph, Shadow, Size, Stroke, TextStyle, VectorPath,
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

        let frames = 60usize;
        let start = std::time::Instant::now();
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
        }
        let avg_ms = (start.elapsed().as_secs_f64() * 1000.0) / frames as f64;
        assert!(
            avg_ms < 5.0,
            "render_gpu_only averaged {:.3}ms/frame at 2560x1640",
            avg_ms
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
    fn a_status_dot_or_letter_spacing_change_is_a_new_frame() {
        let hash = |dot: Color, font: roger_core::FontKind| {
            let style = TextStyle::default();
            let span = roger_core::TextSpan {
                font,
                pill: Some(roger_core::SpanPill {
                    lead: Some(roger_core::PillLead::Dot {
                        color: dot,
                        size: 6.0,
                    }),
                    suffix: "Running".into(),
                    suffix_color: Color::WHITE,
                    suffix_size: 11.0,
                    height: 20.0,
                }),
                ..roger_core::TextSpan::new("RETD-28", &style)
            };
            let mut list = PaintList::default();
            list.push(PaintCommand::RichText {
                bounds: Rect::new(0.0, 0.0, 100.0, 20.0),
                text: std::sync::Arc::new(RichText::new(&style, vec![span])),
                select: None,
            });
            hash_paint_list(&list)
        };
        let sans = roger_core::FontKind::Sans;
        let base = hash(Color::WHITE, sans);
        assert_eq!(base, hash(Color::WHITE, sans));
        assert_ne!(base, hash(Color::TRANSPARENT, sans));
        assert_ne!(base, hash(Color::WHITE, sans.normal()));
    }
}
