struct ViewportUniform {
    viewport: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> u_view: ViewportUniform;

@group(0) @binding(1)
var glyph_atlas: texture_2d<f32>;

@group(0) @binding(2)
var glyph_sampler: sampler;

@group(0) @binding(3)
var backdrop_tex: texture_2d<f32>;

@group(0) @binding(4)
var color_glyphs: texture_2d<f32>;

@group(1) @binding(0)
var image_tex: texture_2d<f32>;

@group(1) @binding(1)
var image_sampler: sampler;

// why: frames without images or paths use a pipeline compiled without their branches, which
// would otherwise slow down every quad.
override HAS_CONTENT: bool = true;

struct QuadInput {
    @location(0) bounds: vec4<f32>,
    @location(1) clip_rect: vec4<f32>,
    @location(2) corner_radii: vec4<f32>,
    @location(3) bg_color: vec4<f32>,
    @location(4) border_color: vec4<f32>,
    @location(5) params: vec4<f32>,
    @location(6) uv_rect: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) pos: vec2<f32>,
    @location(1) bounds: vec4<f32>,
    @location(2) clip_rect: vec4<f32>,
    @location(3) corner_radii: vec4<f32>,
    @location(4) bg_color: vec4<f32>,
    @location(5) border_color: vec4<f32>,
    @location(6) params: vec4<f32>,
    @location(7) uv: vec2<f32>,
};

@vertex
fn vs_main(
    @builtin(vertex_index) vertex_index: u32,
    inst: QuadInput,
) -> VertexOutput {
    var corner = vec2<f32>(0.0, 0.0);
    switch vertex_index {
        case 0u: { corner = vec2<f32>(0.0, 0.0); }
        case 1u: { corner = vec2<f32>(1.0, 0.0); }
        case 2u: { corner = vec2<f32>(0.0, 1.0); }
        case 3u: { corner = vec2<f32>(0.0, 1.0); }
        case 4u: { corner = vec2<f32>(1.0, 0.0); }
        default: { corner = vec2<f32>(1.0, 1.0); }
    }

    let kind = inst.params.z;
    var pad = 0.0;
    if kind > 0.5 && kind < 1.5 {
        pad = max(inst.params.y * 2.5, 2.0);
    } else if kind < 0.5 {
        pad = 1.0;
    }

    let quad_origin = inst.bounds.xy - vec2<f32>(pad, pad);
    let quad_size = inst.bounds.zw + vec2<f32>(pad * 2.0, pad * 2.0);
    var pos = quad_origin + corner * quad_size;
    var uv = mix(inst.uv_rect.xy, inst.uv_rect.zw, corner);

    if kind > 1.5 && kind < 2.5 && abs(inst.params.w) > 0.0001 {
        let c = inst.bounds.xy + inst.bounds.zw * 0.5;
        let d = pos - c;
        let cs = cos(inst.params.w);
        let sn = sin(inst.params.w);
        pos = c + vec2<f32>(d.x * cs - d.y * sn, d.x * sn + d.y * cs);
    }

    if HAS_CONTENT && kind > 8.5 {
        pos = inst.corner_radii.xy;
        uv.x = inst.border_color.z;
        if vertex_index == 0u {
            pos = inst.bounds.xy;
            uv.x = inst.border_color.x;
        } else if vertex_index == 1u {
            pos = inst.bounds.zw;
            uv.x = inst.border_color.y;
        }
    } else if HAS_CONTENT && kind > 7.5 {
        let along = normalize(inst.bounds.zw - inst.bounds.xy) * (inst.params.x + 1.0);
        let across = vec2<f32>(-along.y, along.x);
        pos = mix(inst.bounds.xy - along, inst.bounds.zw + along, corner.x)
            + across * (corner.y * 2.0 - 1.0);
    }

    let vp = max(u_view.viewport.xy, vec2<f32>(1.0, 1.0));
    let ndc_x = (pos.x / vp.x) * 2.0 - 1.0;
    let ndc_y = 1.0 - (pos.y / vp.y) * 2.0;

    var out: VertexOutput;
    out.clip_pos = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
    out.pos = pos;
    out.bounds = inst.bounds;
    out.clip_rect = inst.clip_rect;
    out.corner_radii = inst.corner_radii;
    out.bg_color = inst.bg_color;
    out.border_color = inst.border_color;
    out.params = inst.params;
    out.uv = uv;
    return out;
}

