mod groups;
mod instances;
#[cfg(test)]
mod tests;

use crate::atlas::GlyphAtlas;
use crate::image::ImageStore;
use crate::orbit25;
use crate::paint_hash::hash_paint_list;
use crate::pipeline::{
    color_to_wgpu, create_bind_group, create_bind_group_layout, create_group_layer,
    create_instance_buffer, create_render_pipeline, BatchBind, GroupLayer, PassSegment,
    QuadInstance, ViewportUniform, INITIAL_INSTANCE_CAPACITY, INITIAL_SCRATCH_CAPACITY, SCRATCH_H,
    SCRATCH_W, UI_SHADER_WGSL,
};
use roger_core::{Color, GlyphRasterizer, PaintCommand, PaintList, Transform};
use std::collections::HashMap;
use std::mem::size_of;

pub struct UiRenderer {
    shader: wgpu::ShaderModule,
    bind_group_layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    pipelines: HashMap<(wgpu::TextureFormat, bool), wgpu::RenderPipeline>,
    pub(super) has_content: bool,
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
    pub(super) scratch_instances: Vec<QuadInstance>,
    scratch_uniform_srgb: Option<bool>,
    pub(super) atlas: GlyphAtlas,
    pub(super) images: ImageStore,
    pub(super) image_batches: Vec<(u32, BatchBind)>,
    group_layers: Vec<GroupLayer>,
    pub(super) max_group_depth: usize,
    pub(crate) pass_segments: Vec<PassSegment>,
    pub(super) transform_stack: Vec<Transform>,
    pub(super) instances: Vec<QuadInstance>,
    pub(super) clip_stack: Vec<[f32; 4]>,
    pub(super) orbit_cache: orbit25::Orbit25Cache,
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

        let bind_group_layout = create_bind_group_layout(device);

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

    pub fn images_mut(&mut self) -> &mut ImageStore {
        &mut self.images
    }

    pub fn last_instance_count(&self) -> usize {
        self.instances.len()
    }

    #[expect(clippy::too_many_arguments, reason = "flat render/layout parameter list")]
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
        let pipeline = create_render_pipeline(
            device,
            &self.pipeline_layout,
            &self.shader,
            target_format,
            has_content,
        );
        self.pipelines.insert((target_format, has_content), pipeline);
    }
}