fn srgb_channel_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

fn to_output_rgb(rgb: vec3<f32>) -> vec3<f32> {
    if u_view.viewport.z > 0.5 {
        return vec3<f32>(
            srgb_channel_to_linear(clamp(rgb.r, 0.0, 1.0)),
            srgb_channel_to_linear(clamp(rgb.g, 0.0, 1.0)),
            srgb_channel_to_linear(clamp(rgb.b, 0.0, 1.0)),
        );
    }
    return rgb;
}

fn sd_rounded_box(p: vec2<f32>, half_size: vec2<f32>, radii: vec4<f32>) -> f32 {
    var r = radii.x;
    if p.x >= 0.0 {
        if p.y < 0.0 {
            r = radii.y;
        } else {
            r = radii.z;
        }
    } else if p.y >= 0.0 {
        r = radii.w;
    }
    let max_r = max(min(half_size.x, half_size.y), 0.0);
    r = clamp(r, 0.0, max_r);
    let q = abs(p) - half_size + vec2<f32>(r, r);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0, 0.0))) - r;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    if in.clip_rect.z <= 0.0 || in.clip_rect.w <= 0.0 ||
       in.pos.x < in.clip_rect.x || in.pos.y < in.clip_rect.y ||
       in.pos.x > in.clip_rect.x + in.clip_rect.z || in.pos.y > in.clip_rect.y + in.clip_rect.w {
        discard;
    }

    let kind = in.params.z;

    if HAS_CONTENT && kind > 8.5 {
        return vec4<f32>(to_output_rgb(in.bg_color.rgb), in.bg_color.a * clamp(in.uv.x, 0.0, 1.0));
    }

    if HAS_CONTENT && kind > 7.5 {
        let from_start = in.pos - in.bounds.xy;
        let from_end = in.pos - in.bounds.zw;
        let has_start = dot(in.corner_radii.xy, in.corner_radii.xy) > 0.0;
        let has_end = dot(in.corner_radii.zw, in.corner_radii.zw) > 0.0;
        if (has_start && dot(from_start, in.corner_radii.xy) < 0.0)
            || (has_end && dot(from_end, in.corner_radii.zw) >= 0.0) {
            discard;
        }
        let axis = in.bounds.zw - in.bounds.xy;
        let len = max(length(axis), 0.0001);
        let dir = axis / len;
        let t = dot(from_start, dir);
        let half_width = in.params.x;
        var coverage = half_width + 0.5 - length(from_start - dir * clamp(t, 0.0, len));
        if in.params.y > 0.5 {
            coverage = half_width + 0.5 - abs(dot(from_start, vec2<f32>(-dir.y, dir.x)));
            if !has_start {
                coverage = min(coverage, t + 0.5);
            }
            if !has_end {
                coverage = min(coverage, len - t + 0.5);
            }
        }
        coverage = clamp(coverage, 0.0, min(1.0, half_width * 2.0));
        return vec4<f32>(to_output_rgb(in.bg_color.rgb), in.bg_color.a * coverage);
    }

    if HAS_CONTENT && kind > 6.5 {
        if in.params.y > 0.5 {
            let texel = textureSampleLevel(image_tex, image_sampler, in.uv, 0.0);
            let out_a = texel.a * in.bg_color.a;
            if out_a <= 0.001 {
                discard;
            }
            let rgb = texel.rgb / max(texel.a, 0.0001);
            return vec4<f32>(rgb, out_a);
        }
        let image_half = in.bounds.zw * 0.5;
        let edge = sd_rounded_box(in.pos - in.bounds.xy - image_half, image_half, in.corner_radii);
        let texel = textureSampleLevel(image_tex, image_sampler, in.uv, in.params.x);
        let image_a = texel.a * (1.0 - smoothstep(-0.5, 0.5, edge));
        if image_a <= 0.001 {
            discard;
        }
        return vec4<f32>(to_output_rgb(texel.rgb), image_a);
    }

    if kind > 5.5 {
        let texel = textureSampleLevel(color_glyphs, glyph_sampler, in.uv, 0.0);
        let out_a = texel.a * in.bg_color.a;
        if out_a <= 0.001 {
            discard;
        }
        return vec4<f32>(to_output_rgb(texel.rgb), out_a);
    }

    if kind > 4.5 {
        return textureSampleLevel(backdrop_tex, glyph_sampler, in.uv, 0.0);
    }

    if kind > 3.5 {
        return vec4<f32>(to_output_rgb(in.bg_color.rgb), in.bg_color.a);
    }

    if kind > 2.5 {
        let half_size = max(in.bounds.zw * 0.5, vec2<f32>(0.001, 0.001));
        let center = in.bounds.xy + half_size;
        let d = length((in.pos - center) / half_size);
        let falloff = pow(clamp(1.0 - d, 0.0, 1.0), 2.2);
        let out_a = in.bg_color.a * falloff;
        if out_a <= 0.0005 {
            discard;
        }
        return vec4<f32>(to_output_rgb(in.bg_color.rgb), out_a);
    }

    if kind > 1.5 {
        var glyph_mask = textureSampleLevel(glyph_atlas, glyph_sampler, in.uv, 0.0).r;
        if u_view.viewport.z <= 0.5 && glyph_mask > 0.0 && glyph_mask < 1.0 {
            let luma = dot(in.bg_color.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
            let gamma = mix(1.0, 1.65, smoothstep(0.2, 0.85, luma));
            glyph_mask = pow(glyph_mask, 1.0 / gamma);
        }
        let out_a = in.bg_color.a * glyph_mask;
        if out_a <= 0.001 {
            discard;
        }
        return vec4<f32>(to_output_rgb(in.bg_color.rgb), out_a);
    }

    let half_size = in.bounds.zw * 0.5;
    let center = in.bounds.xy + half_size;
    let p = in.pos - center;
    let dist = sd_rounded_box(p, half_size, in.corner_radii);

    if kind > 0.5 {
        let blur = in.params.y;
        var falloff = 0.0;
        if blur <= 0.001 {
            falloff = 1.0 - smoothstep(-0.5, 0.5, dist);
        } else {
            let sigma = max(blur * 0.5, 0.5);
            let t = dist / sigma;
            let u = clamp(0.79788456 * t * (1.0 + 0.044715 * t * t), -10.0, 10.0);
            falloff = 0.5 * (1.0 - tanh(u));
        }
        let out_a = in.bg_color.a * falloff;
        if out_a <= 0.001 {
            discard;
        }
        return vec4<f32>(to_output_rgb(in.bg_color.rgb), out_a);
    }

    let outer_alpha = 1.0 - smoothstep(-0.5, 0.5, dist);
    if outer_alpha <= 0.001 {
        discard;
    }

    let border_width = in.params.x;
    let bg_rgb = to_output_rgb(in.bg_color.rgb);
    let bg_a = in.bg_color.a;

    if border_width > 0.0 && in.border_color.a > 0.0 {
        let inner_dist = dist + border_width;
        let border_mask = smoothstep(-0.5, 0.5, inner_dist);
        let b_rgb = to_output_rgb(in.border_color.rgb);
        let src_a = in.border_color.a * border_mask;
        let out_a = src_a + bg_a * (1.0 - src_a);
        if out_a <= 0.001 {
            discard;
        }
        let out_rgb = (b_rgb * src_a + bg_rgb * bg_a * (1.0 - src_a)) / out_a;
        return vec4<f32>(out_rgb, out_a * outer_alpha);
    }

    let out_a = bg_a * outer_alpha;
    if out_a <= 0.001 {
        discard;
    }
    return vec4<f32>(bg_rgb, out_a);
}
